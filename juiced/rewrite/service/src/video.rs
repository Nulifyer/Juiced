//! `/videos`: OpenAI's video jobs over the engines' own job queues. A clip takes minutes, so a
//! job outlives the request that made it; clips stay in memory until they expire.

use crate::{
    ApiError,
    admission::Priority,
    auth::RequestContext,
    config::{Operation, Provider},
    extract::ApiBytes,
    generation::{
        ImageKind, empty_output, integer, invalid, model, not_applicable, number, object,
        read_bounded, reject_unknown, rejected, string, transfer_error,
    },
    http::AppState,
    supervisor::{Manager, RequestLease},
};
use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine as _;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_PROMPT_BYTES: usize = 16 * 1024;
const MAX_ENGINE_REPLY_BYTES: usize = 384 * 1024 * 1024;
const MAX_STORED_BYTES: usize = 512 * 1024 * 1024;
const MAX_FINISHED: usize = 32;
const MAX_ACTIVE: usize = 8;
const KEPT: Duration = Duration::from_secs(60 * 60);
const DEADLINE: Duration = Duration::from_secs(4 * 60 * 60);
const POLL: Duration = Duration::from_secs(1);
const POLL_TIMEOUT: Duration = Duration::from_secs(60);
const POLL_FAILURES: u32 = 5;
const CANCEL_WAIT: Duration = Duration::from_secs(60);
/// sd.cpp renders one frame when a request names no length.
const DEFAULT_FRAMES: i64 = 33;
const DEFAULT_FPS: i64 = 16;
const MAX_FRAMES: i64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Webm,
    Mp4,
}

impl Container {
    fn name(self) -> &'static str {
        match self {
            Self::Webm => "webm",
            Self::Mp4 => "mp4",
        }
    }
    fn mime(self) -> &'static str {
        match self {
            Self::Webm => "video/webm",
            Self::Mp4 => "video/mp4",
        }
    }
    fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
            Some(Self::Webm)
        } else if bytes.get(4..8) == Some(b"ftyp") {
            Some(Self::Mp4)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoRequest {
    pub model: String,
    pub prompt: String,
    pub negative_prompt: Option<String>,
    /// Base64 of the first frame's file.
    pub image: Option<String>,
    pub size: Option<(i64, i64)>,
    pub seconds: Option<f64>,
    pub frames: Option<i64>,
    pub fps: Option<i64>,
    pub steps: Option<i64>,
    pub cfg: Option<f64>,
    pub flow_shift: Option<f64>,
    pub seed: Option<i64>,
    pub format: Option<Container>,
}

const FIELDS: &[&str] = &[
    "model",
    "prompt",
    "negative_prompt",
    "input_reference",
    "size",
    "seconds",
    "duration",
    "video_frames",
    "fps",
    "steps",
    "cfg_scale",
    "flow_shift",
    "seed",
    "output_format",
];

/// OpenAI sends the length as text, such as `"4"`.
fn seconds(fields: &Map<String, Value>) -> Result<Option<f64>, ApiError> {
    for key in ["seconds", "duration"] {
        let value = match fields.get(key) {
            None | Some(Value::Null) => continue,
            Some(Value::String(text)) => text.trim().parse::<f64>().ok(),
            Some(value) => value.as_f64(),
        };
        return value
            .filter(|value| *value > 0.0 && *value <= 60.0)
            .map(Some)
            .ok_or_else(|| invalid(format!("'{key}' must be more than 0 and at most 60")));
    }
    Ok(None)
}

fn size(fields: &Map<String, Value>) -> Result<Option<(i64, i64)>, ApiError> {
    let Some(text) = string(fields, "size", 16)? else {
        return Ok(None);
    };
    let side = |text: &str| {
        text.parse::<i64>()
            .ok()
            .filter(|side| (64..=4096).contains(side) && side % 16 == 0)
    };
    text.split_once('x')
        .and_then(|(width, height)| Some((side(width)?, side(height)?)))
        .map(Some)
        .ok_or_else(|| {
            invalid("'size' must be WIDTHxHEIGHT, such as 832x480, in multiples of 16 up to 4096")
        })
}

fn first_frame(fields: &Map<String, Value>) -> Result<Option<String>, ApiError> {
    let image = match fields.get("input_reference") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(image)) => image,
        Some(Value::Object(reference)) => match reference.get("image_url") {
            Some(Value::String(image)) => image,
            _ => return Err(invalid("'input_reference' needs an 'image_url' data URL")),
        },
        _ => return Err(invalid("'input_reference' must be an image as a data URL")),
    };
    let encoded = image.split_once(";base64,").map_or(
        if image.contains("://") {
            return Err(invalid(
                "'input_reference' must hold the image itself, as base64 or a data URL",
            ));
        } else {
            image.as_str()
        },
        |(_, encoded)| encoded,
    );
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
        .filter(|bytes| {
            matches!(
                ImageKind::sniff(bytes),
                Some(ImageKind::Png | ImageKind::Jpeg)
            )
        })
        .map(|_| Some(encoded.to_owned()))
        .ok_or_else(|| invalid("'input_reference' must be a base64 PNG or JPEG image"))
}

