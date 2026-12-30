pub(crate) mod card;
pub(crate) mod checkpoint;
mod durable;
mod follow_up;
mod hub;
mod layouts;
mod listing;
mod local;
pub(crate) mod native;
pub(crate) mod quant;
mod removal;
pub(crate) mod resolve;
#[cfg(test)]
pub(crate) mod test_gguf;
#[cfg(test)]
mod tests;

pub use follow_up::{
    AddWhenDone, FollowUp, Outcome as FollowUpOutcome, OutcomeState as FollowUpState,
};
pub use hub::{HubLimits, Token};
pub use listing::{Size as SearchSize, Sort as SearchSort};
pub use local::{
    Hub as LocalHub, LocalFile as LocalInventoryFile, LocalInventory, Registered, ScanInputs,
    Storage as LocalStorage, remove_cache_file, writable,
};
#[cfg(test)]
pub(crate) use removal::test_inventory;
pub use removal::{RemovalPull, RemovalTouch};
pub const LOCAL_STORE_LISTING: usize = local::STORE_LISTING;

use crate::{
    ApiError,
    artifacts::{
        ArtifactError, ArtifactRole, ArtifactSetMember, ArtifactSetOrigin, ArtifactSetSpec,
        ArtifactStore, DownloadRequest, JobState, Presence, SetOperation, SourcePolicy,
    },
    engines::{catalog::Engine, models},
};
use axum::http::StatusCode;
use futures_util::StreamExt;
use hub::{Hub, HubError, RepoInfo, RepoSummary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};

const DEFAULT_LIMIT: usize = 10;
/// Upstream pages one search reads at most while its filters drop rows.
const FILL_PAGES: usize = 3;
/// Upstream pages one task browse reads of an engine's own listing while its page is still
/// empty, so it doesn't answer with an empty page while that listing has rows left.
const EMPTY_PAGE_ENGINE_PAGES: usize = 3 * FILL_PAGES;
/// Repositories with a known layout or native name that one text search looks up when the
/// listing missed them.
const KNOWN_LOOKUPS: usize = 3;
/// Rows the all-format pass and known layouts together may add to a text search's first
/// page beyond `limit`; the repository the text names exactly may add one more.
const WIDE_ROWS: usize = 3;
const QUERY_BYTES: usize = 128;
const QUERY_TERMS: usize = 8;
const MAXIMUM_PULLS: usize = 64;
const MAXIMUM_PARTS: usize = 64;
const LOCAL_SOURCES: usize = 1024;
const IMPORTER_ID: &str = "huggingface";
const IMPORTER_VERSION: &str = "juiced-library-1";
const LOCAL_TTL: Duration = Duration::from_secs(30);
/// The wait before each automatic resume of a part whose connection dropped. Large files
/// from the hub lose a connection now and then; the pull fails only after the last one.
const NETWORK_RESUMES: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];
const NETWORK_ERROR: &str = "artifact_network";
const REMOVE_ATTEMPTS: usize = 40;

struct CachedLocal {
    key: u64,
    /// [`local::tensor_generation`] when the scan ran.
    tensors: u64,
    at: Instant,
    inventory: Arc<LocalInventory>,
}

/// Set while a task reads the tensor tables a scan queued.
static READING_TENSORS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Cache-only hits for search: repository-relative paths and blob digests of adopted weights.
#[derive(Default)]
struct CachePresence {
    paths: BTreeMap<(String, String), (std::path::PathBuf, bool)>,
    digests: BTreeMap<String, (std::path::PathBuf, bool)>,
}

impl CachePresence {
    fn find(
        &self,
        repo: &str,
        path: &str,
        digest: Option<&str>,
    ) -> Option<&(std::path::PathBuf, bool)> {
        self.paths
            .get(&(repo.to_owned(), path.to_owned()))
            .or_else(|| self.digests.get(digest?))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Task {
    Chat,
    Embeddings,
    Rerank,
    Transcription,
    Tts,
    Image,
    Video,
    #[serde(alias = "audio_generation")]
    AudioGeneration,
    #[serde(rename = "3d")]
    Model3d,
    Classify,
}

impl Task {
    fn pipeline_filter(self) -> Option<&'static str> {
        match self {
            Self::Chat | Self::Embeddings | Self::Rerank => None,
            Self::Transcription => Some("automatic-speech-recognition"),
            Self::Tts => Some("text-to-speech"),
            Self::Image => Some("text-to-image"),
            Self::Video => Some("text-to-video"),
            Self::AudioGeneration => Some("text-to-audio"),
            Self::Model3d => Some("image-to-3d"),
            Self::Classify => Some("text-classification"),
        }
    }
    fn from_pipeline(tag: &str) -> Option<Self> {
        match tag {
            "text-generation" | "image-text-to-text" | "text2text-generation" => Some(Self::Chat),
            "feature-extraction" | "sentence-similarity" => Some(Self::Embeddings),
            "text-ranking" => Some(Self::Rerank),
            "automatic-speech-recognition" => Some(Self::Transcription),
            "text-to-speech" => Some(Self::Tts),
            "text-to-audio" => Some(Self::AudioGeneration),
            "text-to-image" => Some(Self::Image),
            "text-to-video" | "image-to-video" => Some(Self::Video),
            "image-to-3d" => Some(Self::Model3d),
            "text-classification" => Some(Self::Classify),
            _ => None,
        }
    }
    /// Whether an engine's descriptor tasks include this task.
    fn served_by(self, engine: Engine) -> bool {
        let names: &[&str] = match self {
            Self::Chat => &["chat"],
            Self::Embeddings => &["embeddings"],
            Self::Rerank => &["rerank"],
            Self::Transcription => &["transcription"],
            Self::Tts => &["speech"],
            Self::Image => &["images"],
            Self::Video => &["videos"],
            Self::AudioGeneration => &["music", "sound"],
            Self::Model3d => &["3d"],
            Self::Classify => &["classify"],
        };
        engine.info().tasks.iter().any(|task| names.contains(task))
    }
    /// The task an engine serves, when it serves only one.
    fn of_engine(engine: Engine) -> Option<Self> {
        let mut tasks = [
            Self::Chat,
            Self::Embeddings,
            Self::Rerank,
            Self::Transcription,
            Self::Tts,
            Self::Image,
            Self::Video,
            Self::AudioGeneration,
            Self::Model3d,
            Self::Classify,
        ]
        .into_iter()
        .filter(|task| task.served_by(engine));
        match (tasks.next(), tasks.next()) {
            (Some(task), None) => Some(task),
            _ => None,
        }
    }
}

/// The engines that can serve a search result: the one Juiced chooses by default, then the
/// alternatives that run the same files for the entry's task and GGUF architecture.
fn runs_on(
    task: Option<Task>,
    catalog_engine: Option<Engine>,
    checkpoint: Option<checkpoint::Kind>,
    architecture: Option<&str>,
) -> Vec<Engine> {
    let primary = checkpoint
        .map(checkpoint::Kind::engine)
        .or(catalog_engine)
        .or(match task {
            None | Some(Task::Chat | Task::Embeddings | Task::Rerank) => Some(Engine::LlamaCpp),
            Some(Task::Image | Task::Video) => Some(Engine::StableDiffusionCpp),
            Some(_) => None,
        });
    let Some(primary) = primary else {
        return Vec::new();
    };
    std::iter::once(primary)
        .chain(Engine::all().filter(|engine| {
            engine.alternative_to() == Some(primary)
                && checkpoint.is_none_or(|kind| checkpoint::Kind::for_engine(*engine) == Some(kind))
                && task.is_none_or(|task| task.served_by(*engine))
                && engine
                    .architectures()
                    .is_none_or(|known| architecture.is_some_and(|found| known.contains(&found)))
        }))
        .collect()
}

/// The engine a variant's own files name before any task default: a bundle's layout, a
/// whisper.cpp ggml file, or a GGUF architecture that only one speech engine reads. The
/// architecture is the one the hub reports for the repository.
fn file_engine(
    task: Option<Task>,
    summary: Option<&RepoSummary>,
    variant: &quant::Variant,
) -> Option<Engine> {
    if let Some(engine) = layouts::known().bundle_engine(variant) {
        return Some(engine);
    }
    if !variant.roles.is_empty() || variant.checkpoint.is_some() {
        return None;
    }
    let name = quant::basename(&variant.primary).to_ascii_lowercase();
    if name.starts_with("ggml-") && name.ends_with(".bin") {
        let declared =
            summary.is_some_and(|summary| summary.tags.iter().any(|tag| tag == WHISPER_TAG));
        return (task == Some(Task::Transcription) || declared).then_some(Engine::WhisperCpp);
    }
    if !name.ends_with(".gguf") {
        return None;
    }
    match summary?.architecture.as_deref()? {
        models::PARAKEET_ARCHITECTURE => Some(Engine::Parakeet),
        models::ASR4ALL_ARCHITECTURE => Some(Engine::Asr4all),
        _ => None,
    }
}

/// The hub tag of repositories that hold a model as ComfyUI's split safetensors files.
const SINGLE_FILE_TAG: &str = "diffusion-single-file";

/// The library tag whisper.cpp model repositories declare on the hub.
const WHISPER_TAG: &str = "whisper.cpp";

fn name_part(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && !value.contains("..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(crate) fn valid_repo(value: &str) -> bool {
    value
        .split_once('/')
        .is_some_and(|(owner, name)| name_part(owner) && name_part(name))
}

pub(crate) fn valid_revision(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn valid_file(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-+".contains(&byte))
        })
}

fn library_error(status: StatusCode, code: &'static str, message: &str) -> ApiError {
    ApiError::new(status, code, message)
}

/// Hugging Face stopped the header reads that tell a repository's files apart.
fn rate_limited(wait: Duration) -> ApiError {
    let seconds = wait.as_secs().max(1);
    library_error(
        StatusCode::TOO_MANY_REQUESTS,
        "library_rate_limited",
        &format!(
            "Hugging Face is limiting requests, so Juiced can't yet tell this repository's files apart. Retry in {seconds} second{}.",
            if seconds == 1 { "" } else { "s" }
        ),
    )
}

fn removal_interrupted() -> ApiError {
    library_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "library_pull_interrupted",
        "Removing the download was interrupted. Retry.",
    )
}

fn hub_api_error(error: HubError) -> ApiError {
    match error {
        HubError::Offline => ArtifactError::Offline.into(),
        HubError::SourcePolicy => ArtifactError::SourcePolicy.into(),
        HubError::Unconfigured => library_error(
            StatusCode::SERVICE_UNAVAILABLE,
            error.code(),
            "The model hub address is not configured correctly.",
        ),
        HubError::NotFound => library_error(
            StatusCode::NOT_FOUND,
            "library_repo_not_found",
            "The model repository or revision is not available from the hub.",
        ),
        HubError::Timeout => library_error(
            StatusCode::GATEWAY_TIMEOUT,
            error.code(),
            "The model hub did not answer in time.",
        ),
        _ => library_error(
            StatusCode::BAD_GATEWAY,
            error.code(),
            "The model hub response could not be used.",
        ),
    }
}

/// One variant whose tensor tables to read, named by any of its model files.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TensorQuery {
    pub repo: String,
    pub file: String,
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchQuery {
    pub q: Option<String>,
    /// `false` answers from cached hub pages and local files only.
    pub hub: Option<bool>,
    pub task: Option<Task>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
    /// Narrows results to what one engine runs; vllm, onnxruntime and thenoise search
    /// original checkpoints, any other engine searches GGUF files.
    #[serde(default)]
    pub engine: Option<String>,
    /// Looks up one repository by id instead of searching, so a model's own repository is
    /// found even when search ranks it low.
    #[serde(default)]
    pub repo: Option<String>,
    /// Hub order; `match` re-ranks each page by how well the name matches `q`. Defaults to
    /// `match` with text and `trending` without.
    #[serde(default)]
    pub sort: Option<listing::Sort>,
    /// Parameter-count class, applied by the hub.
    #[serde(default)]
    pub size: Option<listing::Size>,
    /// Keeps repositories whose smallest variant, plus 15% for context, fits this many bytes.
    #[serde(default)]
    pub fit_bytes: Option<u64>,
}

/// Repository paths of the companions a stored model was downloaded with.
#[derive(Debug, Default)]
pub struct KeptCompanions {
    pub projector: Option<String>,
    pub drafter: Option<String>,
    /// The other parts of a split model, one of which may be its per-layer table.
    pub parts: Vec<String>,
}

#[derive(Debug)]
pub struct UpdateFiles {
    pub files: Vec<String>,
    pub skip_projector: bool,
    /// What changed from the companions the model had, for the operator.
    pub notes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRequest {
    pub repo: String,
    pub file: Option<String>,
    pub files: Option<Vec<String>>,
    pub revision: Option<String>,
    pub expected_generation: u64,
    #[serde(default)]
    pub then: Option<AddWhenDone>,
    /// Leaves out the vision projector a pull adds by default when it names none.
    #[serde(default)]
    pub skip_projector: bool,
}

struct Entry {
    id: String,
    repo: String,
    name: String,
    task: Option<Task>,
    source: &'static str,
    summary: Option<RepoSummary>,
    revision: Option<String>,
    metadata: &'static str,
    metadata_error: Option<&'static str>,
    /// Why some file roles rest on names alone after the repository opened.
    metadata_note: Option<&'static str>,
    retry_after: Option<Duration>,
    files_truncated: Option<bool>,
    variants: Option<Vec<quant::Variant>>,
    adapters: Vec<resolve::Adapter>,
    parameters: Option<u64>,
    estimate: Option<listing::Estimate>,
    /// Where this row sits in the hub listing, for rows that came from it.
    listed: Option<Listed>,
    /// Branches of an EXL3 repository that publishes each bitrate on its own branch; their
    /// checkpoints are read when the repository is opened.
    branches: Option<Vec<String>>,
}

/// A listed row's place in the hub listing: its order in this request and where the listing
/// resumes right after it (`None` past the last row).
#[derive(Clone, Debug)]
struct Listed {
    ordinal: usize,
    after: Position,
}

/// Where a listing resumes: an upstream page (`None` for the first) and how many of its rows
/// were already read. Encoded as the upstream cursor alone when no row was read, else as
/// `<rows>.<upstream cursor>`; the hub's cursors never hold a dot.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Resume {
    upstream: Option<String>,
    skip: usize,
}

impl Resume {
    const MAX_SKIP: usize = 1000;

    fn parse(value: &str) -> Option<Self> {
        let Some((skip, upstream)) = value.split_once('.') else {
            return hub::valid_cursor(value).then(|| Self {
                upstream: Some(value.to_owned()),
                skip: 0,
            });
        };
        let skip =
            (!skip.is_empty() && skip.len() <= 4 && skip.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| skip.parse().ok())
                .flatten()
                .filter(|skip| *skip <= Self::MAX_SKIP)?;
        let upstream = match upstream {
            "" => None,
            cursor if hub::valid_cursor(cursor) => Some(cursor.to_owned()),
            _ => return None,
        };
        Some(Self { upstream, skip })
    }

    fn encode(&self) -> String {
        match (&self.upstream, self.skip) {
            (Some(upstream), 0) => upstream.clone(),
            (upstream, skip) => format!("{skip}.{}", upstream.as_deref().unwrap_or("")),
        }
    }
}

/// Where a listing resumes in each upstream stream it merges, `None` for a stream read to its
/// end. One stream encodes as its [`Resume`]; several join theirs with `~`, an empty field
/// for a finished stream.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Position(Vec<Option<Resume>>);

impl Position {
    fn start(streams: usize) -> Self {
        Self(vec![Some(Resume::default()); streams])
    }

    fn parse(value: &str, streams: usize) -> Option<Self> {
        if streams == 1 {
            return Resume::parse(value).map(|resume| Self(vec![Some(resume)]));
        }
        let fields: Vec<&str> = value.split('~').collect();
        if fields.len() != streams {
            return None;
        }
        let lanes = fields
            .into_iter()
            .map(|field| match field {
                "" => Some(None),
                field => Resume::parse(field).map(Some),
            })
            .collect::<Option<Vec<_>>>()?;
        lanes.iter().any(Option::is_some).then_some(Self(lanes))
    }

    /// `None` once every stream was read to its end.
    fn encode(&self) -> Option<String> {
        if self.0.iter().all(Option::is_none) {
            return None;
        }
        Some(
            self.0
                .iter()
                .map(|lane| lane.as_ref().map(Resume::encode).unwrap_or_default())
                .collect::<Vec<_>>()
                .join("~"),
        )
    }
}

/// One upstream stream of a listing: the text it sends, which of its rows it keeps, where it
/// resumes and the page holding that row.
struct Lane<'a> {
    stream: hub::Stream,
    query: &'a str,
    rows: &'a Rows,
    resume: Option<Resume>,
    page: Option<Arc<hub::SearchPage>>,
    /// Upstream pages this request read for it.
    reads: usize,
    /// Rows this request took from it.
    passed: usize,
}

impl Lane<'_> {
    fn head(&self) -> Option<&RepoSummary> {
        self.page.as_ref()?.repos.get(self.resume.as_ref()?.skip)
    }

    /// Stopped at this request's read cap with more of the stream left.
    fn capped(&self) -> bool {
        self.resume.is_some() && self.head().is_none()
    }

    /// Takes the head row and moves past it, onto the next upstream page after the last row.
    fn advance(&mut self) {
        let (Some(resume), Some(page)) = (&mut self.resume, &self.page) else {
            return;
        };
        self.passed += 1;
        resume.skip += 1;
        if resume.skip >= page.repos.len() {
            self.resume = page.next_cursor.clone().map(|next| Resume {
                upstream: Some(next),
                skip: 0,
            });
            self.page = None;
        }
    }
}

impl Entry {
    /// The GGUF architecture Hugging Face reports for the repository.
    fn architecture(&self) -> Option<&str> {
        self.summary.as_ref()?.architecture.as_deref()
    }

    fn model_class(&self) -> Option<&str> {
        self.summary.as_ref()?.model_class.as_deref()
    }

    /// The engine the repository's pin or a variant's files name.
    fn pinned(&self, variant: Option<&quant::Variant>) -> Option<Engine> {
        layouts::known().engine(&self.repo).or_else(|| {
            variant.and_then(|variant| file_engine(self.task, self.summary.as_ref(), variant))
        })
    }

    fn runs_on(&self, variant: Option<&quant::Variant>) -> Vec<Engine> {
        if let Some(variant) =
            variant.filter(|variant| variant.checkpoint.is_none() && variant.roles.is_empty())
        {
            let summary = model_summary(
                self.summary.as_ref(),
                self.variants.as_deref().unwrap_or_default(),
            );
            return gguf_engines(&self.repo, self.task, summary, variant);
        }
        runs_on(
            self.task,
            self.pinned(variant),
            variant.and_then(|variant| variant.checkpoint),
            self.architecture().or_else(|| self.model_class()),
        )
    }
}