impl VideoRequest {
    pub fn parse(body: &[u8]) -> Result<Self, ApiError> {
        let fields = object(body)?;
        let model = model(&fields, "Missing 'model' field in request")?;
        reject_unknown(&fields, FIELDS)?;
        let prompt = string(&fields, "prompt", MAX_PROMPT_BYTES)?
            .filter(|prompt| !prompt.trim().is_empty())
            .ok_or_else(|| invalid("'prompt' must be a nonempty string"))?;
        let format = match string(&fields, "output_format", 16)?.as_deref() {
            None => None,
            Some("webm") => Some(Container::Webm),
            Some("mp4") => Some(Container::Mp4),
            Some(_) => return Err(invalid("'output_format' must be 'webm' or 'mp4'")),
        };
        let request = Self {
            model,
            prompt,
            negative_prompt: string(&fields, "negative_prompt", MAX_PROMPT_BYTES)?,
            image: first_frame(&fields)?,
            size: size(&fields)?,
            seconds: seconds(&fields)?,
            frames: integer(&fields, "video_frames", 1..=MAX_FRAMES)?,
            fps: integer(&fields, "fps", 1..=60)?,
            steps: integer(&fields, "steps", 1..=200)?,
            cfg: number(&fields, "cfg_scale", 0.0..=50.0)?,
            flow_shift: number(&fields, "flow_shift", 0.0..=100.0)?,
            seed: integer(&fields, "seed", -1..=i64::from(u32::MAX))?,
            format,
        };
        let fps = request.fps.unwrap_or(DEFAULT_FPS);
        if request.frames.is_none()
            && request
                .seconds
                .is_some_and(|seconds| seconds * fps as f64 > MAX_FRAMES as f64)
        {
            return Err(invalid(format!(
                "A clip can have at most {MAX_FRAMES} frames. Lower 'seconds' or 'fps'."
            )));
        }
        Ok(request)
    }

    pub fn sd_cpp(&self) -> Value {
        let fps = self.fps.unwrap_or(DEFAULT_FPS);
        let frames = self
            .frames
            .or_else(|| {
                self.seconds
                    .map(|seconds| ((seconds * fps as f64).round() as i64).max(1))
            })
            .unwrap_or(DEFAULT_FRAMES);
        let mut body = json!({"prompt": self.prompt, "video_frames": frames, "fps": fps,
            "seed": self.seed.unwrap_or(-1)});
        let mut sampling = json!({});
        if let Some(steps) = self.steps {
            sampling["sample_steps"] = json!(steps);
        }
        if let Some(cfg) = self.cfg {
            sampling["guidance"] = json!({"txt_cfg": cfg});
        }
        if let Some(shift) = self.flow_shift {
            sampling["flow_shift"] = json!(shift);
        }
        if sampling != json!({}) {
            body["sample_params"] = sampling;
        }
        if let Some((width, height)) = self.size {
            body["width"] = json!(width);
            body["height"] = json!(height);
        }
        if let Some(negative) = &self.negative_prompt {
            body["negative_prompt"] = json!(negative);
        }
        if let Some(image) = &self.image {
            body["init_image"] = json!(image);
        }
        if let Some(format) = self.format {
            body["output_format"] = json!(format.name());
        }
        body
    }