pub(crate) fn adapter_mismatch(adapter: Option<&str>, model: &str) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "adapter_architecture_mismatch",
        format!(
            "This adapter was trained for the {} architecture, but the model is {model}. An adapter only works on a model of its own architecture.",
            adapter.unwrap_or("an unknown")
        ),
    )
}

/// Why a variant can't run: no engine takes its task in this file format.
const NO_ENGINE: &str = "no_engine";
/// Why a file is no build at all: a companion of the repository's language models, such as a
/// speech encoder, that no engine loads alone.
const COMPANION: &str = "companion";

fn no_engine() -> ApiError {
    library_error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "library_no_engine",
        "No Juiced engine runs this model in this file format.",
    )
}

/// Text-to-speech weights run only in the layouts `known_layouts.json` pins an engine or file
/// set for; a GGUF or ONNX speech model elsewhere has no Juiced engine. Any other GGUF build
/// runs where [`gguf_engines`] finds an engine. A file no engine finds whose whole header has
/// no context length, beside language-model builds by header, is their [`COMPANION`], as is an
/// image model's text encoder or VAE, whose GGUF often declares no architecture.
fn mark_engineless(
    repo: &str,
    task: Option<Task>,
    summary: Option<&RepoSummary>,
    variants: &mut [quant::Variant],
) {
    let speech = task == Some(Task::Tts) && layouts::known().repo(repo).is_none();
    let summary = model_summary(summary, variants);
    let language = variants.iter().any(|variant| {
        variant
            .header
            .as_ref()
            .is_some_and(|header| header.language)
    });
    let models = variants
        .iter()
        .any(|variant| !listing::names_image_companion(&variant.primary));
    for variant in variants {
        if variant.checkpoint.is_some() || !variant.roles.is_empty() {
            continue;
        }
        let engines = gguf_engines(repo, task, summary, variant);
        let companion = match &variant.header {
            Some(header) => language && !header.language,
            None => models && listing::names_image_companion(&variant.primary),
        };
        if engines.is_empty() && companion && variant.unsupported.is_none() {
            variant.unsupported = Some(COMPANION);
        } else if speech || engines.is_empty() {
            variant.unsupported.get_or_insert(NO_ENGINE);
        }
    }
}

/// The hub's summary when it can describe the repository's model files: not when it
/// summarises the projector beside them.
fn model_summary<'a>(
    summary: Option<&'a RepoSummary>,
    variants: &[quant::Variant],
) -> Option<&'a RepoSummary> {
    let files = || {
        variants.iter().flat_map(|variant| {
            std::iter::once(variant.primary.as_str())
                .chain(variant.projectors.iter().map(|file| file.path.as_str()))
        })
    };
    summary.filter(|summary| !listing::summarises_projector(summary, files()))
}

/// The engines that run a GGUF build, decided by the file's own evidence before the
/// repository's task. A file whose header carries `<architecture>.context_length` is a
/// language model, which llama.cpp runs whatever the repository is tagged, chatting for a
/// task whose answer is text (a speech-recognition model takes audio input beside its
/// projector); a task whose answer is media it can't serve alone. An encoder (attention not
/// causal, such as a reranker with a classifier head) writes no text, so it never chats, and a
/// reranker converted without its ranking head can't rank. A complete header without
/// one is a diffusion image model or a companion, such as an audio encoder, that llama.cpp
/// can't load. Until the header is read, the hub's summary of a model file stands in for it,
/// then the task.
fn gguf_engines(
    repo: &str,
    task: Option<Task>,
    summary: Option<&RepoSummary>,
    variant: &quant::Variant,
) -> Vec<Engine> {
    let summarised = summary.and_then(|summary| summary.architecture.as_deref());
    let pinned = layouts::known()
        .engine(repo)
        .or_else(|| file_engine(task, summary, variant));
    if pinned.is_some() {
        return runs_on(task, pinned, None, summarised);
    }
    let header = variant.header.as_ref().map(|header| {
        (
            header.architecture.as_str(),
            header.language,
            header.encoder,
        )
    });
    let stated = summary
        .filter(|summary| summary.context_length.is_some())
        .and_then(|summary| {
            Some((
                summary.architecture.as_deref()?,
                true,
                summary.causal == Some(false),
            ))
        });
    let ranking = variant.header.as_ref().is_some_and(|header| {
        crate::profiles::pooled(header.pooling, None, false)
            == Some(crate::profiles::Pooled::Rerank)
    });
    match header.or(stated) {
        Some((architecture, _, _)) if models::TRANSCRIBER_ARCHITECTURES.contains(&architecture) => {
            vec![Engine::LlamaCpp]
        }
        Some((architecture, true, _)) if listing::encoder_architecture(architecture) => Vec::new(),
        Some((architecture, true, encoder)) => {
            let ranks = encoder || ranking;
            let task = match task {
                Some(Task::Rerank) if variant.header.is_some() && !ranks => return Vec::new(),
                Some(Task::Classify) if ranks => Some(Task::Rerank),
                Some(Task::Transcription | Task::Classify) if !encoder => Some(Task::Chat),
                task => task,
            };
            runs_on(task, None, None, Some(architecture))
        }
        Some((architecture, false, _)) => {
            let task = if listing::video_architecture(architecture) {
                return video_engines(repo, variant, architecture);
            } else if listing::image_architecture(architecture) {
                Some(Task::Image)
            } else if task == Some(Task::Video) {
                return Vec::new();
            } else {
                task
            };
            let engines = runs_on(task, None, None, Some(architecture));
            let unclaimed = engines.iter().all(|engine| {
                engine
                    .architectures()
                    .is_none_or(|known| !known.contains(&architecture))
            });
            if engines.first() == Some(&Engine::LlamaCpp) && unclaimed {
                Vec::new()
            } else {
                engines
            }
        }
        None if summary.is_some_and(listing::unserved_encoder)
            || listing::names_image_companion(&variant.primary) =>
        {
            Vec::new()
        }
        None if summarised.is_some_and(listing::image_architecture) => {
            runs_on(Some(Task::Image), None, None, summarised)
        }
        None if summarised.is_some_and(listing::video_architecture) => {
            video_engines(repo, variant, summarised.unwrap_or_default())
        }
        None if task == Some(Task::Video)
            || task.is_none() && summary.is_some_and(listing::unserved_media) =>
        {
            Vec::new()
        }
        None => runs_on(task, None, None, summarised),
    }
}

fn video_engines(repo: &str, variant: &quant::Variant, architecture: &str) -> Vec<Engine> {
    let named = |text: &str| text.to_ascii_lowercase().contains("wan");
    // Other models declare Wan's architecture, such as MiniMax-H3, and need other encoders.
    if !(named(&variant.primary) || named(repo)) || listing::names_partial_video(&variant.primary) {
        return Vec::new();
    }
    runs_on(Some(Task::Video), None, None, Some(architecture))
}

/// How Discover lists an engine whose format no hub filter selects: the hub stream, the text
/// that narrows it when the search has none, and what the console says about the search.
/// Each row is then kept only for the files the engine runs.
struct EngineListing {
    stream: hub::Stream,
    text: Option<&'static str>,
    note: &'static str,
}

fn engine_listing(engine: Engine) -> Option<EngineListing> {
    let (stream, text, note) = match engine {
        Engine::WhisperCpp => (
            hub::Stream::Tag(WHISPER_TAG),
            None,
            "whisper.cpp runs ggml .bin files. Juiced lists repositories tagged whisper.cpp on Hugging Face; search by name for one without the tag.",
        ),
        Engine::Parakeet => (
            hub::Stream::Tag("parakeet.cpp"),
            None,
            "Parakeet runs GGUF files of the parakeet architecture. Juiced lists repositories tagged parakeet.cpp on Hugging Face; search by name for one without the tag.",
        ),
        Engine::Kokoros => (
            hub::Stream::Tag("onnx"),
            Some("kokoro"),
            "Hugging Face can't filter by Kokoro's layout, an ONNX model beside a voices .bin pack, so Juiced searches ONNX repositories for kokoro and keeps those laid out that way.",
        ),
        Engine::Moonshine => (
            hub::Stream::Tag("onnx"),
            Some("moonshine"),
            "Hugging Face can't filter by Moonshine's layout, a folder of streaming .ort files with streaming_config.json, so Juiced searches ONNX repositories for moonshine and keeps those laid out that way.",
        ),
        Engine::Asr4all => (
            hub::Stream::Gguf,
            Some("asr4all"),
            "Hugging Face can't filter by GGUF architecture, so Juiced searches GGUF repositories for asr4all and keeps those whose files are asr4all models.",
        ),
        Engine::AceStep => (
            hub::Stream::Gguf,
            Some("ace-step"),
            "ACE-Step runs a set of GGUF files that only their headers tell apart, so Juiced lists repositories laid out like a set it knows.",
        ),
        Engine::ThinkSound => (
            hub::Stream::Gguf,
            Some("thinksound"),
            "ThinkSound runs a set of GGUF files that only their headers tell apart, so Juiced lists repositories laid out like a set it knows.",
        ),
        Engine::Trellis => (
            hub::Stream::Gguf,
            Some("trellis"),
            "TRELLIS runs a set of GGUF files that only their headers tell apart, so Juiced lists repositories laid out like a set it knows.",
        ),
        Engine::OpenMoss => (
            hub::Stream::Gguf,
            Some("moss"),
            "OpenMOSS runs a GGUF beside its .extras.gguf sidecar. Hugging Face can't filter by that layout, so Juiced searches GGUF repositories for moss and keeps those laid out that way.",
        ),
        Engine::TheNoise => (
            hub::Stream::Tag(SINGLE_FILE_TAG),
            None,
            "TheNoise runs a diffusion model beside its VAE and text encoder. Juiced lists repositories tagged diffusion-single-file on Hugging Face and keeps those laid out that way; search by name for one without the tag.",
        ),
        _ => return None,
    };
    Some(EngineListing { stream, text, note })
}

/// Whether filters the hub can't apply may drop rows, so more pages are read to fill one.
fn fills_query(rows: &Rows, fit_bytes: Option<u64>) -> bool {
    rows.checkpoints || fit_bytes.is_some() || rows.task.is_some() || rows.engine.is_some()
}

/// What a search keeps from each listed repository.
struct Rows {
    /// Original checkpoints only, never GGUF repositories.
    checkpoints: bool,
    task: Option<Task>,
    wanted_kind: Option<checkpoint::Kind>,
    fit_bytes: Option<u64>,
    /// The parameter class asked of the hub, whose count may describe an adapter or one shard.
    size: Option<listing::Size>,
    engine: Option<Engine>,
    /// The engine's files decide which rows stay, not the hub's pipeline tag.
    by_files: bool,
    /// Leaves out rows no Juiced engine runs. A text search keeps them, with the reason,
    /// since the words named them.
    runnable_only: bool,
}

/// Keeps only the variants `engine` runs; `false` when none remain. The architecture is the
/// one the hub reports, so a row without it is kept only by engines that read any.
fn runs_with(entry: &mut Entry, engine: Engine) -> bool {
    if entry.branches.is_some() {
        return checkpoint::Kind::for_engine(engine) == Some(checkpoint::Kind::Exl3);
    }
    let Some(variants) = &entry.variants else {
        return entry.runs_on(None).contains(&engine);
    };
    let variants: Vec<quant::Variant> = variants
        .iter()
        .filter(|variant| entry.runs_on(Some(variant)).contains(&engine))
        .cloned()
        .collect();
    let kept = !variants.is_empty();
    entry.variants = Some(variants);
    kept
}

/// An EXL3 repository whose default branch holds no checkpoint publishes its bitrates on
/// other branches, which only a read of its branches finds.
fn branch_published(entry: &Entry) -> bool {
    entry
        .summary
        .as_ref()
        .and_then(|summary| summary.formats)
        .is_some_and(|formats| formats.exl3)
        && entry
            .variants
            .as_ref()
            .is_none_or(|variants| variants.iter().all(|variant| variant.checkpoint.is_none()))
}

/// An entry for a repository looked up by name, before its files are applied.
fn repo_entry(repo: &str, info: &RepoInfo) -> Entry {
    Entry {
        id: repo.to_owned(),
        repo: repo.to_owned(),
        name: repo
            .split_once('/')
            .map_or(repo, |(_, name)| name)
            .to_owned(),
        task: listing::classify_files(
            &info.summary,
            info.files.iter().map(|file| file.path.as_str()),
        ),
        source: "huggingface",
        summary: None,
        revision: None,
        metadata: "unavailable",
        metadata_error: None,
        metadata_note: None,
        retry_after: None,
        files_truncated: None,
        variants: None,
        parameters: None,
        estimate: None,
        listed: None,
        branches: None,
        adapters: Vec::new(),
    }
}

struct LocalFile {
    repo: String,
    revision: String,
    file: quant::FileMeta,
}

#[derive(Clone, Debug)]
enum PartStatus {
    Present {
        job: Option<String>,
    },
    Queued,
    Job {
        id: String,
        state: JobState,
        downloaded_bytes: u64,
        reused: bool,
    },
    Failed(&'static str),
}

#[derive(Clone, Debug)]
struct Part {
    file: String,
    name: Option<String>,
    request: DownloadRequest,
    status: PartStatus,
}

#[derive(Clone, Debug)]
enum SetState {
    Pending,
    Published,
    Failed(&'static str),
}

#[derive(Debug)]
struct PlannedSet {
    id: String,
    specification: ArtifactSetSpec,
    state: SetState,
}

#[derive(Debug)]
struct PullRecord {
    id: String,
    key: String,
    repo: String,
    revision: String,
    label: Option<String>,
    parts: Vec<Part>,
    set: Option<PlannedSet>,
    checkpoint: Option<checkpoint::Kind>,
    follow_up: Option<follow_up::Saved>,
    /// Finished with nothing left to do here: it asked for no model, or one made another
    /// way runs its files.
    released: bool,
    /// Removed by the operator. Its driver holds the record past its removal and may be
    /// starting a queued part as it is removed, so it stops and cancels what it started.
    removed: bool,
}

impl PullRecord {
    /// A checkpoint is named after its repository and a known file set by its native name;
    /// a set's first file (`ss_flow.gguf`) says nothing about the model.
    fn suggested_id(&self) -> Option<String> {
        if self.checkpoint == Some(checkpoint::Kind::Exl3)
            && let Some(branch) = self.label.as_deref().filter(|label| *label != "Checkpoint")
        {
            return Some(format!("{}-{branch}", suggested_id(&self.repo)));
        }
        if self.checkpoint.is_some() {
            return Some(suggested_id(&self.repo));
        }
        let primary = self.parts.first()?.file.as_str();
        layouts::known()
            .set_for(&self.repo, primary)
            .map(|set| set.name.clone())
    }

    fn state(&self) -> (&'static str, Option<&'static str>) {
        if let Some(code) = self.parts.iter().find_map(|part| match part.status {
            PartStatus::Failed(code) => Some(code),
            _ => None,
        }) {
            return ("failed", Some(code));
        }
        if self
            .parts
            .iter()
            .all(|part| matches!(part.status, PartStatus::Present { .. }))
        {
            return match self.set.as_ref().map(|set| &set.state) {
                None | Some(SetState::Published) => ("complete", None),
                Some(SetState::Pending) => ("publishing", None),
                Some(SetState::Failed(code)) => ("failed", Some(code)),
            };
        }
        if self.parts.iter().any(|part| {
            matches!(
                part.status,
                PartStatus::Job {
                    state: JobState::Paused | JobState::Interrupted | JobState::Failed,
                    ..
                }
            )
        }) {
            return ("waiting", None);
        }
        ("downloading", None)
    }
    fn terminal(&self) -> bool {
        matches!(self.state().0, "complete" | "failed")
    }
    fn view(&self) -> Value {
        let (state, error) = self.state();
        let files: Vec<Value> = self
            .parts
            .iter()
            .map(|part| {
                let (status, job, downloaded, reused, error) = match &part.status {
                    PartStatus::Present { job } => {
                        (json!("present"), job.clone(), None, false, None)
                    }
                    PartStatus::Queued => (json!("queued"), None, None, false, None),
                    PartStatus::Job {
                        id,
                        state,
                        downloaded_bytes,
                        reused,
                    } => (
                        serde_json::to_value(state).unwrap_or(Value::Null),
                        Some(id.clone()),
                        Some(*downloaded_bytes),
                        *reused,
                        None,
                    ),
                    PartStatus::Failed(code) => (json!("failed"), None, None, false, Some(*code)),
                };
                json!({
                    "file": part.file, "member": part.name, "bytes": part.request.expected_bytes,
                    "sha256": part.request.expected_sha256, "source_url": part.request.source_url,
                    "state": status, "job": job, "reused_job": reused,
                    "downloaded_bytes": downloaded, "error": error,
                })
            })
            .collect();
        let jobs: Vec<&str> = self
            .parts
            .iter()
            .filter_map(|part| match &part.status {
                PartStatus::Job { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let (set_state, set_error) = match self.set.as_ref().map(|set| &set.state) {
            None => (None, None),
            Some(SetState::Pending) => (Some("pending"), None),
            Some(SetState::Published) => (Some("published"), None),
            Some(SetState::Failed(code)) => (Some("failed"), Some(*code)),
        };
        json!({
            "schema_version": 1, "pull": self.id, "state": state, "error": error,
            "repo": self.repo, "revision": self.revision, "label": self.label,
            "file": self.parts.first().map(|part| part.file.as_str()),
            "provenance": {
                "source": "huggingface", "repo": self.repo, "revision": self.revision,
                "files": self.parts.iter().map(|part| part.file.as_str()).collect::<Vec<_>>(),
            },
            "files": files, "jobs": jobs,
            "format": self.checkpoint,
            "engine": self.checkpoint.map(|kind| kind.engine().name()),
            "suggested_id": self.suggested_id(),
            "set": self.set.as_ref().map(|set| set.id.as_str()),
            "set_state": set_state, "set_error": set_error,
            "then": follow_up::view(self.follow_up.as_ref()),
        })
    }
}

pub struct Library {
    hub: Hub,
    policy: SourcePolicy,
    poll: Duration,
    pulls: Mutex<Vec<Arc<Mutex<PullRecord>>>>,
    local_scan: tokio::sync::Mutex<()>,
    local: Mutex<Option<CachedLocal>>,
    journal: std::sync::OnceLock<Arc<crate::acquisitions::Journal>>,
    updates: Mutex<(u64, BTreeMap<String, bool>)>,
    following: Mutex<BTreeSet<String>>,
    finished: tokio::sync::Notify,
    headers: Mutex<BTreeMap<String, Arc<crate::profiles::GgufEvidence>>>,
    host: Mutex<resolve::Host>,
    /// Header reads in flight per repository, shared by every opening and tensor read.
    repo_reads: Mutex<BTreeMap<String, std::sync::Weak<tokio::sync::Semaphore>>>,
}

/// What opening a repository learned from its files' headers.
#[derive(Default)]
struct HeaderPass {
    headers: resolve::Headers,
    /// Wanted headers the pass could not read; their files are taken by their names.
    unread: usize,
    /// How long until the hub's rate limit lets header reads resume, when it stopped some.
    rate_limited: Option<Duration>,
    /// More files wanted reading than one opening reads.
    capped: bool,
}

impl HeaderPass {
    /// Why some roles rest on file names alone, for the detail view.
    fn note(&self) -> Option<&'static str> {
        if self.rate_limited.is_some() {
            Some("headers_rate_limited")
        } else if self.unread > 0 {
            Some("headers_unread")
        } else if self.capped {
            Some("headers_capped")
        } else {
            None
        }
    }
}

/// Header reads kept in memory, by file SHA-256.
const HEADER_CACHE: usize = 4096;
/// Concurrent header reads for one repository.
const HEADER_READS: usize = 4;

impl Library {
    pub fn from_environment(policy: SourcePolicy) -> Self {
        let base = std::env::var(hub::BASE_VARIABLE)
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| hub::DEFAULT_BASE.to_owned());
        let base = hub::parse_base(&base);
        let token = Token::from_environment(base.as_ref());
        Self::new(
            base,
            token,
            policy,
            HubLimits::default(),
            Duration::from_millis(250),
        )
    }

    pub fn new(
        base: Option<reqwest::Url>,
        token: Option<Token>,
        policy: SourcePolicy,
        limits: HubLimits,
        poll: Duration,
    ) -> Self {
        Self {
            hub: Hub::new(base, token, policy, limits),
            policy,
            poll,
            pulls: Mutex::new(Vec::new()),
            local_scan: tokio::sync::Mutex::new(()),
            local: Mutex::new(None),
            journal: std::sync::OnceLock::new(),
            updates: Mutex::new((0, BTreeMap::new())),
            following: Mutex::new(BTreeSet::new()),
            finished: tokio::sync::Notify::new(),
            headers: Mutex::new(BTreeMap::new()),
            host: Mutex::new(resolve::Host::default()),
            repo_reads: Mutex::new(BTreeMap::new()),
        }
    }

    /// Records the memory the host rule sizes default variants against.
    pub fn note_host(&self, host: resolve::Host) {
        *self.host.lock().unwrap_or_else(|error| error.into_inner()) = host;
    }

    fn known_host(&self) -> resolve::Host {
        *self.host.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Headers already read for `files`, from memory or the artifact store, without network.
    fn cached_headers(
        &self,
        store: Option<&ArtifactStore>,
        files: &[quant::FileMeta],
    ) -> resolve::Headers {
        let mut headers = resolve::Headers::new();
        for file in files {
            if let Some(evidence) = self.cached_header(store, file, false) {
                headers.insert(file.path.clone(), evidence);
            }
        }
        headers
    }

    /// The read limit shared by every header read of `repo`.
    fn repo_permits(&self, repo: &str) -> Arc<tokio::sync::Semaphore> {
        let key = repo.to_ascii_lowercase();
        let mut reads = self
            .repo_reads
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(permits) = reads.get(&key).and_then(std::sync::Weak::upgrade) {
            return permits;
        }
        reads.retain(|_, permits| permits.strong_count() > 0);
        let permits = Arc::new(tokio::sync::Semaphore::new(HEADER_READS));
        reads.insert(key, Arc::downgrade(&permits));
        permits
    }

    /// A cached header; with `tensors`, only one whose whole tensor table was read.
    fn cached_header(
        &self,
        store: Option<&ArtifactStore>,
        file: &quant::FileMeta,
        tensors: bool,
    ) -> Option<crate::profiles::GgufEvidence> {
        let digest = file.sha256.as_deref()?;
        let memory = self
            .headers
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(digest)
            .cloned();
        let evidence = match memory {
            Some(evidence) => (*evidence).clone(),
            None => {
                let evidence = store?.remembered_header(digest)?;
                self.keep_header(None, digest, &evidence);
                evidence
            }
        };
        let named = evidence.tensors_named
            || !evidence.complete
            || evidence.tensor_count > crate::profiles::NAMED_TENSORS;
        (named && (!tensors || evidence.tensors.is_some())).then_some(evidence)
    }

    fn keep_header(
        &self,
        store: Option<&ArtifactStore>,
        digest: &str,
        evidence: &crate::profiles::GgufEvidence,
    ) {
        {
            let mut headers = self
                .headers
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if headers.len() >= HEADER_CACHE && !headers.contains_key(digest) {
                headers.pop_first();
            }
            headers.insert(digest.to_owned(), Arc::new(evidence.clone()));
        }
        if let Some(store) = store {
            store.remember_header(digest, evidence);
        }
    }

    /// Reads the headers of `wanted` files the cache lacks, at most four at a time for the
    /// repository; `true` beside a file reads its whole tensor table. Failed reads are not
    /// kept, so the next opening tries again; the pass counts them.
    async fn read_headers(
        &self,
        store: Option<&Arc<ArtifactStore>>,
        repo: &str,
        revision: &str,
        wanted: Vec<(quant::FileMeta, bool)>,
    ) -> HeaderPass {
        let mut pass = HeaderPass::default();
        let mut missing = Vec::new();
        for (file, full) in wanted {
            match self.cached_header(store.map(Arc::as_ref), &file, full) {
                Some(evidence) => {
                    pass.headers.insert(file.path.clone(), evidence);
                }
                None => missing.push((file, full)),
            }
        }
        if missing.is_empty() {
            return pass;
        }
        if self.hub.blocked().is_some() || !valid_revision(revision) {
            pass.unread = missing
                .iter()
                .filter(|(file, _)| resolve::settles_variants(&file.path))
                .count();
            return pass;
        }
        let permits = self.repo_permits(repo);
        let mut reads = futures_util::stream::iter(missing)
            .map(|(file, tensors)| {
                let permits = permits.clone();
                async move {
                    let _permit = permits.acquire_owned().await;
                    let result = self.hub.read_header(repo, revision, &file, tensors).await;
                    (file, result)
                }
            })
            .buffer_unordered(HEADER_READS);
        while let Some((file, result)) = reads.next().await {
            let evidence = match result {
                Ok(evidence) => evidence,
                Err(_) if !resolve::settles_variants(&file.path) => continue,
                Err(error) => {
                    pass.unread += 1;
                    if error == HubError::RateLimited {
                        pass.rate_limited = self.hub.rate_limit_remaining().or(pass.rate_limited);
                    }
                    continue;
                }
            };
            if let Some(digest) = &file.sha256 {
                let store = store.cloned();
                let digest = digest.clone();
                let kept = evidence.clone();
                self.keep_header(None, &digest, &kept);
                if let Some(store) = store {
                    let _ =
                        tokio::task::spawn_blocking(move || store.remember_header(&digest, &kept))
                            .await;
                }
            }
            pass.headers.insert(file.path.clone(), evidence);
        }
        pass
    }

    /// Opens a repository: reads the headers that settle its files' roles, at most
    /// [`resolve::MAXIMUM_HEADER_READS`] of them.
    async fn opened_headers(
        &self,
        store: Option<&Arc<ArtifactStore>>,
        info: &RepoInfo,
    ) -> HeaderPass {
        let headers = self.cached_headers(store.map(Arc::as_ref), &info.files);
        let mut wanted = resolve::wanted_headers(&info.files, &headers);
        let capped = wanted
            .iter()
            .skip(resolve::MAXIMUM_HEADER_READS)
            .any(|file| resolve::settles_variants(&file.path));
        wanted.truncate(resolve::MAXIMUM_HEADER_READS);
        let mut pass = match info.revision.as_deref() {
            Some(revision) => {
                let wanted = wanted.into_iter().map(|file| (file, false)).collect();
                self.read_headers(store, &info.id, revision, wanted).await
            }
            None => HeaderPass {
                unread: wanted
                    .iter()
                    .filter(|file| resolve::settles_variants(&file.path))
                    .count(),
                ..HeaderPass::default()
            },
        };
        pass.capped = capped;
        pass.headers.extend(headers);
        pass
    }

    /// Reads the whole tensor table of each model file of one GGUF variant: bits per weight,
    /// the bytes of each tensor type and the exact bytes of per-layer tables inside the files.
    /// Read only when asked, since a big model's table ends about 11 MB into its first file;
    /// kept by file SHA-256 like any header.
    pub async fn tensors(
        &self,
        store: Option<Arc<ArtifactStore>>,
        query: TensorQuery,
    ) -> Result<Value, ApiError> {
        let invalid = |message: &str| {
            library_error(StatusCode::BAD_REQUEST, "invalid_library_tensors", message)
        };
        if !valid_repo(&query.repo) {
            return Err(invalid("Use a repository identifier like owner/name."));
        }
        if !valid_file(&query.file) {
            return Err(invalid("Use a repository-relative model file path."));
        }
        if query
            .revision
            .as_deref()
            .is_some_and(|revision| !valid_revision(revision))
        {
            return Err(invalid("Use a full 40-character commit revision."));
        }
        if let Some(error) = self.hub.blocked() {
            return Err(hub_api_error(error));
        }
        let (info, _) = self
            .hub
            .info(&query.repo, query.revision.as_deref(), false)
            .await
            .map_err(hub_api_error)?;
        let revision = info.revision.clone().ok_or_else(|| {
            library_error(
                StatusCode::BAD_GATEWAY,
                "library_revision_unknown",
                "The hub did not report the commit for this repository.",
            )
        })?;
        let pass = self.opened_headers(store.as_ref(), &info).await;
        if let Some(wait) = pass.rate_limited {
            return Err(rate_limited(wait));
        }
        let variants = resolve::variants(&info.files, &pass.headers, true);
        let variant = variants
            .iter()
            .find(|variant| variant.primary == query.file)
            .or_else(|| {
                variants.iter().find(|variant| {
                    variant.files.iter().any(|file| file.path == query.file)
                        && variant
                            .table_file()
                            .is_none_or(|table| table.path != query.file)
                })
            })
            .filter(|variant| variant.checkpoint.is_none() && variant.roles.is_empty())
            .ok_or_else(|| {
                library_error(
                    StatusCode::NOT_FOUND,
                    "library_file_not_found",
                    "Name a GGUF model file of this repository revision.",
                )
            })?;
        if variant.unsupported.is_some() || !variant.complete {
            return Err(library_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "library_tensors_unavailable",
                "Only a complete model a Juiced engine can run has its tensor table read.",
            ));
        }
        let table = variant.table_file().map(|file| file.path.clone());
        let wanted: Vec<(quant::FileMeta, bool)> = variant
            .files
            .iter()
            .filter(|file| Some(&file.path) != table.as_ref())
            .map(|file| (file.clone(), true))
            .collect();
        let read = self
            .read_headers(store.as_ref(), &info.id, &revision, wanted.clone())
            .await;
        if let Some(wait) = read.rate_limited {
            return Err(rate_limited(wait));
        }
        let stats: Option<Vec<&crate::tensors::TensorStats>> = wanted
            .iter()
            .map(|(file, _)| read.headers.get(&file.path)?.tensors.as_ref())
            .collect();
        let Some(stats) = stats else {
            return Err(library_error(
                StatusCode::BAD_GATEWAY,
                "library_tensors_unread",
                "Hugging Face did not return this model's tensor table. Retry.",
            ));
        };
        let stats = crate::tensors::TensorStats::merge(&stats);
        let model = variant.model_bytes();
        Ok(json!({
            "repo": info.id,
            "revision": revision,
            "file": variant.primary,
            "label": variant.label,
            "files": wanted.iter().map(|(file, _)| &file.path).collect::<Vec<_>>(),
            "model_bytes": model,
            "resident_bytes": model.map(|bytes| bytes.saturating_sub(stats.table_bytes)),
            "size_basis": "exact",
            "tensors": stats.view(),
        }))
    }

    /// Resolves each time a download stops running, finished or failed.
    pub(crate) async fn pull_finished(&self) {
        self.finished.notified().await;
    }

    pub(crate) fn hub(&self) -> &Hub {
        &self.hub
    }

    /// What the repository's model card suggests for llama.cpp, as display text. A hub that
    /// cannot be reached gives `status: "unavailable"` rather than an error, since the
    /// suggestions are optional.
    pub async fn card(&self, repo: &str) -> Result<Value, ApiError> {
        if !valid_repo(repo) {
            return Err(library_error(
                StatusCode::BAD_REQUEST,
                "invalid_repo",
                "repo must be a Hugging Face repository such as owner/name.",
            ));
        }
        Ok(match self.hub.card(repo).await {
            Ok(commands) => json!({
                "repo": repo,
                "status": if commands.is_empty() { "none" } else { "ok" },
                "commands": *commands,
            }),
            Err(error) => json!({
                "repo": repo,
                "status": "unavailable",
                "code": error.code(),
                "commands": [],
            }),
        })
    }

    /// Lets the artifact store send the hub token with file downloads from the hub, which
    /// gated repositories require.
    pub fn share_credential(&self, store: &ArtifactStore) {
        if let (Some(prefix), Some(token)) = (self.hub.base_prefix(), self.hub.token()) {
            store.set_origin_credential(prefix, token.to_owned());
        }
    }

    /// Whether the last explicit update check found newer upstream weights for this model;
    /// `None` until a check determined it.
    pub fn update_available(&self, model: &str) -> Option<bool> {
        self.updates
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .1
            .get(model)
            .copied()
    }

    /// Changes whenever a check changes any determination, for list validators.
    pub fn updates_generation(&self) -> u64 {
        self.updates
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .0
    }

    pub(crate) fn record_updates(&self, determined: BTreeMap<String, bool>) {
        let mut updates = self
            .updates
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut changed = false;
        for (model, available) in determined {
            changed |= updates.1.insert(model, available) != Some(available);
        }
        if changed {
            updates.0 += 1;
        }
    }

    fn cached_local(&self) -> Option<Arc<LocalInventory>> {
        self.local
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .map(|cached| cached.inventory.clone())
    }

    pub fn invalidate_local(&self) {
        *self.local.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }

    /// Returns the bounded on-disk inventory, rescanning (stat only) when `key` changed, the
    /// cached scan is older than the TTL, or `fresh` is set. Concurrent callers share one scan.
    pub async fn local_inventory(
        &self,
        key: u64,
        fresh: bool,
        inputs: impl FnOnce() -> ScanInputs + Send + 'static,
    ) -> Result<Arc<LocalInventory>, ApiError> {
        let current = |allow: bool| {
            self.local
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .as_ref()
                .filter(|cached| {
                    allow
                        && cached.key == key
                        && cached.tensors == local::tensor_generation()
                        && cached.at.elapsed() < LOCAL_TTL
                })
                .map(|cached| cached.inventory.clone())
        };
        if let Some(inventory) = current(!fresh) {
            return Ok(inventory);
        }
        let started = Instant::now();
        let _scan = self.local_scan.lock().await;
        if let Some(inventory) = self
            .local
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .filter(|cached| {
                cached.key == key
                    && cached.tensors == local::tensor_generation()
                    && cached.at >= started
            })
            .map(|cached| cached.inventory.clone())
        {
            return Ok(inventory);
        }
        if let Some(inventory) = current(!fresh) {
            return Ok(inventory);
        }
        let prefix = self.hub.base_prefix();
        let tensors = local::tensor_generation();
        let inventory = tokio::task::spawn_blocking(move || {
            let inputs = inputs();
            let parse = |url: &str| hub::parse_resolve(prefix.as_deref()?, url);
            local::scan(&inputs, &parse)
        })
        .await
        .map_err(|_| {
            library_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "local_inventory_interrupted",
                "Listing the files on this machine was interrupted. Retry.",
            )
        })?;
        let inventory = Arc::new(inventory);
        *self.local.lock().unwrap_or_else(|error| error.into_inner()) = Some(CachedLocal {
            key,
            tensors,
            at: Instant::now(),
            inventory: inventory.clone(),
        });
        if local::tensors_wanted()
            && !READING_TENSORS.swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            tokio::task::spawn_blocking(|| {
                local::read_wanted_tensors();
                READING_TENSORS.store(false, std::sync::atomic::Ordering::Release);
            });
        }
        Ok(inventory)
    }

    fn cache_presence(&self) -> Option<CachePresence> {
        let inventory = self.cached_local()?;
        let mut presence = CachePresence::default();
        for (repo, file) in inventory.cache_files() {
            let hit = (file.location.clone(), file.read_only);
            presence
                .paths
                .insert((repo.to_owned(), file.path.clone()), hit.clone());
            if let Some(digest) = &file.digest {
                presence.digests.insert(digest.clone(), hit);
            }
        }
        Some(presence)
    }

    fn cache_local_files(&self) -> Vec<LocalFile> {
        let Some(inventory) = self.cached_local() else {
            return Vec::new();
        };
        inventory
            .cache_files()
            .filter(|(_, file)| matches!(file.role, "model" | "shard"))
            .filter(|(_, file)| quant::is_listed_file(&file.path))
            .take(LOCAL_SOURCES)
            .map(|(repo, file)| LocalFile {
                repo: repo.to_owned(),
                revision: file.revision.clone().unwrap_or_default(),
                file: quant::FileMeta {
                    path: file.path.clone(),
                    bytes: Some(file.bytes),
                    sha256: file.digest.clone(),
                    blob: None,
                },
            })
            .collect()
    }