    pub fn thenoise(&self) -> Value {
        let mut body = json!({"prompt": self.prompt,
            "output_format": self.format.unwrap_or(Container::Webm).name()});
        let mut set = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                body[key] = value;
            }
        };
        set(
            "negative_prompt",
            self.negative_prompt.clone().map(Value::from),
        );
        set("image", self.image.clone().map(Value::from));
        set("width", self.size.map(|(width, _)| json!(width)));
        set("height", self.size.map(|(_, height)| json!(height)));
        set("frames", self.frames.map(Value::from));
        set("duration", self.seconds.map(Value::from));
        set("fps", self.fps.map(Value::from));
        set("steps", self.steps.map(Value::from));
        set("guidance_scale", self.cfg.map(Value::from));
        set("flow_shift", self.flow_shift.map(Value::from));
        set("seed", self.seed.filter(|seed| *seed >= 0).map(Value::from));
        body
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Queued,
    InProgress,
    Completed,
    Failed,
    Canceled,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::InProgress)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Facts {
    size: Option<(u64, u64)>,
    frames: Option<u64>,
    fps: Option<f64>,
}

struct Progress {
    status: Status,
    percent: u8,
    stage: Option<String>,
    started: Option<u64>,
    finished: Option<(u64, Instant)>,
    facts: Facts,
    clip: Option<(Container, Bytes)>,
    error: Option<(String, String)>,
}

struct Job {
    id: String,
    /// The key that made the job; other keys don't see it.
    owner: Arc<str>,
    created: u64,
    request: VideoRequest,
    cancel: tokio::sync::watch::Sender<bool>,
    progress: Mutex<Progress>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl Job {
    fn progress(&self) -> std::sync::MutexGuard<'_, Progress> {
        self.progress
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn visible_to(&self, context: &RequestContext) -> bool {
        context.operator() || self.owner == context.credential_epoch
    }

    fn finish(&self, result: Result<(Container, Bytes), Failure>) {
        let mut progress = self.progress();
        progress.finished = Some((now(), Instant::now()));
        progress.stage = None;
        match result {
            Ok(clip) => {
                progress.status = Status::Completed;
                progress.percent = 100;
                progress.clip = Some(clip);
            }
            Err(Failure::Canceled) => progress.status = Status::Canceled,
            Err(Failure::Error(error)) => {
                progress.status = Status::Failed;
                progress.error = Some((error.code.to_owned(), error.message));
            }
        }
    }

    fn view(&self) -> Value {
        let progress = self.progress();
        let facts = &progress.facts;
        let size = facts
            .size
            .map(|(width, height)| (width as i64, height as i64))
            .or(self.request.size);
        let frames = facts
            .frames
            .or(self.request.frames.map(|frames| frames as u64));
        let length = frames
            .zip(facts.fps)
            .filter(|(_, fps)| *fps > 0.0)
            .map(|(frames, fps)| frames as f64 / fps)
            .or(self.request.seconds);
        json!({
            "id": self.id, "object": "video", "model": self.request.model,
            "status": progress.status.name(), "progress": progress.percent, "stage": progress.stage,
            "prompt": self.request.prompt,
            "size": size.map(|(width, height)| format!("{width}x{height}")),
            "seconds": length.map(|seconds| ((seconds * 100.0).round() / 100.0).to_string()),
            "frame_count": frames, "fps": facts.fps,
            "mime_type": progress.clip.as_ref().map(|(container, _)| container.mime()),
            "bytes": progress.clip.as_ref().map(|(_, clip)| clip.len()),
            "created_at": self.created, "started_at": progress.started,
            "completed_at": progress.finished.map(|(at, _)| at),
            "expires_at": progress.finished.map(|(at, _)| at + KEPT.as_secs()),
            "remixed_from_video_id": null,
            "error": progress.error.as_ref().map(|(code, message)| json!({"code": code, "message": message})),
        })
    }
}

enum Failure {
    Canceled,
    Error(ApiError),
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        Self::Error(error)
    }
}