    /// Downloads in progress or failed. A finished one whose model exists is no longer
    /// listed; `pull_view` still answers for it until its slot is reused or a restart.
    pub fn pulls_view(&self) -> Value {
        let pulls = self.pulls.lock().unwrap_or_else(|error| error.into_inner());
        let data: Vec<Value> = pulls
            .iter()
            .rev()
            .filter_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                (!record.settled()).then(|| record.view())
            })
            .collect();
        json!({"schema_version": 1, "data": data})
    }

    /// Digests of the files listed downloads still own, which nothing else may register.
    pub(crate) fn claimed_artifacts(&self) -> BTreeSet<String> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .flat_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                if record.settled() {
                    return Vec::new();
                }
                record
                    .parts
                    .iter()
                    .map(|part| part.request.expected_sha256.clone())
                    .collect()
            })
            .collect()
    }

    /// Takes finished downloads that will never settle on their own off the list: a model
    /// made another way runs their files, or they asked for no model and `kept` does not name
    /// them. They stay readable by id for the client that started them.
    pub(crate) fn release_finished(
        &self,
        used: impl Fn(&str) -> bool,
        kept: impl Fn(&str) -> bool,
    ) {
        for record in self
            .pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
        {
            let mut record = record.lock().unwrap_or_else(|error| error.into_inner());
            if record.state().0 != "complete" || record.follow_up_pending() || record.settled() {
                continue;
            }
            let installed = record
                .parts
                .first()
                .is_some_and(|part| used(&part.request.expected_sha256));
            let idle = record.follow_up.is_none() && !kept(&record.id);
            if !installed && !idle {
                continue;
            }
            record.released = true;
            self.forget_saved(&record.id);
        }
    }

    /// Runs a finished download's failed follow-up again.
    pub fn retry_follow_up(&self, id: &str) -> Result<Value, ApiError> {
        self.with_pull(id, |record| {
            let failed = record
                .follow_up
                .as_ref()
                .is_some_and(|saved| saved.outcome.state == FollowUpState::Failed);
            if record.state().0 != "complete" || !failed {
                return Err(library_error(
                    StatusCode::CONFLICT,
                    "library_pull_not_failed",
                    "Only a finished download whose model wasn't created can be retried.",
                ));
            }
            if let Some(saved) = &mut record.follow_up {
                saved.outcome = FollowUpOutcome::default();
            }
            self.persist(record);
            Ok(record.view())
        })
        .unwrap_or_else(|| {
            Err(library_error(
                StatusCode::NOT_FOUND,
                "library_pull_not_found",
                "No library acquisition with this identifier is retained.",
            ))
        })
    }

    /// Removes a download that is not running: cancels its transfers, deletes their partial
    /// files and the finished files nothing else uses, and forgets it.
    pub async fn remove_pull(
        &self,
        store: Arc<ArtifactStore>,
        id: &str,
    ) -> Result<Value, ApiError> {
        let (digests, set) = self
            .with_pull(id, |record| {
                if record.follow_up_pending() && record.state().0 == "complete" {
                    return Err(library_error(
                        StatusCode::CONFLICT,
                        "library_pull_active",
                        "This download is finishing. Wait for it before removing it.",
                    ));
                }
                record.removed = true;
                Ok((
                    record
                        .parts
                        .iter()
                        .map(|part| part.request.expected_sha256.clone())
                        .collect::<BTreeSet<String>>(),
                    record.set.as_ref().map(|set| set.id.clone()),
                ))
            })
            .unwrap_or_else(|| {
                Err(library_error(
                    StatusCode::NOT_FOUND,
                    "library_pull_not_found",
                    "No library acquisition with this identifier is retained.",
                ))
            })?;
        let others = self.claimed_by_others(id);
        let poll = self.poll;
        let owned: BTreeSet<String> = digests.difference(&others).cloned().collect();
        let cancel = {
            let (store, digests) = (store.clone(), owned.clone());
            move || {
                let presence = store.presence(&digests).map_err(ApiError::from)?;
                let mut running = false;
                for job in presence.jobs.values().flatten() {
                    match job.state {
                        JobState::Complete => {}
                        JobState::Cancelled => {
                            let _ = store.forget_job(&job.id, job.revision);
                        }
                        JobState::Cancelling => running = true,
                        _ => {
                            running = true;
                            match store.cancel(&job.id, job.revision) {
                                Ok(_) | Err(ArtifactError::Conflict) => {}
                                Err(error) => return Err(ApiError::from(error)),
                            }
                        }
                    }
                }
                Ok::<_, ApiError>(running)
            }
        };
        let mut settled = false;
        for _ in 0..REMOVE_ATTEMPTS {
            let cancel = cancel.clone();
            let running = tokio::task::spawn_blocking(cancel)
                .await
                .map_err(|_| removal_interrupted())??;
            if !running {
                settled = true;
                break;
            }
            tokio::time::sleep(poll).await;
        }
        if !settled {
            return Err(library_error(
                StatusCode::CONFLICT,
                "library_pull_active",
                "The download is still stopping. Retry in a moment.",
            ));
        }
        let freed = tokio::task::spawn_blocking(move || {
            let mut freed = 0u64;
            if let Some(set) = &set {
                let _ = store.remove_set(set, store.generation());
            }
            for digest in &owned {
                let bytes = store
                    .stored_path(digest)
                    .and_then(|path| std::fs::metadata(path).ok())
                    .map_or(0, |metadata| metadata.len());
                if store.remove(digest, store.generation()).is_ok() {
                    freed = freed.saturating_add(bytes);
                }
            }
            freed
        })
        .await
        .map_err(|_| removal_interrupted())?;
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|record| record.lock().unwrap_or_else(|error| error.into_inner()).id != id);
        self.forget_saved(id);
        self.invalidate_local();
        Ok(json!({"pull": id, "removed": true, "freed_bytes": freed}))
    }

    /// The digests the downloads other than `id` still claim.
    fn claimed_by_others(&self, id: &str) -> BTreeSet<String> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .flat_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                // A finished download that is no longer listed claims nothing.
                if record.id == id || record.settled() {
                    return Vec::new();
                }
                record
                    .parts
                    .iter()
                    .map(|part| part.request.expected_sha256.clone())
                    .collect()
            })
            .collect()
    }

    /// Cancels the transfers a removed download's driver started after its removal and deletes
    /// what they wrote, unless another download claims the file.
    async fn discard_started(
        &self,
        store: &Arc<ArtifactStore>,
        id: &str,
        started: Vec<(String, String)>,
    ) {
        for (job, digest) in started {
            for _ in 0..REMOVE_ATTEMPTS {
                // A new download can claim the file between attempts.
                if self.claimed_by_others(id).contains(&digest) {
                    break;
                }
                let store = store.clone();
                let (job, digest) = (job.clone(), digest.clone());
                let settled = tokio::task::spawn_blocking(move || match store.job(&job) {
                    Ok(view) => match view.state {
                        JobState::Cancelled => {
                            let _ = store.forget_job(&job, view.revision);
                            true
                        }
                        JobState::Complete => {
                            let _ = store.forget_job(&job, view.revision);
                            let _ = store.remove(&digest, store.generation());
                            true
                        }
                        JobState::Cancelling => false,
                        _ => {
                            let _ = store.cancel(&job, view.revision);
                            false
                        }
                    },
                    Err(_) => true,
                })
                .await
                .unwrap_or(true);
                if settled {
                    break;
                }
                tokio::time::sleep(self.poll).await;
            }
        }
        self.invalidate_local();
    }

    pub fn dismiss_pull(&self, id: &str) -> Result<Value, ApiError> {
        let mut pulls = self.pulls.lock().unwrap_or_else(|error| error.into_inner());
        let index = pulls
            .iter()
            .position(|record| record.lock().unwrap_or_else(|error| error.into_inner()).id == id)
            .ok_or_else(|| {
                library_error(
                    StatusCode::NOT_FOUND,
                    "library_pull_not_found",
                    "No library acquisition with this identifier is retained.",
                )
            })?;
        let dismissible = {
            let record = pulls[index]
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            record.terminal() && !record.follow_up_pending()
        };
        if !dismissible {
            return Err(library_error(
                StatusCode::CONFLICT,
                "library_pull_active",
                "This download is still running. Cancel or wait for it before dismissing it.",
            ));
        }
        pulls.remove(index);
        drop(pulls);
        self.forget_saved(id);
        Ok(json!({"pull": id, "dismissed": true}))
    }

    /// Starts a failed pull's failed parts again. A part whose connection dropped continues
    /// from its bytes; the follow-up the download failed waits again.
    pub fn resume_pull(
        self: &Arc<Self>,
        store: Arc<ArtifactStore>,
        id: &str,
    ) -> Result<Value, ApiError> {
        let record = self
            .pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|record| record.lock().unwrap_or_else(|error| error.into_inner()).id == id)
            .cloned()
            .ok_or_else(|| {
                library_error(
                    StatusCode::NOT_FOUND,
                    "library_pull_not_found",
                    "No library acquisition with this identifier is retained.",
                )
            })?;
        let key = {
            let record = record.lock().unwrap_or_else(|error| error.into_inner());
            if record.state().0 != "failed" || record.follow_up_pending() {
                return Err(library_error(
                    StatusCode::CONFLICT,
                    "library_pull_not_failed",
                    "Only a failed download can be resumed.",
                ));
            }
            record.key.clone()
        };
        if self.find_pull(&key).is_some() {
            return Err(library_error(
                StatusCode::CONFLICT,
                "library_pull_active",
                "This model is already downloading again.",
            ));
        }
        let view = {
            let mut record = record.lock().unwrap_or_else(|error| error.into_inner());
            let digests: BTreeSet<String> = record
                .parts
                .iter()
                .map(|part| part.request.expected_sha256.clone())
                .collect();
            let presence = store.presence(&digests).map_err(ApiError::from)?;
            for part in &mut record.parts {
                if matches!(part.status, PartStatus::Failed(_)) {
                    part.status = existing_status(&presence, &part.request.expected_sha256);
                }
            }
            if let Some(saved) = &mut record.follow_up
                && saved.outcome.state == FollowUpState::Failed
            {
                saved.outcome = FollowUpOutcome::default();
            }
            self.persist(&record);
            record.view()
        };
        let library = self.clone();
        tokio::spawn(async move { library.drive(store, record).await });
        Ok(view)
    }

    /// EXL3 repositories that keep only a README on their default branch publish each bitrate
    /// on its own branch; each branch with a checkpoint becomes a variant.
    async fn branch_infos(
        &self,
        infos: &BTreeMap<String, Result<Arc<RepoInfo>, HubError>>,
    ) -> BTreeMap<String, Vec<(hub::Branch, Arc<RepoInfo>)>> {
        let deadline = tokio::time::Instant::now() + self.hub.limits.search_deadline;
        let mut found = BTreeMap::new();
        for (repo, info) in infos {
            let Ok(info) = info else {
                continue;
            };
            if !info.summary.formats.is_some_and(|formats| formats.exl3)
                || info.files.iter().any(|file| file.path == "config.json")
            {
                continue;
            }
            let work = async {
                let branches = self.hub.branches(repo).await.ok()?;
                let fetched = futures_util::future::join_all(
                    branches
                        .iter()
                        .filter(|branch| info.revision.as_ref() != Some(&branch.commit))
                        .take(BRANCH_VARIANTS)
                        .map(|branch| async move {
                            let (info, _) = self
                                .hub
                                .info(repo, Some(&branch.commit), false)
                                .await
                                .ok()?;
                            Some((branch.clone(), info))
                        }),
                )
                .await;
                Some(fetched.into_iter().flatten().collect::<Vec<_>>())
            };
            if let Ok(Some(branches)) = tokio::time::timeout_at(deadline, work).await {
                found.insert(repo.clone(), branches);
            }
        }
        found
    }

    /// The branches of each repository other than the one at its listed commit, at most
    /// [`BRANCH_VARIANTS`]; a repository whose branches couldn't be read is left out.
    async fn branch_names(
        &self,
        repos: &[(String, Option<String>)],
    ) -> BTreeMap<String, Vec<String>> {
        let deadline = tokio::time::Instant::now() + self.hub.limits.search_deadline;
        let mut reads = futures_util::stream::iter(repos.iter().cloned())
            .map(|(repo, revision)| async move {
                let branches = self.hub.branches(&repo).await.ok()?;
                let names = branches
                    .iter()
                    .filter(|branch| {
                        branch.name != "main" && revision.as_ref() != Some(&branch.commit)
                    })
                    .take(BRANCH_VARIANTS)
                    .map(|branch| branch.name.clone())
                    .collect::<Vec<_>>();
                Some((repo, names))
            })
            .buffer_unordered(self.hub.limits.concurrency.max(1));
        let mut found = BTreeMap::new();
        while let Ok(Some(read)) = tokio::time::timeout_at(deadline, reads.next()).await {
            if let Some((repo, names)) = read {
                found.insert(repo, names);
            }
        }
        found
    }

    async fn infos(&self, repos: Vec<String>) -> BTreeMap<String, Result<Arc<RepoInfo>, HubError>> {
        let deadline = tokio::time::Instant::now() + self.hub.limits.search_deadline;
        let mut fetches = futures_util::stream::iter(repos.clone())
            .map(|repo| async move {
                let result = self.hub.info(&repo, None, false).await;
                (repo, result.map(|(info, _)| info))
            })
            .buffer_unordered(self.hub.limits.concurrency.max(1));
        let mut infos = BTreeMap::new();
        while let Ok(Some((repo, result))) = tokio::time::timeout_at(deadline, fetches.next()).await
        {
            infos.insert(repo, result);
        }
        for repo in repos {
            infos.entry(repo).or_insert(Err(HubError::Timeout));
        }
        infos
    }

    fn local_files(&self, store: &ArtifactStore) -> Vec<LocalFile> {
        let Some(prefix) = self.hub.base_prefix() else {
            return Vec::new();
        };
        store
            .completed_sources(&format!("{prefix}/"), LOCAL_SOURCES)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|record| {
                let (repo, revision, path) = self.hub.parse_resolve_url(&record.source_url)?;
                quant::is_listed_file(&path).then_some(LocalFile {
                    repo,
                    revision,
                    file: quant::FileMeta {
                        path,
                        bytes: Some(record.bytes),
                        sha256: Some(record.sha256),
                        blob: None,
                    },
                })
            })
            .collect()
    }

    /// A listing row the search's filters keep, or `None`.
    fn admitted(
        &self,
        store: Option<&ArtifactStore>,
        repo: &RepoSummary,
        rows: &Rows,
    ) -> Option<Entry> {
        if rows.checkpoints
            && repo.formats.is_some_and(|formats| {
                formats.gguf || !(formats.safetensors || formats.onnx || formats.exl3)
            })
        {
            return None;
        }
        let mut entry = self.listed_entry(store, repo);
        if !rows.checkpoints
            && !rows.by_files
            && rows.task.is_some_and(|task| entry.task != Some(task))
        {
            return None;
        }
        if let Some(size) = rows.size
            && listing::outside_size(
                size,
                entry.parameters,
                &entry.repo,
                entry.variants.as_deref().unwrap_or_default(),
            )
        {
            return None;
        }
        // An adapter-only repository lists its adapters, which attach to an installed model.
        if entry.variants.as_ref().is_some_and(Vec::is_empty) && !entry.adapters.is_empty() {
            return (rows.task.is_none() && rows.fit_bytes.is_none() && rows.engine.is_none())
                .then_some(entry);
        }
        // Its branches are read once the page is collected.
        if rows.checkpoints
            && rows
                .wanted_kind
                .is_none_or(|kind| kind == checkpoint::Kind::Exl3)
            && branch_published(&entry)
        {
            entry.variants = Some(Vec::new());
            return Some(entry);
        }
        if let Some(variants) = &mut entry.variants {
            variants.retain(|variant| {
                let kind = variant.checkpoint;
                (!rows.checkpoints || kind.is_some() && variant.unsupported.is_none())
                    && rows.wanted_kind.is_none_or(|wanted| kind == Some(wanted))
                    && kind.is_none_or(|kind| {
                        rows.task
                            .is_none_or(|task| kind_task(kind, &variant.primary) == task)
                    })
            });
            if variants.is_empty() {
                return None;
            }
        } else if rows.checkpoints {
            return None;
        }
        entry.estimate = listing::estimate(
            &entry.repo,
            entry.parameters,
            entry.variants.as_deref().unwrap_or_default(),
        );
        if let Some(budget) = rows.fit_bytes
            && entry.estimate.as_ref().is_none_or(|estimate| {
                estimate.bytes.saturating_add(estimate.bytes * 3 / 20) > budget
            })
        {
            return None;
        }
        if rows
            .engine
            .is_some_and(|engine| !runs_with(&mut entry, engine))
        {
            return None;
        }
        if let Some(variants) = &mut entry.variants {
            mark_engineless(&entry.repo, entry.task, entry.summary.as_ref(), variants);
            if rows.runnable_only && variants.iter().all(|variant| variant.unsupported.is_some()) {
                return None;
            }
        }
        if rows.by_files {
            let served = rows.engine.and_then(Task::of_engine);
            // An engine with several tasks runs a row for the one its pipeline tag names.
            if served.is_none()
                && let Some(task) = rows.task
                && entry
                    .summary
                    .as_ref()
                    .and_then(|summary| summary.pipeline_tag.as_deref())
                    .and_then(Task::from_pipeline)
                    .is_some_and(|own| own != task)
            {
                return None;
            }
            let checkpoint = entry.variants.iter().flatten().find_map(|variant| {
                variant
                    .checkpoint
                    .map(|kind| kind_task(kind, &variant.primary))
            });
            entry.task = served.or(rows.task).or(entry.task).or(checkpoint);
        }
        Some(entry)
    }

    /// A listing row: exact files when the repository's details are cached, otherwise the file
    /// names the listing reported. A listing reads no headers.
    fn listed_entry(&self, store: Option<&ArtifactStore>, repo: &RepoSummary) -> Entry {
        let task = listing::classify(repo);
        let mut entry = Entry {
            id: repo.id.clone(),
            repo: repo.id.clone(),
            name: repo
                .id
                .split_once('/')
                .map_or(repo.id.as_str(), |(_, name)| name)
                .to_owned(),
            task,
            source: "huggingface",
            summary: Some(repo.clone()),
            revision: repo.revision.clone(),
            metadata: "unavailable",
            metadata_error: None,
            metadata_note: None,
            retry_after: None,
            files_truncated: None,
            variants: None,
            parameters: repo.parameters,
            estimate: None,
            listed: None,
            branches: None,
            adapters: Vec::new(),
        };
        if let Some(info) = self.hub.cached_info(&repo.id) {
            let headers = self.cached_headers(store, &info.files);
            apply_info(&mut entry, Some(&Ok(info)), &headers, false, None);
        } else if let Some(names) = &repo.siblings {
            let files: Vec<quant::FileMeta> = names
                .iter()
                .map(|path| quant::FileMeta {
                    path: path.clone(),
                    bytes: None,
                    sha256: None,
                    blob: None,
                })
                .collect();
            entry.metadata = "listing";
            entry.files_truncated = Some(names.len() >= self.hub.limits.maximum_files);
            let (variants, adapters) = listing::listed_adapters(
                repo,
                grouped(
                    &repo.id,
                    &files,
                    Some(repo),
                    &resolve::Headers::new(),
                    false,
                ),
            );
            if variants.is_empty() && !adapters.is_empty() {
                entry.task = None;
            }
            entry.variants = Some(variants);
            entry.adapters = adapters;
        }
        entry
    }

    pub async fn search(
        &self,
        store: Option<Arc<ArtifactStore>>,
        query: SearchQuery,
    ) -> Result<Value, ApiError> {
        let invalid = |message: &str| {
            library_error(StatusCode::BAD_REQUEST, "invalid_library_query", message)
        };
        let text = query.q.as_deref().unwrap_or("").trim().to_owned();
        if text.len() > QUERY_BYTES || text.chars().any(char::is_control) {
            return Err(invalid("Use a search text of at most 128 bytes."));
        }
        let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=self.hub.limits.maximum_repos).contains(&limit) {
            return Err(invalid(&format!(
                "Request between 1 and {} repositories.",
                self.hub.limits.maximum_repos
            )));
        }
        if query.fit_bytes == Some(0) {
            return Err(invalid("Use a fit_bytes budget above zero."));
        }
        let engine = match query.engine.as_deref() {
            None => None,
            Some(name) => Some(Engine::parse(name).ok_or_else(|| {
                invalid("Use an engine name such as llama.cpp, vllm, onnxruntime or thenoise.")
            })?),
        };
        let exact = match query.repo.as_deref() {
            None => None,
            Some(repo) if repo.len() > QUERY_BYTES || !valid_repo(repo) => {
                return Err(invalid("Use a repository id such as owner/name."));
            }
            Some(_) if !text.is_empty() || query.cursor.is_some() => {
                return Err(invalid("Search by text or by repository, not both."));
            }
            Some(repo) => Some(repo.to_owned()),
        };
        let sort = match query.sort {
            Some(listing::Sort::Match) | None if !text.is_empty() => listing::Sort::Match,
            Some(listing::Sort::Match) | None => listing::Sort::Trending,
            Some(sort) => sort,
        };
        let wanted_kind = engine.and_then(checkpoint::Kind::for_engine);
        let task = query.task.or(engine.and_then(Task::of_engine));
        let first_page = query.cursor.is_none();
        let terms: Vec<String> = text
            .split_whitespace()
            .take(QUERY_TERMS)
            .map(str::to_ascii_lowercase)
            .collect();
        let plan = engine.and_then(engine_listing);
        let stream = match (wanted_kind, task) {
            // A tag leaves out repositories published without it, which a name search finds.
            _ if let Some(plan) = &plan => match plan.stream {
                hub::Stream::Tag(_) if !text.is_empty() => hub::Stream::Any,
                stream => stream,
            },
            (Some(kind), _) => hub::Stream::Checkpoint(kind.hub_filter()),
            (None, Some(Task::Transcription | Task::Tts)) => hub::Stream::Any,
            (None, Some(Task::Classify)) => hub::Stream::Checkpoint("onnx"),
            (None, _) => hub::Stream::Gguf,
        };
        // Embedding and image GGUF repositories are a few percent of the GGUF listing, so a
        // browse asks for their pipeline tags; a text search keeps the whole stream so the
        // name still finds a repository published without the tag.
        let streams: Vec<hub::Stream> = match (stream, task) {
            (hub::Stream::Gguf, Some(Task::Embeddings)) if text.is_empty() => vec![
                hub::Stream::GgufPipeline("feature-extraction"),
                hub::Stream::GgufPipeline("sentence-similarity"),
            ],
            (hub::Stream::Gguf, Some(Task::Rerank)) if text.is_empty() => vec![
                hub::Stream::GgufPipeline("text-ranking"),
                hub::Stream::GgufPipeline("text-classification"),
            ],
            (hub::Stream::Gguf, Some(Task::Image)) if text.is_empty() => {
                vec![hub::Stream::GgufPipeline("text-to-image")]
            }
            (hub::Stream::Gguf, Some(Task::Video)) if text.is_empty() => vec![
                hub::Stream::GgufPipeline("text-to-video"),
                hub::Stream::GgufPipeline("image-to-video"),
            ],
            (hub::Stream::Gguf, None)
                if text.is_empty() && engine == Some(Engine::StableDiffusionCpp) =>
            {
                vec![
                    hub::Stream::GgufPipeline("text-to-image"),
                    hub::Stream::GgufPipeline("text-to-video"),
                    hub::Stream::GgufPipeline("image-to-video"),
                ]
            }
            (stream, _) => vec![stream],
        };
        // Hugging Face can't filter a task by the files its task-only engines load, so a
        // browse also reads each such engine's own listing.
        let task_engines: Vec<(Engine, EngineListing)> = match task {
            Some(task) if engine.is_none() && text.is_empty() && exact.is_none() => Engine::all()
                // TheNoise runs on few GPUs, so its checkpoints show only when asked for.
                .filter(|engine| task.served_by(*engine) && *engine != Engine::TheNoise)
                .filter_map(|engine| Some((engine, engine_listing(engine)?)))
                .collect(),
            _ => Vec::new(),
        };
        let lane_count = streams.len() + task_engines.len();
        let start = match query.cursor.as_deref() {
            None => Position::start(lane_count),
            Some(cursor) => Position::parse(cursor, lane_count)
                .ok_or_else(|| invalid("Use the next_cursor value from a previous page."))?,
        };
        let rows = Rows {
            checkpoints: matches!(stream, hub::Stream::Checkpoint(_)),
            task,
            wanted_kind,
            fit_bytes: query.fit_bytes,
            size: query.size,
            engine,
            by_files: plan.is_some(),
            runnable_only: text.is_empty(),
        };
        let engine_rows: Vec<Rows> = task_engines
            .iter()
            .map(|(engine, _)| Rows {
                checkpoints: false,
                task,
                wanted_kind: checkpoint::Kind::for_engine(*engine),
                fit_bytes: query.fit_bytes,
                size: query.size,
                engine: Some(*engine),
                by_files: true,
                runnable_only: true,
            })
            .collect();
        let task_note = task.filter(|_| !task_engines.is_empty()).map(|task| {
            let names: Vec<&str> = task_engines
                .iter()
                .map(|(engine, _)| engine.info().display)
                .collect();
            let tagged = task.pipeline_filter().unwrap_or_default();
            let plain = match stream {
                hub::Stream::Any => format!("repositories tagged {tagged}"),
                _ => format!("GGUF repositories tagged {tagged}"),
            };
            let engines = match names.split_last() {
                Some((last, [])) => (*last).to_owned(),
                Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
                None => String::new(),
            };
            format!(
                "Hugging Face can't filter by the files Juiced's engines for this task load, so the list merges {plain} with Juiced's searches for {engines}, keeping the repositories an engine runs."
            )
        });
        let listed_text = match &plan {
            Some(EngineListing {
                text: Some(stand_in),
                ..
            }) if text.is_empty() => *stand_in,
            _ => text.as_str(),
        };
        // A filtered page reads whole upstream pages of the hub's largest size, so a few
        // reads find more matches.
        let page_size = if fills_query(&rows, query.fit_bytes) {
            self.hub.limits.maximum_repos
        } else {
            limit
        };
        // A text search's first page also lists what runs in other formats, and the repository
        // the text names exactly.
        let wide = first_page && !text.is_empty() && exact.is_none() && wanted_kind.is_none();
        let blocked = self.hub.blocked();
        let skip_hub = query.hub == Some(false);
        let mut hub_error = blocked;
        let mut cached = None;
        let mut skipped = None;
        let mut pages_read = 0;
        let mut next_cursor = None;
        // The rows of the task's stream read before a browse ended for want of matches.
        let mut ended: Option<usize> = None;
        let mut found: Vec<Entry> = Vec::new();
        let mut others: Vec<Entry> = Vec::new();
        if exact.is_none() && blocked.is_none() {
            let deadline = tokio::time::Instant::now() + self.hub.limits.search_deadline;
            // An engine's own listing comes first: it reaches the rows it shares with the
            // task's stream sooner, so those are listed from it.
            let mut lanes: Vec<Lane> = task_engines
                .iter()
                .zip(&engine_rows)
                .map(|((_, plan), rows)| (plan.stream, plan.text.unwrap_or(""), rows))
                .chain(streams.iter().map(|stream| (*stream, listed_text, &rows)))
                .zip(&start.0)
                .map(|((stream, query, rows), resume)| Lane {
                    stream,
                    query,
                    rows,
                    resume: resume.clone(),
                    page: None,
                    reads: 0,
                    passed: 0,
                })
                .collect();
            // Rows the hub lists but no filter keeps (a repository without a model file, a
            // build no engine runs) would leave a page short, so reading goes on to fill it.
            // Each stream stops at its own cap, so a stream of rows Juiced can't run doesn't
            // starve the others; it resumes on the next page.
            'rows: loop {
                for (index, lane) in lanes.iter_mut().enumerate() {
                    let cap = if index < task_engines.len() && found.is_empty() {
                        EMPTY_PAGE_ENGINE_PAGES
                    } else {
                        FILL_PAGES
                    };
                    while let Some(resume) = &lane.resume {
                        if let Some(page) = &lane.page {
                            if resume.skip < page.repos.len() {
                                break;
                            }
                            lane.resume = page.next_cursor.clone().map(|next| Resume {
                                upstream: Some(next),
                                skip: 0,
                            });
                            lane.page = None;
                            continue;
                        }
                        if lane.reads >= cap {
                            break;
                        }
                        let listing = hub::Listing {
                            query: lane.query,
                            task,
                            sort,
                            size: query.size,
                            limit: page_size,
                            cursor: resume.upstream.as_deref(),
                            stream: lane.stream,
                        };
                        let page = if skip_hub {
                            match self.hub.cached_search(&listing) {
                                Some(page) => page,
                                None => break 'rows,
                            }
                        } else {
                            match tokio::time::timeout_at(deadline, self.hub.search(&listing)).await
                            {
                                Ok(Ok((page, hit))) => {
                                    cached = Some(cached.unwrap_or(true) && hit);
                                    page
                                }
                                Ok(Err(error)) => {
                                    hub_error = (pages_read == 0).then_some(error);
                                    break 'rows;
                                }
                                Err(_) => {
                                    hub_error = (pages_read == 0).then_some(HubError::Timeout);
                                    break 'rows;
                                }
                            }
                        };
                        pages_read += 1;
                        lane.reads += 1;
                        *skipped.get_or_insert(0) += page.skipped;
                        lane.page = Some(page);
                    }
                }
                // A stream stopped at its read cap sits out the rest of this request, so a
                // dense stream of rows Juiced can't run doesn't hold back the others' rows; the
                // merged order then depends on where pages end.
                let mut next: Option<usize> = None;
                for (index, lane) in lanes.iter().enumerate() {
                    let Some(head) = lane.head() else {
                        continue;
                    };
                    if next
                        .and_then(|best| lanes[best].head())
                        .is_none_or(|best| listing::listed_before(sort, head, best))
                    {
                        next = Some(index);
                    }
                }
                let Some(index) = next else {
                    break;
                };
                let repo = lanes[index].head().cloned();
                lanes[index].advance();
                let Some(repo) = repo else {
                    continue;
                };
                if found.iter().any(|known| known.repo == repo.id) {
                    continue;
                }
                // The first page led with the repository the text names.
                if !first_page
                    && repo.id.eq_ignore_ascii_case(&text)
                    && self.hub.cached_info(&text).is_some()
                {
                    continue;
                }
                // A row an earlier stream also lists and keeps is listed there, so a later
                // page never repeats it.
                if lanes[..index].iter().any(|earlier| {
                    earlier.stream.lists(task, earlier.query, &repo)
                        && self
                            .admitted(store.as_deref(), &repo, earlier.rows)
                            .is_some()
                }) {
                    continue;
                }
                if let Some(mut entry) = self.admitted(store.as_deref(), &repo, lanes[index].rows) {
                    entry.listed = Some(Listed {
                        ordinal: found.len(),
                        after: Position(lanes.iter().map(|lane| lane.resume.clone()).collect()),
                    });
                    found.push(entry);
                    if found.len() == limit {
                        break;
                    }
                }
            }
            next_cursor = (pages_read > 0)
                .then(|| Position(lanes.iter().map(|lane| lane.resume.clone()).collect()));
            // Once the engines' own listings have run out, the task's stream is a long list of
            // repositories Juiced mostly can't run; a request that reads its whole budget of it
            // without filling the page ends the list instead of inviting endless Show more, as
            // does one that runs the engines' listings out and finds nothing at all.
            let (engine_lanes, task_lanes) = lanes.split_at(task_engines.len());
            let exhausted = if found.is_empty() {
                engine_lanes.iter().all(|lane| lane.resume.is_none())
            } else {
                start.0[..engine_lanes.len()].iter().all(Option::is_none)
            };
            if !engine_lanes.is_empty()
                && exhausted
                && task_lanes.iter().any(Lane::capped)
                && found.len() < limit
            {
                next_cursor = None;
                ended = Some(task_lanes.iter().map(|lane| lane.passed).sum::<usize>());
            }
            if pages_read > 0 && !skip_hub {
                hub_error = None;
            }
            if wide && stream == hub::Stream::Gguf {
                let listing = hub::Listing {
                    query: &text,
                    task,
                    sort,
                    size: query.size,
                    limit,
                    cursor: None,
                    stream: hub::Stream::Any,
                };
                let page = if skip_hub {
                    self.hub.cached_search(&listing)
                } else {
                    let deadline = tokio::time::Instant::now() + self.hub.limits.request_timeout;
                    match tokio::time::timeout_at(deadline, self.hub.search(&listing)).await {
                        Ok(Ok((page, hit))) => {
                            cached = Some(cached.unwrap_or(true) && hit);
                            Some(page)
                        }
                        _ => None,
                    }
                };
                for repo in page.iter().flat_map(|page| &page.repos) {
                    if found
                        .iter()
                        .chain(&others)
                        .any(|known| known.repo == repo.id)
                    {
                        continue;
                    }
                    if others.len() >= WIDE_ROWS {
                        break;
                    }
                    if let Some(entry) = self.admitted(store.as_deref(), repo, &rows)
                        && entry.variants.as_ref().is_some_and(|variants| {
                            variants.iter().any(|variant| variant.unsupported.is_none())
                        })
                        && (entry.task.is_some() || layouts::known().repo(&entry.repo).is_some())
                    {
                        others.push(entry);
                    }
                }
            }
        }
        if sort == listing::Sort::Match {
            found.sort_by_key(|entry| listing::name_rank(&entry.repo, &text));
            others.sort_by_key(|entry| listing::name_rank(&entry.repo, &text));
        }
        // Known layouts the words name come first among the rows beyond `limit`.
        let mut named: Vec<String> = if wide && blocked.is_none() {
            layouts::known()
                .named(&terms)
                .into_iter()
                .filter(|repo| {
                    !found
                        .iter()
                        .chain(&others)
                        .any(|known| known.repo.eq_ignore_ascii_case(repo))
                })
                .map(str::to_owned)
                .collect()
        } else {
            Vec::new()
        };
        named.truncate(KNOWN_LOOKUPS.min(WIDE_ROWS));
        let mut layout_rows: Vec<Entry> = Vec::new();
        if wide && blocked.is_none() {
            let typed = valid_repo(&text).then(|| text.clone());
            let wanted: Vec<String> = typed
                .iter()
                .cloned()
                .chain(
                    named
                        .into_iter()
                        .filter(|repo| typed.as_ref() != Some(repo)),
                )
                .collect();
            let infos = if skip_hub {
                wanted
                    .iter()
                    .filter_map(|repo| Some((repo.clone(), Ok(self.hub.cached_info(repo)?))))
                    .collect()
            } else if wanted.is_empty() {
                BTreeMap::new()
            } else {
                self.infos(wanted.clone()).await
            };
            for repo in &wanted {
                let Some(Ok(info)) = infos.get(repo) else {
                    continue;
                };
                let mut entry = repo_entry(&info.id, info);
                let headers = self.cached_headers(store.as_deref(), &info.files);
                apply_info(&mut entry, infos.get(repo), &headers, false, None);
                entry.estimate = listing::estimate(
                    &entry.repo,
                    entry.parameters,
                    entry.variants.as_deref().unwrap_or_default(),
                );
                if typed.as_ref() == Some(repo) {
                    found.retain(|known| !known.repo.eq_ignore_ascii_case(&entry.repo));
                    others.retain(|known| !known.repo.eq_ignore_ascii_case(&entry.repo));
                    found.insert(0, entry);
                } else if task.is_none_or(|task| entry.task.is_none_or(|own| own == task)) {
                    layout_rows.push(entry);
                }
            }
        }
        others.truncate(WIDE_ROWS - layout_rows.len());
        found.append(&mut others);
        found.append(&mut layout_rows);
        if let Some(repo) = exact.as_deref() {
            let infos = if skip_hub {
                self.hub
                    .cached_info(repo)
                    .map(|info| BTreeMap::from([(repo.to_owned(), Ok(info))]))
                    .unwrap_or_default()
            } else if blocked.is_none() {
                self.infos(vec![repo.to_owned()]).await
            } else {
                BTreeMap::new()
            };
            match infos.get(repo) {
                Some(Ok(info)) => {
                    let mut entry = repo_entry(repo, info);
                    if skip_hub {
                        let headers = self.cached_headers(store.as_deref(), &info.files);
                        apply_info(&mut entry, infos.get(repo), &headers, false, None);
                    } else {
                        let pass = self.opened_headers(store.as_ref(), info).await;
                        let branches = self.branch_infos(&infos).await;
                        apply_info(
                            &mut entry,
                            infos.get(repo),
                            &pass.headers,
                            true,
                            branches.get(repo).map(Vec::as_slice),
                        );
                        entry.metadata_note = pass.note();
                        entry.retry_after = pass.rate_limited;
                    }
                    entry.estimate = listing::estimate(
                        &entry.repo,
                        entry.parameters,
                        entry.variants.as_deref().unwrap_or_default(),
                    );
                    found.push(entry);
                }
                // A repository that doesn't exist is an answer, not a hub failure.
                Some(Err(error)) if !skip_hub && *error != HubError::NotFound => {
                    hub_error = hub_error.or(Some(*error));
                }
                _ => {}
            }
        }
        let mut entries = found;
        // A listing reads only the branch names of a repository that publishes its bitrates
        // on branches; the checkpoints on them are read when the repository is opened.
        let branched: Vec<(String, Option<String>)> = entries
            .iter()
            .filter(|entry| exact.is_none() && branch_published(entry))
            .map(|entry| (entry.repo.clone(), entry.revision.clone()))
            .collect();
        if !branched.is_empty() && !skip_hub && blocked.is_none() {
            let names = self.branch_names(&branched).await;
            for entry in &mut entries {
                if let Some(found) = names.get(&entry.repo) {
                    entry.branches = Some(found.clone());
                }
            }
        }
        // One without another branch, or whose branches couldn't be read, isn't listed.
        entries.retain(|entry| {
            !branched.iter().any(|(repo, _)| *repo == entry.repo)
                || entry
                    .branches
                    .as_ref()
                    .is_some_and(|names| !names.is_empty())
        });
        for entry in &mut entries {
            if let Some(variants) = &mut entry.variants {
                mark_engineless(&entry.repo, entry.task, entry.summary.as_ref(), variants);
            }
        }
        let learned = store
            .as_ref()
            .map(|store| self.learned_digests(store))
            .unwrap_or_default();
        for entry in &mut entries {
            let (repo, default) = (entry.repo.clone(), entry.revision.clone());
            for variant in entry.variants.iter_mut().flatten() {
                let revision = variant.revision.clone().or(default.clone());
                for file in &mut variant.files {
                    if file.sha256.is_none()
                        && let Some(revision) = &revision
                    {
                        file.sha256 = learned
                            .get(&(repo.clone(), revision.clone(), file.path.clone()))
                            .cloned();
                    }
                }
            }
        }
        if first_page && wanted_kind.is_none() {
            let mut local = store
                .as_ref()
                .map(|store| self.local_files(store))
                .unwrap_or_default();
            local.extend(self.cache_local_files());
            if let Some(repo) = &exact {
                local.retain(|file| file.repo.eq_ignore_ascii_case(repo));
            }
            // Without text the listing is the catalog's front page, not the files on disk.
            let leftovers = if text.is_empty() && hub_error.is_none() {
                0
            } else {
                limit
            };
            attach_local(&mut entries, local, &terms, task, leftovers);
        }
        if let Some(engine) = engine {
            entries.retain_mut(|entry| runs_with(entry, engine));
        }
        // Other rows come first; listed rows fill what is left of `limit`, in listing order,
        // and the cursor resumes after the last one kept.
        let mut extras = 0;
        entries.retain(|entry| {
            entry.listed.is_some() || {
                extras += 1;
                extras <= limit
            }
        });
        let room = limit - extras.min(limit);
        let mut ordinals: Vec<usize> = entries
            .iter()
            .filter_map(|entry| entry.listed.as_ref().map(|listed| listed.ordinal))
            .collect();
        if ordinals.len() > room {
            ordinals.sort_unstable();
            let first_left = ordinals[room];
            next_cursor = match room.checked_sub(1).map(|last| ordinals[last]) {
                Some(last) => entries
                    .iter()
                    .filter_map(|entry| entry.listed.as_ref())
                    .find(|listed| listed.ordinal == last)
                    .map(|listed| listed.after.clone()),
                None => Some(start.clone()),
            };
            entries.retain(|entry| {
                entry
                    .listed
                    .as_ref()
                    .is_none_or(|listed| listed.ordinal < first_left)
            });
        }
        let cache = self.cache_presence();
        let digests: BTreeSet<String> = entries
            .iter()
            .flat_map(|entry| entry.variants.iter().flatten())
            .flat_map(|variant| &variant.files)
            .filter_map(|file| file.sha256.clone())
            .collect();
        let presence = store
            .as_ref()
            .and_then(|store| store.presence(&digests).ok());
        let pullable = store.is_some() && blocked.is_none();
        let host = self.known_host();
        let data: Vec<Value> = entries
            .iter()
            .map(|entry| {
                entry_json(
                    entry,
                    presence.as_ref(),
                    cache.as_ref(),
                    pullable,
                    store.as_deref(),
                    host,
                )
            })
            .collect();
        let hub_status = match hub_error {
            None if skip_hub => "skipped",
            None => "ok",
            Some(HubError::Offline) => "offline",
            Some(HubError::SourcePolicy | HubError::Unconfigured) => "blocked",
            Some(_) => "unavailable",
        };
        let next_cursor = next_cursor.as_ref().and_then(Position::encode);
        let partial = entries.len() < limit && next_cursor.is_some();
        Ok(json!({
            "schema_version": 1,
            "query": text,
            "task": task,
            "engine": engine.map(Engine::name),
            "sort": sort,
            "size": query.size,
            "fit_bytes": query.fit_bytes,
            "offline": self.policy == SourcePolicy::Offline,
            "source_policy": self.policy,
            "artifact_generation": store.as_ref().map(|store| store.generation()),
            "sources": {
                "huggingface": {
                    "status": hub_status, "error": hub_error.map(HubError::code),
                    "cached": cached,
                    "skipped": skipped,
                    "authenticated": self.hub.token().is_some(),
                },
                "local": {"status": if store.is_some() { "ok" } else { "unavailable" }},
            },
            "data": data,
            "engine_note": plan.as_ref().map(|plan| plan.note.to_owned()).or(task_note.map(|note| match ended {
                Some(read) => format!(
                    "{note} The engines' own listings are exhausted, and the next {read} repositories tagged {} held fewer than a page of models Juiced runs, so the list ends here. Search by name to find others.",
                    task.and_then(Task::pipeline_filter).unwrap_or_default()
                ),
                None => note,
            })),
            "page": {
                "limit": limit,
                "next_cursor": next_cursor,
                "pages_read": pages_read,
                "partial": partial,
            },
            "contains_credentials": false,
        }))
    }

    fn find_pull(&self, key: &str) -> Option<Arc<Mutex<PullRecord>>> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                record.key == key && !record.terminal()
            })
            .cloned()
    }

    fn reserve_pull_slot(&self) -> Result<(), ApiError> {
        let mut pulls = self.pulls.lock().unwrap_or_else(|error| error.into_inner());
        if pulls.len() < MAXIMUM_PULLS {
            return Ok(());
        }
        if let Some(index) = pulls.iter().position(|record| {
            let record = record.lock().unwrap_or_else(|error| error.into_inner());
            record.terminal() && !record.follow_up_pending()
        }) {
            let removed = pulls.remove(index);
            drop(pulls);
            let id = removed
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .id
                .clone();
            self.forget_saved(&id);
            return Ok(());
        }
        Err(library_error(
            StatusCode::TOO_MANY_REQUESTS,
            "library_pull_limit",
            "Too many library acquisitions are in progress. Retry after one finishes.",
        ))
    }

    pub fn pull_view(&self, id: &str) -> Result<Value, ApiError> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                (record.id == id).then(|| record.view())
            })
            .ok_or_else(|| {
                library_error(
                    StatusCode::NOT_FOUND,
                    "library_pull_not_found",
                    "No library acquisition with this identifier is retained.",
                )
            })
    }

    pub async fn pull(
        self: &Arc<Self>,
        store: Arc<ArtifactStore>,
        mut request: PullRequest,
    ) -> Result<Value, ApiError> {
        let then = request.then.take().map(FollowUp::from);
        self.pull_with(store, request, then).await
    }

    /// The repository at `revision` (the current commit when `None`) and its variants, as a
    /// pull resolves them. The headers of the `chosen` files are read too, so the files about
    /// to download are judged by their own evidence.
    async fn revision_variants(
        self: &Arc<Self>,
        store: &Arc<ArtifactStore>,
        repo: &str,
        revision: Option<&str>,
        chosen: &[String],
    ) -> Result<(Arc<RepoInfo>, String, resolve::Headers, Vec<quant::Variant>), ApiError> {
        if let Some(error) = self.hub.blocked() {
            return Err(hub_api_error(error));
        }
        let (info, _) = self
            .hub
            .info(repo, revision, revision.is_none())
            .await
            .map_err(hub_api_error)?;
        let commit = info.revision.clone().ok_or_else(|| {
            library_error(
                StatusCode::BAD_GATEWAY,
                "library_revision_unknown",
                "The hub did not report the commit for this repository.",
            )
        })?;
        let mut pass = self.opened_headers(Some(store), &info).await;
        if let Some(wait) = pass.rate_limited {
            return Err(rate_limited(wait));
        }
        let unread: Vec<(quant::FileMeta, bool)> = info
            .files
            .iter()
            .filter(|file| {
                chosen.contains(&file.path)
                    && !pass.headers.contains_key(&file.path)
                    && quant::basename(&file.path)
                        .to_ascii_lowercase()
                        .ends_with(".gguf")
            })
            .map(|file| (file.clone(), false))
            .collect();
        if !unread.is_empty() {
            let read = self
                .read_headers(Some(store), &info.id, &commit, unread)
                .await;
            pass.headers.extend(read.headers);
        }
        let mut variants = resolve::variants(&info.files, &pass.headers, true);
        let bundles = layouts::known().bundles(repo, &info.files);
        let covered = covered_files(&bundles);
        variants.retain(|variant| !covered.contains(&variant.primary));
        variants.splice(0..0, bundles);
        variants.extend(checkpoint::variants(&info.files, &info.summary));
        mark_engineless(
            repo,
            listing::classify_files(
                &info.summary,
                info.files.iter().map(|file| file.path.as_str()),
            ),
            Some(&info.summary),
            &mut variants,
        );
        Ok((info, commit, pass.headers, variants))
    }

    /// The files an update of a stored model downloads from the current revision: its main
    /// file with the companions it has, each the same file while the revision still publishes
    /// it, else the one a new download would take. Refuses when the update would lose
    /// something the model's launch binds.
    pub(crate) async fn update_files(
        self: &Arc<Self>,
        store: &Arc<ArtifactStore>,
        repo: &str,
        main: &str,
        kept: &KeptCompanions,
    ) -> Result<UpdateFiles, ApiError> {
        let gone = |code: &'static str, message: String| {
            library_error(StatusCode::CONFLICT, code, &message)
        };
        let (_, _, _, variants) = self
            .revision_variants(store, repo, None, &[main.to_owned()])
            .await?;
        let variant = variants
            .iter()
            .find(|variant| variant.primary == main)
            .or_else(|| {
                variants.iter().find(|variant| {
                    let table = variant.table_file().map(|file| file.path.as_str());
                    variant
                        .files
                        .iter()
                        .any(|file| file.path == main && Some(file.path.as_str()) != table)
                })
            })
            .ok_or_else(|| {
                gone(
                    "update_file_gone",
                    format!(
                        "{} is no longer in {repo}. Download a current file from Discover.",
                        quant::basename(main)
                    ),
                )
            })?;
        let mut update = UpdateFiles {
            files: vec![main.to_owned()],
            skip_projector: kept.projector.is_none(),
            notes: Vec::new(),
        };
        if let Some(slot) = &variant.table {
            match kept
                .parts
                .iter()
                .find(|part| slot.candidates.iter().any(|known| &known.path == *part))
            {
                Some(part) => update.files.push(part.clone()),
                None if !kept.parts.is_empty() => update.notes.push(
                    "The per-layer table the model used is no longer published, so the update takes the one a new download would."
                        .to_owned(),
                ),
                None => {}
            }
        }
        if let Some(projector) = &kept.projector {
            if variant
                .projectors
                .iter()
                .any(|file| &file.path == projector)
            {
                update.files.push(projector.clone());
            } else if let Some(other) = variant.projectors.first() {
                update.files.push(other.path.clone());
                update.notes.push(format!(
                    "Projector {} is no longer published, so the update uses {}.",
                    quant::basename(projector),
                    quant::basename(&other.path)
                ));
            } else {
                return Err(gone(
                    "update_projector_gone",
                    format!(
                        "{repo} no longer publishes a projector for this model, so updating would turn off image input. Download the new files from Discover as a new model."
                    ),
                ));
            }
        }
        if let Some(drafter) = &kept.drafter {
            if variant
                .drafters
                .iter()
                .any(|known| &known.file.path == drafter)
            {
                update.files.push(drafter.clone());
            } else if let Some(other) = variant
                .default_drafter
                .and_then(|index| variant.drafters.get(index))
            {
                update.files.push(other.file.path.clone());
                update.notes.push(format!(
                    "Drafter {} is no longer published, so the update uses {}.",
                    quant::basename(drafter),
                    quant::basename(&other.file.path)
                ));
            } else {
                update.notes.push(format!(
                    "Drafter {} is no longer published, so the model updates without a drafter.",
                    quant::basename(drafter)
                ));
            }
        }
        Ok(update)
    }

    /// Starts or joins a pull; a follow-up attaches to a joined pull that has none yet.
    pub(crate) async fn pull_with(
        self: &Arc<Self>,
        store: Arc<ArtifactStore>,
        request: PullRequest,
        then: Option<FollowUp>,
    ) -> Result<Value, ApiError> {
        let invalid =
            |message: &str| library_error(StatusCode::BAD_REQUEST, "invalid_library_pull", message);
        if !valid_repo(&request.repo) {
            return Err(invalid("Use a repository identifier like owner/name."));
        }
        let requested: Vec<String> = match (&request.file, &request.files) {
            (Some(file), None) => vec![file.clone()],
            (None, Some(files)) if !files.is_empty() && files.len() <= MAXIMUM_PARTS => {
                files.clone()
            }
            _ => return Err(invalid("Select one file or a bounded list of files.")),
        };
        if requested.iter().any(|file| !valid_file(file)) {
            return Err(invalid("Use repository-relative model file paths."));
        }
        if request
            .revision
            .as_deref()
            .is_some_and(|revision| !valid_revision(revision))
        {
            return Err(invalid("Use a full 40-character commit revision."));
        }
        if store.source_policy() == SourcePolicy::Offline {
            return Err(ArtifactError::Offline.into());
        }
        let (info, revision, headers, mut variants) = self
            .revision_variants(
                &store,
                &request.repo,
                request.revision.as_deref(),
                &requested,
            )
            .await?;
        if let [file] = requested.as_slice()
            && let Some(adapter) = resolve::adapters(&info.files, &headers)
                .into_iter()
                .find(|adapter| &adapter.file.path == file)
        {
            let Some(FollowUp::Attach { architecture, .. }) = &then else {
                return Err(library_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "library_adapter_needs_model",
                    "This file is an adapter. Attach it to an installed model with the same architecture instead of adding it as a model.",
                ));
            };
            if adapter.architecture.as_deref() != Some(architecture.as_str()) {
                return Err(adapter_mismatch(
                    adapter.architecture.as_deref(),
                    architecture,
                ));
            }
            variants.push(quant::Variant {
                label: Some("adapter".into()),
                primary: file.clone(),
                files: vec![adapter.file],
                parts: 1,
                complete: true,
                ..quant::Variant::default()
            });
        }
        if let (Some(FollowUp::AttachDrafter { artifact, .. }), [file]) =
            (&then, requested.as_slice())
        {
            let drafter = variants
                .iter()
                .filter(|variant| {
                    variant
                        .files
                        .iter()
                        .any(|known| known.sha256.as_deref() == Some(artifact.as_str()))
                })
                .flat_map(|variant| &variant.drafters)
                .find(|drafter| &drafter.file.path == file)
                .cloned()
                .ok_or_else(|| {
                    library_error(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "drafter_mismatch",
                        "This repository doesn't publish that drafter for the model's current file. Update the model first, or pick a drafter from its own repository.",
                    )
                })?;
            variants = vec![quant::Variant {
                label: Some("drafter".into()),
                primary: file.clone(),
                files: vec![drafter.file],
                parts: 1,
                complete: true,
                ..quant::Variant::default()
            }];
        }
        let accepts = |variant: &quant::Variant, file: &String| {
            variant
                .files
                .iter()
                .chain(variant.projectors.iter())
                .chain(variant.drafters.iter().map(|drafter| &drafter.file))
                .chain(variant.table.iter().flat_map(|slot| &slot.candidates))
                .any(|known| &known.path == file)
        };
        if !requested
            .iter()
            .all(|file| variants.iter().any(|variant| accepts(variant, file)))
        {
            return Err(library_error(
                StatusCode::NOT_FOUND,
                "library_file_not_found",
                "The selected model file is not in this repository revision.",
            ));
        }
        // A file may sit in several variants (a checkpoint's config.json, a bundle's GGUF, a
        // table or projector several quants share); the variant named by its primary file
        // wins, then the first that holds them all.
        let owns = |variant: &quant::Variant, file: &String| {
            let table = variant.table_file().map(|known| &known.path);
            variant
                .files
                .iter()
                .any(|known| &known.path == file && Some(&known.path) != table)
        };
        let holding: Vec<&quant::Variant> = variants
            .iter()
            .filter(|variant| requested.iter().all(|file| accepts(variant, file)))
            .filter(|variant| requested.iter().any(|file| owns(variant, file)))
            .collect();
        if holding.is_empty()
            && requested
                .iter()
                .all(|file| !variants.iter().any(|variant| owns(variant, file)))
        {
            return Err(library_error(
                StatusCode::NOT_FOUND,
                "library_file_not_found",
                "Select a model file. A projector, drafter or table downloads with the model it belongs to.",
            ));
        }
        let variant = holding
            .iter()
            .find(|variant| requested.contains(&variant.primary))
            .or(holding.first())
            .copied()
            .ok_or_else(|| invalid("Select files from exactly one quantization variant."))?;
        match variant.unsupported {
            None => {}
            Some(NO_ENGINE) => return Err(no_engine()),
            Some(COMPANION) => {
                return Err(library_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "library_companion_file",
                    "This file is a companion, such as a speech encoder, that no Juiced engine loads on its own. Select a model file.",
                ));
            }
            Some(_) => {
                return Err(library_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "library_needs_joining",
                    "This model is published as raw byte pieces (.gguf.partNofM) that must be joined into one file before any engine can read it. Juiced can't join them.",
                ));
            }
        }
        if !variant.complete {
            return Err(library_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "library_split_incomplete",
                "The hub does not list every part of this split model.",
            ));
        }
        let variant =
            self.chosen_companions(&store, variant, &requested, request.skip_projector)?;
        if !variant.verifiable() {
            return Err(library_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "library_file_unverifiable",
                "The hub did not publish a SHA-256 digest and size for every file.",
            ));
        }
        let mut variant = variant.clone();
        // A bitrate published on its own branch is named after that branch.
        if variant.checkpoint == Some(checkpoint::Kind::Exl3)
            && request.revision.is_some()
            && let Ok(branches) = self.hub.branches(&request.repo).await
            && let Some(branch) = branches
                .iter()
                .find(|branch| branch.commit == revision && branch.name != "main")
        {
            variant.label = Some(branch.name.clone());
        }
        self.resolve_small_files(&store, &request.repo, &revision, &mut variant)
            .await?;
        let variant = &variant;
        let mut key = format!("{}@{revision}:{}", request.repo, variant.primary);
        let companions = variant
            .files
            .iter()
            .zip(&variant.roles)
            .filter(|(_, role)| matches!(role, ArtifactRole::Projector | ArtifactRole::DraftModel))
            .map(|(file, _)| file);
        for companion in variant.table_file().into_iter().chain(companions) {
            key.push('+');
            key.push_str(&companion.path);
        }
        if let Some(existing) = self.find_pull(&key) {
            let mut record = existing.lock().unwrap_or_else(|error| error.into_inner());
            if record.follow_up.is_none()
                && let Some(then) = then
            {
                record.follow_up = Some(follow_up::Saved {
                    then,
                    outcome: FollowUpOutcome::default(),
                });
                self.persist(&record);
            }
            let mut view = record.view();
            view["reused_pull"] = json!(true);
            return Ok(view);
        }
        let names = checkpoint::member_names(variant)
            .map(<[String]>::to_vec)
            .unwrap_or_else(|| member_names(&variant.files));
        let mut parts = Vec::with_capacity(variant.files.len());
        for (file, name) in variant.files.iter().zip(&names) {
            let bytes = file.bytes.expect("verifiable size");
            parts.push(Part {
                file: file.path.clone(),
                name: (variant.files.len() > 1).then(|| name.clone()),
                request: DownloadRequest {
                    source_url: self
                        .hub
                        .resolve_url(&request.repo, &revision, &file.path)
                        .map_err(hub_api_error)?,
                    expected_sha256: file.sha256.clone().expect("verifiable digest"),
                    expected_bytes: Some(bytes),
                    maximum_bytes: bytes,
                },
                status: PartStatus::Queued,
            });
        }
        let set = if parts.len() > 1 {
            let specification = set_specification(variant, &names, &revision)
                .ok_or_else(|| invalid("Select files from exactly one quantization variant."))?;
            let (specification, id) = store.plan_set(specification).map_err(ApiError::from)?;
            Some(PlannedSet {
                id,
                specification,
                state: SetState::Pending,
            })
        } else {
            None
        };
        self.reserve_pull_slot()?;
        let digests: BTreeSet<String> = parts
            .iter()
            .map(|part| part.request.expected_sha256.clone())
            .collect();
        let presence = store.presence(&digests).map_err(ApiError::from)?;
        for part in &mut parts {
            part.status = existing_status(&presence, &part.request.expected_sha256);
        }
        let remaining: u64 = parts
            .iter()
            .map(|part| match &part.status {
                PartStatus::Queued => part.request.maximum_bytes,
                PartStatus::Job {
                    downloaded_bytes, ..
                } => part.request.maximum_bytes.saturating_sub(*downloaded_bytes),
                _ => 0,
            })
            .sum();
        if let Err(ArtifactError::InsufficientSpace(shortfall)) = store.require_space(remaining) {
            return Err(shortfall.into_error("download this model"));
        }
        let mut guarded = Some(request.expected_generation);
        for part in &mut parts {
            if !matches!(part.status, PartStatus::Queued) {
                continue;
            }
            let generation = guarded.take();
            match start(&store, part.request.clone(), generation).await {
                Ok(status) => part.status = status,
                Err(error) if generation.is_some() => return Err(error.into()),
                Err(ArtifactError::Conflict) => {}
                Err(error) => part.status = PartStatus::Failed(error.code()),
            }
        }
        let record = Arc::new(Mutex::new(PullRecord {
            id: crate::storage::generated_id().map_err(|_| {
                library_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "library_pull_identifier",
                    "A library acquisition identifier could not be generated.",
                )
            })?,
            key,
            repo: request.repo.clone(),
            revision,
            label: variant.label.clone(),
            parts,
            set,
            checkpoint: variant.checkpoint,
            follow_up: then.map(|then| follow_up::Saved {
                then,
                outcome: FollowUpOutcome::default(),
            }),
            released: false,
            removed: false,
        }));
        let view = {
            let record = record.lock().unwrap_or_else(|error| error.into_inner());
            self.persist(&record);
            record.view()
        };
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(record.clone());
        let library = self.clone();
        tokio::spawn(async move { library.drive(store, record).await });
        Ok(view)
    }

    async fn drive(self: Arc<Self>, store: Arc<ArtifactStore>, record: Arc<Mutex<PullRecord>>) {
        let mut resumes = BTreeMap::new();
        loop {
            if store.stopping() {
                return;
            }
            let snapshot: Vec<(usize, PartStatus, DownloadRequest)> = {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                if record.removed || record.terminal() {
                    self.finished.notify_one();
                    return;
                }
                record
                    .parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| (index, part.status.clone(), part.request.clone()))
                    .collect()
            };
            let mut updates = Vec::new();
            for (index, status, download) in snapshot {
                let next = match status {
                    PartStatus::Queued => match start(&store, download, None).await {
                        Ok(PartStatus::Queued) | Err(ArtifactError::Conflict) => None,
                        Ok(status) => Some(status),
                        Err(error) => Some(PartStatus::Failed(error.code())),
                    },
                    PartStatus::Job { id, reused, .. } => {
                        match observe(&store, &id, reused, &download.expected_sha256) {
                            Some(PartStatus::Failed(code)) => Some(
                                resume_dropped(&store, &id, reused, &mut resumes)
                                    .await
                                    .unwrap_or(PartStatus::Failed(code)),
                            ),
                            other => other,
                        }
                    }
                    _ => None,
                };
                if let Some(next) = next {
                    updates.push((index, next));
                }
            }
            let publish = {
                let mut record = record.lock().unwrap_or_else(|error| error.into_inner());
                if record.removed {
                    let started: Vec<(String, String)> = updates
                        .iter()
                        .filter_map(|(index, status)| match status {
                            PartStatus::Job { id, .. } => Some((
                                id.clone(),
                                record.parts[*index].request.expected_sha256.clone(),
                            )),
                            _ => None,
                        })
                        .collect();
                    Err((record.id.clone(), started))
                } else {
                    let changed = updates.iter().any(|(index, status)| {
                    !matches!(
                        (&record.parts[*index].status, status),
                        (PartStatus::Job { id: left, state: a, .. }, PartStatus::Job { id: right, state: b, .. })
                            if left == right && a == b
                    )
                });
                    for (index, status) in updates {
                        record.parts[index].status = status;
                    }
                    if changed {
                        self.persist(&record);
                    }
                    Ok((record.state().0 == "publishing")
                        .then(|| record.set.as_ref().map(|set| set.specification.clone()))
                        .flatten())
                }
            };
            let publish = match publish {
                Ok(publish) => publish,
                Err((id, started)) => {
                    self.discard_started(&store, &id, started).await;
                    self.finished.notify_one();
                    return;
                }
            };
            if let Some(specification) = publish {
                let state = match verify_parts(&store, &specification).await {
                    Ok(()) => publish_set(&store, specification).await,
                    Err(code) => SetState::Failed(code),
                };
                let mut record = record.lock().unwrap_or_else(|error| error.into_inner());
                if let Some(set) = &mut record.set {
                    set.state = state;
                }
                if !record.removed {
                    self.persist(&record);
                }
                self.finished.notify_one();
                return;
            }
            tokio::time::sleep(self.poll).await;
        }
    }
}

/// The console task a checkpoint kind serves.
fn kind_task(kind: checkpoint::Kind, primary: &str) -> Task {
    match kind {
        checkpoint::Kind::Transformers | checkpoint::Kind::Exl3 => Task::Chat,
        checkpoint::Kind::OnnxClassifier => Task::Classify,
        checkpoint::Kind::TheNoiseDiffusion if checkpoint::names_wan(primary) => Task::Video,
        checkpoint::Kind::TheNoiseDiffusion => Task::Image,
    }
}

/// Branches one search reads for an EXL3 repository's bitrates.
const BRANCH_VARIANTS: usize = 12;

/// The model id a checkpoint pull suggests: the repository name.
fn suggested_id(repo: &str) -> String {
    repo.split_once('/')
        .map_or(repo, |(_, name)| name)
        .to_owned()
}

/// The artifact set a multi-file variant publishes; `None` until every digest is known.
fn set_specification(
    variant: &quant::Variant,
    names: &[String],
    revision: &str,
) -> Option<ArtifactSetSpec> {
    if names.len() != variant.files.len() {
        return None;
    }
    Some(ArtifactSetSpec {
        schema_version: 1,
        origin: ArtifactSetOrigin {
            importer_id: IMPORTER_ID.into(),
            importer_version: IMPORTER_VERSION.into(),
            source_revision: revision.to_owned(),
        },
        primary: names.first()?.clone(),
        members: variant
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                Some(ArtifactSetMember {
                    name: names[index].clone(),
                    role: variant.roles.get(index).copied().unwrap_or(if index == 0 {
                        ArtifactRole::Model
                    } else {
                        ArtifactRole::WeightShard
                    }),
                    artifact: file.sha256.clone()?,
                    bytes: file.bytes?,
                })
            })
            .collect::<Option<Vec<_>>>()?,
    })
}