#[derive(Default)]
pub struct VideoJobs {
    jobs: Mutex<VecDeque<Arc<Job>>>,
    /// One clip renders per model; the rest wait here instead of timing out in admission.
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl VideoJobs {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Arc<Job>>> {
        self.jobs.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn sweep(jobs: &mut VecDeque<Arc<Job>>) {
        jobs.retain(|job| {
            job.progress()
                .finished
                .is_none_or(|(_, at)| at.elapsed() < KEPT)
        });
        loop {
            let finished: Vec<(usize, usize)> = jobs
                .iter()
                .enumerate()
                .filter_map(|(index, job)| {
                    let progress = job.progress();
                    progress.finished?;
                    Some((
                        index,
                        progress.clip.as_ref().map_or(0, |(_, clip)| clip.len()),
                    ))
                })
                .collect();
            let stored: usize = finished.iter().map(|(_, bytes)| bytes).sum();
            match finished.first() {
                Some((oldest, _))
                    if finished.len() > MAX_FINISHED
                        || (stored > MAX_STORED_BYTES && finished.len() > 1) =>
                {
                    jobs.remove(*oldest);
                }
                _ => return,
            }
        }
    }

    fn submit(
        &self,
        request: VideoRequest,
        context: &RequestContext,
    ) -> Result<Arc<Job>, ApiError> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "video_job_identity",
                "A job identity could not be generated.",
            )
        })?;
        let mut jobs = self.lock();
        Self::sweep(&mut jobs);
        if jobs
            .iter()
            .filter(|job| job.progress().status.active())
            .count()
            >= MAX_ACTIVE
        {
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "video_queue_full",
                format!(
                    "{MAX_ACTIVE} videos are already waiting or running. Retry when one finishes."
                ),
            ));
        }
        let job = Arc::new(Job {
            id: format!(
                "video_{}",
                random
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            ),
            owner: context.credential_epoch.clone(),
            created: now(),
            request,
            cancel: tokio::sync::watch::Sender::new(false),
            progress: Mutex::new(Progress {
                status: Status::Queued,
                percent: 0,
                stage: None,
                started: None,
                finished: None,
                facts: Facts::default(),
                clip: None,
                error: None,
            }),
        });
        jobs.push_back(job.clone());
        Ok(job)
    }

    fn find(&self, id: &str, context: &RequestContext) -> Result<Arc<Job>, ApiError> {
        let mut jobs = self.lock();
        Self::sweep(&mut jobs);
        jobs.iter()
            .find(|job| job.id == id && job.visible_to(context))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "video_not_found",
                    "No video has this ID. Videos are kept for an hour and not across a restart.",
                )
            })
    }

    fn turn(&self, model: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.turns.lock().unwrap_or_else(|error| error.into_inner());
        turns.retain(|_, turn| Arc::strong_count(turn) > 1);
        turns.entry(model.to_owned()).or_default().clone()
    }
}

/// What one engine's job route says, in one shape.
#[derive(Debug, Default, PartialEq)]
struct Report {
    state: Option<Status>,
    stage: Option<String>,
    percent: Option<u8>,
    facts: Facts,
    error: Option<String>,
}

fn percent(done: &Value, total: &Value) -> Option<u8> {
    let (done, total) = (done.as_f64()?, total.as_f64().filter(|total| *total > 0.0)?);
    Some((done / total * 100.0).clamp(0.0, 99.0) as u8)
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(|text| text.chars().take(512).collect())
}