impl Library {
    /// SHA-256 digests the store learned for hub files it downloaded, keyed by repository,
    /// revision and path, so files the hub publishes no digest for are recognised later.
    fn learned_digests(&self, store: &ArtifactStore) -> BTreeMap<(String, String, String), String> {
        let Some(prefix) = self.hub.base_prefix() else {
            return BTreeMap::new();
        };
        store
            .completed_sources(&format!("{prefix}/"), LOCAL_SOURCES)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|record| {
                let (repo, revision, path) = self.hub.parse_resolve_url(&record.source_url)?;
                Some(((repo, revision, path), record.sha256))
            })
            .collect()
    }

    /// The model id the pull that published `set` suggests.
    pub fn set_suggested_id(&self, set: &str) -> Option<String> {
        self.pulls
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find_map(|record| {
                let record = record.lock().unwrap_or_else(|error| error.into_inner());
                (record.set.as_ref().is_some_and(|planned| planned.id == set))
                    .then(|| record.suggested_id())
                    .flatten()
            })
    }

    /// The repository name a downloaded checkpoint's primary file came from, as a model id.
    pub fn checkpoint_id(&self, store: &ArtifactStore, artifact: &str) -> Option<String> {
        self.learned_digests(store)
            .into_iter()
            .find(|(_, digest)| digest == artifact)
            .map(|((repo, _, _), _)| suggested_id(&repo))
    }

    /// The files a pull of `variant` downloads: its table slot filled with the requested
    /// table file, else the highest precision that fits on disk (llama.cpp reads it from
    /// there), and the requested projector, else the best-matched one unless `skip_projector`.
    fn chosen_companions(
        &self,
        store: &ArtifactStore,
        variant: &quant::Variant,
        requested: &[String],
        skip_projector: bool,
    ) -> Result<quant::Variant, ApiError> {
        let invalid =
            |message: &str| library_error(StatusCode::BAD_REQUEST, "invalid_library_pull", message);
        let mut chosen = variant.clone();
        if let Some(slot) = &variant.table {
            let named: Vec<&String> = requested
                .iter()
                .filter(|file| slot.candidates.iter().any(|known| &known.path == *file))
                .collect();
            let candidate = match named.as_slice() {
                [] => {
                    let model = variant.model_bytes().unwrap_or(0);
                    slot.candidates
                        .iter()
                        .find(|file| {
                            file.bytes.is_some_and(|bytes| {
                                store.require_space(model.saturating_add(bytes)).is_ok()
                            })
                        })
                        .or(slot.candidates.last())
                        .map(|file| file.path.clone())
                        .unwrap_or_default()
                }
                [one] => (*one).clone(),
                _ => return Err(invalid("Select one table file for this model.")),
            };
            chosen = resolve::with_table(variant, &candidate)
                .ok_or_else(|| invalid("Select one table file for this model."))?;
            if chosen
                .names
                .iter()
                .any(|name| !crate::runtime_arguments::valid_member_name(name))
            {
                chosen.names = (1..=chosen.parts)
                    .map(|part| crate::engines::split::name("model", part, chosen.parts))
                    .collect();
            }
        }
        let mut projectors: Vec<&quant::FileMeta> = variant
            .projectors
            .iter()
            .filter(|file| requested.contains(&file.path))
            .collect();
        if projectors.is_empty() && !skip_projector {
            projectors.extend(variant.projectors.first());
        }
        match projectors.as_slice() {
            [] => {}
            [projector] => {
                companion_slots(&mut chosen);
                let name = quant::basename(&projector.path);
                let name = if crate::runtime_arguments::valid_member_name(name)
                    && !chosen.names.iter().any(|known| known == name)
                {
                    name.to_owned()
                } else {
                    "mmproj.gguf".to_owned()
                };
                chosen.files.push((*projector).clone());
                chosen.roles.push(ArtifactRole::Projector);
                chosen.names.push(name);
            }
            _ => return Err(invalid("Select at most one projector for this model.")),
        }
        let drafters: Vec<&quant::FileMeta> = variant
            .drafters
            .iter()
            .map(|drafter| &drafter.file)
            .filter(|file| requested.contains(&file.path))
            .collect();
        match drafters.as_slice() {
            [] => {}
            [drafter] => {
                companion_slots(&mut chosen);
                let name = quant::basename(&drafter.path);
                let name = if crate::runtime_arguments::valid_member_name(name)
                    && !chosen.names.iter().any(|known| known == name)
                {
                    name.to_owned()
                } else {
                    "draft.gguf".to_owned()
                };
                chosen.files.push((*drafter).clone());
                chosen.roles.push(ArtifactRole::DraftModel);
                chosen.names.push(name);
            }
            _ => return Err(invalid("Select at most one drafter for this model.")),
        }
        Ok(chosen)
    }

    /// Learns the SHA-256 of each small file the hub keeps outside LFS by fetching it once and
    /// checking its size and git blob id against the repository listing.
    async fn resolve_small_files(
        &self,
        store: &ArtifactStore,
        repo: &str,
        revision: &str,
        variant: &mut quant::Variant,
    ) -> Result<(), ApiError> {
        if variant.files.iter().all(|file| file.sha256.is_some()) {
            return Ok(());
        }
        let learned = self.learned_digests(store);
        for file in &mut variant.files {
            if file.sha256.is_some() {
                continue;
            }
            if let Some(known) =
                learned.get(&(repo.to_owned(), revision.to_owned(), file.path.clone()))
            {
                file.sha256 = Some(known.clone());
                continue;
            }
            let (Some(blob), Some(bytes)) = (file.blob.as_deref(), file.bytes) else {
                return Err(library_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "library_file_unverifiable",
                    "The hub did not publish a SHA-256 digest and size for every file.",
                ));
            };
            let body = self
                .hub
                .fetch_file(repo, revision, &file.path, checkpoint::SMALL_FILE_BYTES)
                .await
                .map_err(hub_api_error)?;
            if body.len() as u64 != bytes || checkpoint::git_blob(&body) != blob {
                return Err(library_error(
                    StatusCode::BAD_GATEWAY,
                    "library_file_mismatch",
                    "A repository file did not match the size and git blob id the hub listed.",
                ));
            }
            file.sha256 = Some(format!(
                "{:x}",
                <sha2::Sha256 as sha2::Digest>::digest(&body)
            ));
        }
        Ok(())
    }
}