fn sd_cpp_report(reply: &Value) -> Report {
    let progress = &reply["progress"];
    let result = &reply["result"];
    Report {
        state: match reply["status"].as_str() {
            Some("queued") => Some(Status::Queued),
            Some("generating") => Some(Status::InProgress),
            Some("completed") => Some(Status::Completed),
            Some("failed") => Some(Status::Failed),
            Some("cancelled") => Some(Status::Canceled),
            _ => None,
        },
        stage: text(&progress["stage"]),
        percent: (progress["unit"] == "steps")
            .then(|| percent(&progress["completed"], &progress["total"]))
            .flatten(),
        facts: Facts {
            size: None,
            frames: result["frame_count"].as_u64(),
            fps: result["fps"].as_f64(),
        },
        error: text(&reply["error"]["message"]),
    }
}

fn thenoise_report(reply: &Value) -> Report {
    let progress = &reply["progress"];
    let resolved = &reply["resolved"];
    let side = |key: &str, fallback: &str| {
        resolved[key]
            .as_u64()
            .or_else(|| resolved[fallback].as_u64())
    };
    Report {
        state: match reply["status"].as_str() {
            Some("queued") => Some(Status::Queued),
            Some("running") => Some(Status::InProgress),
            Some("completed") => Some(Status::Completed),
            Some("failed") => Some(Status::Failed),
            Some("canceled") => Some(Status::Canceled),
            _ => None,
        },
        stage: text(&progress["stage"]),
        percent: (progress["stage"] == "sampling")
            .then(|| percent(&progress["step"], &progress["of"]))
            .flatten(),
        facts: Facts {
            size: side("delivered_width", "width").zip(side("delivered_height", "height")),
            frames: resolved["frames"].as_u64(),
            fps: resolved["fps"].as_f64(),
        },
        error: text(&reply["error"]).or_else(|| text(&reply["error"]["message"])),
    }
}

struct Worker<'a> {
    manager: &'a Arc<Manager>,
    lease: RequestLease,
    base: String,
}