fn existing_status(presence: &Presence, digest: &str) -> PartStatus {
    if presence.artifacts.contains_key(digest) {
        return PartStatus::Present { job: None };
    }
    presence
        .jobs
        .get(digest)
        .and_then(|jobs| {
            jobs.iter()
                .find(|job| {
                    !matches!(
                        job.state,
                        JobState::Complete
                            | JobState::Failed
                            | JobState::Cancelled
                            | JobState::Quarantined
                    )
                })
                .or_else(|| {
                    jobs.iter()
                        .filter(|job| {
                            job.state == JobState::Failed
                                && job.error.as_deref() == Some(NETWORK_ERROR)
                                && job.downloaded_bytes > 0
                        })
                        .max_by_key(|job| job.downloaded_bytes)
                })
        })
        .map_or(PartStatus::Queued, |job| PartStatus::Job {
            id: job.id.clone(),
            state: job.state,
            downloaded_bytes: job.downloaded_bytes,
            reused: true,
        })
}

/// Resumes a part whose connection dropped, keeping its bytes. `None` means the job failed
/// for another reason or used up its resumes, so the pull fails.
async fn resume_dropped(
    store: &Arc<ArtifactStore>,
    id: &str,
    reused: bool,
    resumes: &mut BTreeMap<String, (usize, Instant)>,
) -> Option<PartStatus> {
    let job = store.job(id).ok()?;
    if job.state != JobState::Failed || job.error.as_deref() != Some(NETWORK_ERROR) {
        return None;
    }
    let (count, since) = resumes.entry(id.to_owned()).or_insert((0, Instant::now()));
    let wait = *NETWORK_RESUMES.get(*count)?;
    let waiting = PartStatus::Job {
        id: id.to_owned(),
        state: JobState::Failed,
        downloaded_bytes: job.downloaded_bytes,
        reused,
    };
    if since.elapsed() < wait {
        return Some(waiting);
    }
    let resumed = {
        let store = store.clone();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || store.resume(&id, job.revision))
            .await
            .unwrap_or(Err(ArtifactError::Stop))
    };
    match resumed {
        Ok(view) => {
            *count += 1;
            *since = Instant::now();
            Some(PartStatus::Job {
                id: id.to_owned(),
                state: view.state,
                downloaded_bytes: view.downloaded_bytes,
                reused,
            })
        }
        Err(ArtifactError::Limit | ArtifactError::Busy | ArtifactError::Conflict) => Some(waiting),
        Err(_) => None,
    }
}

async fn start(
    store: &Arc<ArtifactStore>,
    download: DownloadRequest,
    expected_generation: Option<u64>,
) -> Result<PartStatus, ArtifactError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let mut attempts = if expected_generation.is_some() { 1 } else { 4 };
        // A finishing transfer frees its slot just after the store refuses a new one, so a
        // refusal with free slots is retried before it counts as a hard limit; a refusal
        // while every slot is busy leaves the part queued for the next pass.
        let mut slot_attempts = 8;
        loop {
            let generation = expected_generation.unwrap_or_else(|| store.generation());
            match store.start_download(download.clone(), generation) {
                Ok(job) => {
                    return Ok(PartStatus::Job {
                        id: job.id,
                        state: job.state,
                        downloaded_bytes: job.downloaded_bytes,
                        reused: false,
                    });
                }
                Err(ArtifactError::Conflict) if attempts > 1 => attempts -= 1,
                // Decided here, under the same refusal, so a slot freed between the refusal
                // and a later check cannot turn a busy store into a failed part.
                Err(ArtifactError::Limit) if store.active_work_full() => {
                    return Ok(PartStatus::Queued);
                }
                Err(ArtifactError::Limit) if slot_attempts > 1 => {
                    slot_attempts -= 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => return Err(error),
            }
        }
    })
    .await
    .unwrap_or(Err(ArtifactError::Stop))
}

fn observe(store: &ArtifactStore, id: &str, reused: bool, digest: &str) -> Option<PartStatus> {
    match store.job(id) {
        Ok(job) => Some(match job.state {
            JobState::Complete => PartStatus::Present {
                job: Some(id.to_owned()),
            },
            JobState::Failed => PartStatus::Failed("artifact_job_failed"),
            JobState::Cancelled => PartStatus::Failed("artifact_job_cancelled"),
            JobState::Quarantined => PartStatus::Failed("artifact_job_quarantined"),
            state => PartStatus::Job {
                id: id.to_owned(),
                state,
                downloaded_bytes: job.downloaded_bytes,
                reused,
            },
        }),
        Err(ArtifactError::NotFound) => {
            let digests = BTreeSet::from([digest.to_owned()]);
            Some(
                if store
                    .presence(&digests)
                    .is_ok_and(|presence| presence.artifacts.contains_key(digest))
                {
                    PartStatus::Present { job: None }
                } else {
                    PartStatus::Failed("artifact_job_missing")
                },
            )
        }
        Err(_) => None,
    }
}

/// Checks each downloaded part of a split set against the first part's header, so a table
/// file that belongs to another build fails the pull instead of the launch.
async fn verify_parts(
    store: &Arc<ArtifactStore>,
    specification: &ArtifactSetSpec,
) -> Result<(), &'static str> {
    let store = store.clone();
    let specification = specification.clone();
    tokio::task::spawn_blocking(move || {
        let Some((_, _, parts)) = crate::engines::split::parse(&specification.primary) else {
            return Ok(());
        };
        let read = |artifact: &str, full: bool| {
            let path = store.stored_path(artifact)?;
            let mut file = std::fs::File::open(path).ok()?;
            let bytes = file.metadata().ok()?.len();
            crate::profiles::read_gguf_evidence(&mut file, bytes, full).ok()
        };
        let mut expected = None;
        for member in &specification.members {
            let Some((_, part, count)) = crate::engines::split::parse(&member.name) else {
                continue;
            };
            if count != parts {
                continue;
            }
            let Some(evidence) = read(&member.artifact, part == 1) else {
                return Err("library_split_unreadable");
            };
            if part == 1 {
                expected = evidence.split_tensors;
                continue;
            }
            let fits = evidence.split_no == Some(u64::from(part - 1))
                && evidence.split_count == Some(u64::from(parts))
                && expected.is_none_or(|count| evidence.split_tensors == Some(count));
            if !fits {
                return Err("library_split_mismatch");
            }
        }
        Ok(())
    })
    .await
    .unwrap_or(Err("artifact_operation_interrupted"))
}

async fn publish_set(store: &Arc<ArtifactStore>, specification: ArtifactSetSpec) -> SetState {
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let operation = SetOperation::unbounded(Arc::new(AtomicBool::new(false)));
        let mut last = ArtifactError::Conflict;
        for _ in 0..64 {
            match store.publish_set(specification.clone(), store.generation(), &operation) {
                Ok(_) => return SetState::Published,
                Err(ArtifactError::Conflict) => last = ArtifactError::Conflict,
                // Member downloads release their transfer slots just after they finish.
                Err(ArtifactError::Limit) => {
                    last = ArtifactError::Limit;
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return SetState::Failed(error.code()),
            }
        }
        SetState::Failed(last.code())
    })
    .await
    .unwrap_or(SetState::Failed("artifact_operation_interrupted"))
}

/// Gives a variant explicit member names and roles before a companion joins its files.
fn companion_slots(variant: &mut quant::Variant) {
    if variant.names.len() != variant.files.len() {
        variant.names = member_names(&variant.files);
    }
    if variant.roles.len() != variant.files.len() {
        variant.roles = (0..variant.files.len())
            .map(|index| {
                if index == 0 {
                    ArtifactRole::Model
                } else {
                    ArtifactRole::WeightShard
                }
            })
            .collect();
    }
}

fn member_names(files: &[quant::FileMeta]) -> Vec<String> {
    let label = |value: &str| {
        !value.is_empty()
            && value.len() <= 64
            && value.as_bytes()[0].is_ascii_alphanumeric()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    };
    let mut names: Vec<String> = Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        let base = quant::basename(&file.path);
        let name = if label(base) && !names.iter().any(|known| known == base) {
            base.to_owned()
        } else {
            format!("part-{:05}-of-{:05}.gguf", index + 1, files.len())
        };
        names.push(name);
    }
    names
}

/// Variants of a repository's files: its known file sets first, then single and split
/// files, then checkpoint folders when `pipeline` is given.
fn grouped(
    repo: &str,
    files: &[quant::FileMeta],
    summary: Option<&RepoSummary>,
    headers: &resolve::Headers,
    settled: bool,
) -> Vec<quant::Variant> {
    let mut variants = layouts::known().bundles(repo, files);
    let sets = variants.len();
    variants.extend(resolve::variants(files, headers, settled));
    if let Some(summary) = summary {
        variants.extend(checkpoint::variants(files, summary));
    }
    let covered = covered_files(&variants[..sets]);
    let mut index = 0;
    variants.retain(|variant| {
        index += 1;
        index <= sets || !covered.contains(&variant.primary)
    });
    variants
}

/// Files no lone variant should stand for: every bundle's primary, every file of a complete
/// bundle, whose components run only together, and the sidecar tensors of any.
fn covered_files(bundles: &[quant::Variant]) -> Vec<String> {
    bundles
        .iter()
        .flat_map(|bundle| {
            bundle
                .files
                .iter()
                .zip(&bundle.roles)
                .filter(|(_, role)| bundle.complete || **role == ArtifactRole::ExternalTensor)
                .map(|(file, _)| file.path.clone())
                .chain([bundle.primary.clone()])
        })
        .collect()
}

fn apply_info(
    entry: &mut Entry,
    info: Option<&Result<Arc<RepoInfo>, HubError>>,
    headers: &resolve::Headers,
    settled: bool,
    branches: Option<&[(hub::Branch, Arc<RepoInfo>)]>,
) {
    match info {
        Some(Ok(info)) => {
            entry.revision = info.revision.clone();
            entry.metadata = "huggingface";
            entry.metadata_error = None;
            entry.files_truncated = Some(info.files_truncated);
            entry.parameters = info.parameters.or(entry.parameters);
            let mut variants = grouped(
                &entry.repo,
                &info.files,
                Some(&info.summary),
                headers,
                settled,
            );
            for (branch, info) in branches.into_iter().flatten() {
                variants.extend(
                    checkpoint::variants(&info.files, &info.summary)
                        .into_iter()
                        .filter(|variant| variant.checkpoint == Some(checkpoint::Kind::Exl3))
                        .map(|mut variant| {
                            variant.label = Some(branch.name.clone());
                            variant.revision = info.revision.clone();
                            variant
                        }),
                );
            }
            mark_engineless(
                &entry.repo,
                entry.task,
                entry.summary.as_ref().or(Some(&info.summary)),
                &mut variants,
            );
            variants.retain(|variant| variant.unsupported != Some(COMPANION));
            // An adapter-only repository runs no task of its own; its adapters attach to a model.
            entry.adapters = resolve::adapters(&info.files, headers);
            if variants.is_empty() && !entry.adapters.is_empty() {
                entry.task = None;
            }
            entry.variants = Some(variants);
            if entry.summary.is_none() {
                entry.summary = Some(info.summary.clone());
            } else if let Some(summary) = &mut entry.summary {
                summary.license = summary.license.take().or(info.summary.license.clone());
                summary.gated = summary.gated.or(info.summary.gated);
            }
        }
        Some(Err(error)) => entry.metadata_error = Some(error.code()),
        None => {}
    }
}

fn attach_local(
    entries: &mut Vec<Entry>,
    local: Vec<LocalFile>,
    terms: &[String],
    task: Option<Task>,
    limit: usize,
) {
    let mut leftovers: BTreeMap<String, Vec<LocalFile>> = BTreeMap::new();
    for file in local {
        let mut attached = false;
        for entry in entries.iter_mut().filter(|entry| entry.repo == file.repo) {
            attached = true;
            if entry.metadata == "huggingface" {
                continue;
            }
            // A listing names files without sizes; the copy on disk supplies them.
            if entry.metadata != "listing" {
                entry.metadata = "local";
            }
            entry.revision.get_or_insert_with(|| file.revision.clone());
            let variants = entry.variants.get_or_insert_with(Vec::new);
            let mut files: Vec<quant::FileMeta> = variants
                .drain(..)
                .flat_map(|variant| {
                    let tables = variant.table.into_iter().flat_map(|slot| slot.candidates);
                    variant
                        .files
                        .into_iter()
                        .chain(variant.projectors)
                        .chain(variant.drafters.into_iter().map(|drafter| drafter.file))
                        .chain(tables)
                })
                .collect();
            files.retain(|known| known.path != file.file.path);
            files.push(file.file.clone());
            files.sort_by(|left, right| left.path.cmp(&right.path));
            files.dedup_by(|left, right| left.path == right.path);
            *variants = grouped(&entry.repo, &files, None, &resolve::Headers::new(), false);
        }
        if !attached {
            leftovers.entry(file.repo.clone()).or_default().push(file);
        }
    }
    if task.is_some() {
        return;
    }
    for (repo, files) in leftovers.into_iter().take(limit) {
        let haystack = std::iter::once(repo.to_ascii_lowercase())
            .chain(files.iter().map(|file| file.file.path.to_ascii_lowercase()))
            .collect::<Vec<_>>()
            .join(" ");
        if !terms.iter().all(|term| haystack.contains(term.as_str())) {
            continue;
        }
        let metas: Vec<quant::FileMeta> = files.iter().map(|file| file.file.clone()).collect();
        let variants = grouped(&repo, &metas, None, &resolve::Headers::new(), false);
        if variants.is_empty() {
            continue;
        }
        entries.push(Entry {
            id: repo.clone(),
            name: repo
                .split_once('/')
                .map_or(repo.as_str(), |(_, name)| name)
                .to_owned(),
            repo: repo.clone(),
            task: None,
            source: "local",
            summary: None,
            revision: files.first().map(|file| file.revision.clone()),
            metadata: "local",
            metadata_error: None,
            metadata_note: None,
            retry_after: None,
            files_truncated: None,
            estimate: listing::estimate(&repo, None, &variants),
            variants: Some(variants),
            adapters: Vec::new(),
            parameters: None,
            listed: None,
            branches: None,
        });
    }
}

fn entry_json(
    entry: &Entry,
    presence: Option<&Presence>,
    cache: Option<&CachePresence>,
    pullable: bool,
    store: Option<&ArtifactStore>,
    host: resolve::Host,
) -> Value {
    let summary = entry.summary.as_ref();
    let variants = entry.variants.as_ref().map(|variants| {
        // A listing has names without sizes, and a header pass that left files unread may take
        // a table or drafter for a model by its name, so no host rule picks among them.
        let preferred = (entry.metadata != "listing" && entry.metadata_note.is_none())
            .then(|| resolve::default_variant(variants, host, entry.parameters))
            .flatten();
        variants
            .iter()
            .enumerate()
            .map(|(index, variant)| {
                let mut row = variant_json(entry, variant, presence, cache, pullable, store);
                // A sibling with a table part shows the model has per-layer tables; a build
                // without one keeps them inside its own files, so its size counts them. A read
                // tensor table says so exactly.
                let inside = variant
                    .tensors
                    .as_ref()
                    .map(|tensors| tensors.table_bytes > 0);
                if variant.table.is_none()
                    && variant.checkpoint.is_none()
                    && inside
                        .unwrap_or_else(|| variants.iter().any(|sibling| sibling.table.is_some()))
                {
                    row["table_inside"] = json!(true);
                    let counted = variant.tensors.is_some()
                        || resolve::inside_table_bytes(variant, variants).is_some();
                    if let Some(resident) =
                        resolve::resident_bytes(variant, variants).filter(|_| counted)
                    {
                        row["resident_bytes"] = json!(resident);
                        row["size_basis"] = json!(if variant.tensors.is_some() {
                            "exact"
                        } else {
                            "estimate"
                        });
                    }
                }
                if let Some(tensors) = &variant.tensors {
                    row["tensors"] = tensors.view();
                }
                if let Some((bits, source)) = bits_per_weight(variant) {
                    row["bits_per_weight"] = json!((bits * 100.0).round() / 100.0);
                    row["bits_source"] = json!(source);
                }
                if let Some(pick) = preferred.filter(|pick| pick.index == index) {
                    row["default"] = json!({"fits": pick.fits});
                }
                row
            })
            .collect::<Vec<_>>()
    });
    json!({
        "id": entry.id,
        "repo": entry.repo,
        "name": entry.name,
        "publisher": entry.repo.split('/').next(),
        "task": entry.task,
        "source": entry.source,
        "engine": layouts::known().engine(&entry.repo).map(Engine::name),
        "license": summary.and_then(|summary| summary.license.clone()),
        "downloads": summary.and_then(|summary| summary.downloads),
        "likes": summary.and_then(|summary| summary.likes),
        "trending_score": summary.and_then(|summary| summary.trending_score),
        "last_modified": summary.and_then(|summary| summary.last_modified.as_deref()),
        "created_at": summary.and_then(|summary| summary.created_at.as_deref()),
        "gated": summary.and_then(|summary| summary.gated),
        "pipeline_tag": summary.and_then(|summary| summary.pipeline_tag.as_deref()),
        "parameters": summary.and_then(|summary| summary.parameters),
        "architecture": summary.and_then(|summary| {
            summary.architecture.as_deref().or(summary.model_class.as_deref())
        }),
        "context_length": summary.and_then(|summary| summary.context_length),
        "base_models": summary.map(|summary| &summary.base_models),
        "estimate": entry.estimate.as_ref().map(|estimate| json!({
            "bytes": estimate.bytes, "label": estimate.label, "basis": estimate.basis,
        })),
        "revision": entry.revision,
        "metadata": entry.metadata,
        "metadata_error": entry.metadata_error,
        "metadata_note": entry.metadata_note,
        "retry_after": entry.retry_after.map(|wait| wait.as_secs().max(1)),
        "files_truncated": entry.files_truncated,
        "branches": entry.branches,
        "quants": variants,
        "adapters": entry.adapters.iter().map(|adapter| json!({
            "file": adapter.file.path, "bytes": adapter.file.bytes, "sha256": adapter.file.sha256,
            "architecture": adapter.architecture, "adapter_type": adapter.adapter_type,
            "alpha": adapter.alpha, "base_model": adapter.base_model,
        })).collect::<Vec<_>>(),
    })
}

/// A variant's measured bits per weight: from its read tensor tables, or the bitrate an EXL3
/// checkpoint's branch states (`4.0bpw`). Never from a GGUF quant label, which only names the
/// main tensor type.
fn bits_per_weight(variant: &quant::Variant) -> Option<(f64, &'static str)> {
    if let Some(bits) = variant
        .tensors
        .as_ref()
        .and_then(|tensors| tensors.bits_per_weight())
    {
        return Some((bits, "tensors"));
    }
    if variant.checkpoint != Some(checkpoint::Kind::Exl3) {
        return None;
    }
    let label = variant.label.as_deref()?.to_ascii_lowercase();
    let bits: f64 = label
        .strip_suffix("bpw")?
        .trim_end_matches(['_', '-'])
        .parse()
        .ok()?;
    (bits > 0.0 && bits <= 32.0).then_some((bits, "exl3_branch"))
}

fn variant_json(
    entry: &Entry,
    variant: &quant::Variant,
    presence: Option<&Presence>,
    cache: Option<&CachePresence>,
    pullable: bool,
    store: Option<&ArtifactStore>,
) -> Value {
    // Several checkpoints can share a primary file such as config.json, so a checkpoint is
    // present only as the exact set its pull publishes.
    let checkpoint_set = variant.checkpoint.and_then(|_| {
        let names = checkpoint::member_names(variant)?;
        let revision = variant.revision.as_deref().or(entry.revision.as_deref())?;
        let specification = set_specification(variant, names, revision)?;
        store?.plan_set(specification).ok().map(|(_, id)| id)
    });
    let files: Vec<Value> = variant
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            json!({
                "file": file.path, "bytes": file.bytes, "sha256": file.sha256,
                "member": variant.names.get(index),
            })
        })
        .collect();
    let digests: Vec<&str> = variant
        .files
        .iter()
        .filter_map(|file| file.sha256.as_deref())
        .collect();
    let cached: Vec<&(std::path::PathBuf, bool)> = cache
        .map(|cache| {
            variant
                .files
                .iter()
                .filter_map(|file| cache.find(&entry.repo, &file.path, file.sha256.as_deref()))
                .collect()
        })
        .unwrap_or_default();
    let in_cache =
        variant.complete && !variant.files.is_empty() && cached.len() == variant.files.len();
    let local = (presence.is_some() || cache.is_some()).then(|| {
        let present = presence.map_or(0, |presence| {
            digests
                .iter()
                .filter(|digest| presence.artifacts.contains_key(**digest))
                .count()
        });
        let set = presence.and_then(|presence| {
            digests.first().and_then(|primary| {
                presence
                    .sets
                    .get(*primary)?
                    .iter()
                    .find(|id| {
                        variant.files.len() > 1
                            && (variant.checkpoint.is_none()
                                || checkpoint_set.as_deref() == Some(id.as_str()))
                    })
                    .cloned()
            })
        });
        let stored = variant.verifiable()
            && present == variant.files.len()
            && (variant.checkpoint.is_none() || set.is_some());
        json!({
            "present": stored || in_cache,
            "present_files": present.max(cached.len()),
            "set": set,
            "storage": if stored { Some("artifact_store") } else if in_cache { Some("huggingface_cache") } else { None },
            "path": (!stored && in_cache && variant.files.len() == 1).then(|| cached[0].0.clone()),
            "read_only": (!stored && in_cache).then(|| cached.iter().all(|hit| hit.1)),
        })
    });
    let jobs = presence.map(|presence| {
        variant
            .files
            .iter()
            .filter_map(|file| Some((file, presence.jobs.get(file.sha256.as_deref()?)?)))
            .flat_map(|(file, jobs)| {
                jobs.iter().filter(|job| job.state != JobState::Complete).map(|job| {
                    json!({
                        "file": file.path, "id": job.id, "revision": job.revision,
                        "state": job.state, "downloaded_bytes": job.downloaded_bytes,
                        "expected_bytes": job.expected_bytes, "writer_active": job.writer_active,
                    })
                })
            })
            .collect::<Vec<_>>()
    });
    let kind = if variant.checkpoint.is_some() {
        "checkpoint"
    } else if variant.roles.is_empty() {
        "quant"
    } else {
        "bundle"
    };
    json!({
        "label": variant.label,
        "kind": kind,
        "format": variant.checkpoint,
        "revision": variant.revision,
        "engine": variant
            .checkpoint
            .map(|kind| kind.engine())
            .or(entry.pinned(Some(variant)))
            .map(Engine::name),
        "engines": if variant.unsupported == Some(NO_ENGINE) {
            Vec::new()
        } else {
            entry.runs_on(Some(variant))
        }
        .into_iter()
        .map(Engine::name)
        .collect::<Vec<_>>(),
        "native_id": (!variant.roles.is_empty())
            .then(|| layouts::known().set_for(&entry.repo, &variant.primary))
            .flatten()
            .map(|set| set.name.as_str()),
        "file": variant.primary,
        "parts": variant.parts,
        "complete": variant.complete,
        "bytes": variant.bytes(),
        "model_bytes": variant.model_bytes(),
        "sha256": (variant.files.len() == 1 || !variant.roles.is_empty()).then(|| variant.files[0].sha256.clone()).flatten(),
        "files": files,
        "pullable": pullable
            && entry.metadata == "huggingface"
            && variant.verifiable()
            && variant.unsupported.is_none(),
        "unsupported": variant.unsupported,
        "mtp": variant.mtp,
        "table": variant.table.as_ref().map(|slot| json!({
            "part": slot.part, "parts": slot.parts,
            "file": variant.table_file().map(|file| file.path.as_str()),
            "candidates": slot.candidates.iter().map(|file| json!({
                "file": file.path, "bytes": file.bytes, "sha256": file.sha256,
                "label": quant::label_for(&file.path),
            })).collect::<Vec<_>>(),
        })),
        "projectors": variant.projectors.iter().map(|file| json!({
            "file": file.path, "bytes": file.bytes, "sha256": file.sha256,
            "label": quant::label_for(&file.path),
        })).collect::<Vec<_>>(),
        "drafters": variant.drafters.iter().map(|drafter| json!({
            "file": drafter.file.path, "bytes": drafter.file.bytes, "sha256": drafter.file.sha256,
            "label": quant::label_for(&drafter.file.path), "kind": drafter.kind,
            "spec_type": drafter.kind.spec_type(),
        })).collect::<Vec<_>>(),
        "default_drafter": variant
            .default_drafter
            .and_then(|index| variant.drafters.get(index))
            .map(|drafter| drafter.file.path.as_str()),
        "local": local,
        "jobs": jobs,
    })
}