impl Worker<'_> {
    async fn send(
        &mut self,
        request: reqwest::RequestBuilder,
    ) -> Result<(StatusCode, Bytes), ApiError> {
        let reply = request
            .timeout(POLL_TIMEOUT)
            .send()
            .await
            .map_err(|error| transfer_error(&mut self.lease, error))?;
        read_bounded(&mut self.lease, reply, MAX_ENGINE_REPLY_BYTES).await
    }

    fn unusable(&mut self, message: &'static str) -> ApiError {
        self.lease.finish("upstream_error", Some(200));
        ApiError::new(StatusCode::BAD_GATEWAY, "backend_error", message)
    }

    async fn run(&mut self, job: &Job) -> Result<(Container, Bytes), Failure> {
        let native = self.lease.adapter() == Provider::StableDiffusionCpp;
        let (submit, body) = if native {
            ("/sdcpp/v1/vid_gen", job.request.sd_cpp())
        } else {
            ("/jobs/video", job.request.thenoise())
        };
        let url = format!("{}{submit}", self.base);
        let (status, reply) = self.send(self.manager.client.post(url).json(&body)).await?;
        let reply: Value = serde_json::from_slice(&reply).unwrap_or_default();
        if status.is_client_error() {
            self.lease.finish("rejected", Some(status.as_u16()));
            let reason = ["message", "error", "detail"]
                .iter()
                .find_map(|key| text(&reply[*key]).or_else(|| text(&reply[*key]["message"])))
                .unwrap_or_else(|| "it gave no reason".into());
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "video_request_refused",
                format!("The engine refused this video: {reason}"),
            )
            .into());
        }
        if !status.is_success() {
            return Err(rejected(&mut self.lease, status, "video generation failed").into());
        }
        let id = reply["id"]
            .as_str()
            .filter(|id| {
                (1..=128).contains(&id.len())
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
            })
            .ok_or_else(|| self.unusable("The video engine returned no job."))?;
        let path = format!(
            "{}{}/jobs/{id}",
            self.base,
            if native { "/sdcpp/v1" } else { "" }
        );
        self.follow(job, native, &path).await
    }

    async fn follow(
        &mut self,
        job: &Job,
        native: bool,
        path: &str,
    ) -> Result<(Container, Bytes), Failure> {
        let until = Instant::now() + DEADLINE;
        let mut stopping: Option<Instant> = None;
        let mut failures = 0;
        let mut canceled = job.cancel.subscribe();
        loop {
            if stopping.is_none() {
                tokio::select! {
                    _ = tokio::time::sleep(POLL) => {}
                    // The guard `wait_for` returns can't be held across an await.
                    () = async { drop(canceled.wait_for(|canceled| *canceled).await) } => {
                        stopping = Some(Instant::now());
                        let _ = self.send(self.manager.client.post(format!("{path}/cancel"))).await;
                    }
                }
            } else {
                tokio::time::sleep(POLL).await;
            }
            // An engine that won't stop is retired with its unfinished lease.
            if stopping.is_some_and(|since| since.elapsed() > CANCEL_WAIT) {
                return Err(Failure::Canceled);
            }
            if Instant::now() > until {
                self.lease.finish("timeout", None);
                return Err(ApiError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "video_timeout",
                    "The video took longer than four hours, so Juiced stopped it.",
                )
                .into());
            }
            let reply = match self.send(self.manager.client.get(path)).await {
                Ok((status, reply)) if status.is_success() => reply,
                Ok((status, _)) => {
                    return Err(rejected(&mut self.lease, status, "the video job was lost").into());
                }
                Err(error) => {
                    failures += 1;
                    if failures >= POLL_FAILURES {
                        return Err(error.into());
                    }
                    continue;
                }
            };
            failures = 0;
            let reply: Value = serde_json::from_slice(&reply).unwrap_or_default();
            let report = if native {
                sd_cpp_report(&reply)
            } else {
                thenoise_report(&reply)
            };
            {
                let mut progress = job.progress();
                progress.stage = report.stage.clone().or(progress.stage.take());
                progress.percent = report.percent.unwrap_or(progress.percent);
                let known = &mut progress.facts;
                known.size = report.facts.size.or(known.size);
                known.frames = report.facts.frames.or(known.frames);
                known.fps = report.facts.fps.or(known.fps);
            }
            match report.state {
                Some(Status::Completed) => {
                    self.lease.speech_reply_eof();
                    return self.clip(native, path, &reply).await.map_err(Failure::from);
                }
                Some(Status::Canceled) => {
                    self.lease.speech_reply_eof();
                    self.lease.finish("cancelled", None);
                    return Err(Failure::Canceled);
                }
                Some(Status::Failed) => {
                    self.lease.speech_reply_eof();
                    self.lease.finish("upstream_error", Some(200));
                    return Err(ApiError::new(
                        StatusCode::BAD_GATEWAY,
                        "backend_error",
                        format!(
                            "The engine couldn't make this video: {}",
                            report.error.as_deref().unwrap_or("it gave no reason")
                        ),
                    )
                    .into());
                }
                Some(_) => {}
                None => {
                    return Err(self
                        .unusable("The video engine returned an unknown job state.")
                        .into());
                }
            }
        }
    }

    async fn clip(
        &mut self,
        native: bool,
        path: &str,
        reply: &Value,
    ) -> Result<(Container, Bytes), ApiError> {
        let clip = if native {
            reply["result"]["b64_json"]
                .as_str()
                .and_then(|clip| base64::engine::general_purpose::STANDARD.decode(clip).ok())
                .map(Bytes::from)
                .unwrap_or_default()
        } else {
            let (status, clip) = self
                .send(self.manager.client.get(format!("{path}/content")))
                .await?;
            if !status.is_success() {
                return Err(rejected(
                    &mut self.lease,
                    status,
                    "fetching the video failed",
                ));
            }
            clip
        };
        if clip.is_empty() {
            return Err(empty_output(&mut self.lease));
        }
        let container = Container::sniff(&clip).ok_or_else(|| {
            self.unusable("The video engine returned something other than WebM or MP4.")
        })?;
        self.lease.finish("completed", Some(200));
        Ok((container, clip))
    }
}

async fn render(
    manager: &Arc<Manager>,
    job: &Job,
    priority: Priority,
) -> Result<(Container, Bytes), Failure> {
    let mut canceled = job.cancel.subscribe();
    let turn = manager.videos.turn(&job.request.model);
    let (_turn, base, lease) = tokio::select! {
        biased;
        _ = canceled.wait_for(|canceled| *canceled) => return Err(Failure::Canceled),
        ready = async {
            let turn = turn.lock_owned().await;
            manager
                .begin_queued(&job.request.model, Operation::VideoGeneration, priority)
                .await
                .map(|(base, lease)| (turn, base, lease))
        } => ready?,
    };
    {
        let mut progress = job.progress();
        progress.status = Status::InProgress;
        progress.started = Some(now());
    }
    let mut worker = Worker {
        manager,
        lease,
        base,
    };
    worker.lease.speech_dispatched();
    worker.run(job).await
}

pub(crate) async fn video_create(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
    headers: HeaderMap,
    ApiBytes(body): ApiBytes,
) -> Result<Json<Value>, ApiError> {
    let priority = crate::http::request_priority(&context, &headers)?;
    let request = VideoRequest::parse(&body)?;
    let manager = state.manager.clone();
    if !manager.model_serves(&request.model, Operation::VideoGeneration)? {
        return Err(not_applicable(&request.model, "a video-generation"));
    }
    if request.format == Some(Container::Mp4)
        && manager.model_adapter(&request.model) == Some(Provider::StableDiffusionCpp)
    {
        return Err(invalid(
            "stable-diffusion.cpp writes WebM. Leave 'output_format' out or set it to 'webm'.",
        ));
    }
    let job = manager.videos.submit(request, &context)?;
    let view = job.view();
    tokio::spawn(async move {
        let result = render(&manager, &job, priority).await;
        job.finish(result);
        VideoJobs::sweep(&mut manager.videos.lock());
    });
    Ok(Json(view))
}

pub(crate) async fn video_list(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
) -> Json<Value> {
    let mut jobs = state.manager.videos.lock();
    VideoJobs::sweep(&mut jobs);
    let data: Vec<Value> = jobs
        .iter()
        .rev()
        .filter(|job| job.visible_to(&context))
        .map(|job| job.view())
        .collect();
    let edge = |entry: Option<&Value>| entry.map(|entry| entry["id"].clone());
    Json(
        json!({"object": "list", "first_id": edge(data.first()), "last_id": edge(data.last()),
        "has_more": false, "data": data}),
    )
}

pub(crate) async fn video_read(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(state.manager.videos.find(&id, &context)?.view()))
}

pub(crate) async fn video_content(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let job = state.manager.videos.find(&id, &context)?;
    let clip = job.progress().clip.clone();
    let (container, clip) = clip.ok_or_else(|| {
        ApiError::new(
            StatusCode::CONFLICT,
            "video_not_ready",
            "This video has no content. Read its status first.",
        )
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, container.mime()),
            (header::CACHE_CONTROL, "no-store"),
        ],
        clip,
    )
        .into_response())
}

pub(crate) async fn video_cancel(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state.manager.videos.find(&id, &context)?;
    job.cancel.send_replace(true);
    Ok(Json(job.view()))
}

/// Stops the job when it still runs and forgets it.
pub(crate) async fn video_remove(
    State(state): State<AppState>,
    Extension(context): Extension<RequestContext>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let job = state.manager.videos.find(&id, &context)?;
    job.cancel.send_replace(true);
    state.manager.videos.lock().retain(|kept| kept.id != id);
    Ok(Json(
        json!({"id": id, "object": "video.deleted", "deleted": true}),
    ))
}

#[cfg(test)]
mod tests;
