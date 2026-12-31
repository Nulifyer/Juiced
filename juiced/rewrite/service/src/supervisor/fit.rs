use super::{Manager, Worker};
use crate::{
    ApiError,
    artifacts::ArtifactRole,
    config::{ModelSpec, Policy},
    engines::{
        memory::{self, Breakdown, CacheType, FitDevice, Plan},
        models::{self, ModelFormat},
    },
    launch_provenance::Placement,
    profiles::{DeclaredContext, LaunchOptions, ModelShape},
    runtime_bundle::{BundleSpec, FileRole},
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, atomic::Ordering},
    time::{Duration, Instant},
};

const FIT_EXECUTABLE: &str = "llama-fit-params";
const FIT_TIMEOUT: Duration = Duration::from_secs(20);
/// A start waits longer than a view: without an answer it puts every layer on the GPU, and the
/// tool searches longest when little memory is free.
const START_FIT_TIMEOUT: Duration = Duration::from_secs(60);
const FIT_OUTPUT_LIMIT: usize = 64 * 1024;
const MAX_FIT_SLOTS: u64 = 256;
const FIT_CACHE_ENTRIES: usize = 256;
/// The library that marks each GPU backend's build, and the backend's name in the engine catalog.
/// ik_llama.cpp compiles CUDA into `libggml.so`, so only the runtime it ships names the backend.
const GPU_LIBRARIES: [(&str, &str); 5] = [
    ("libggml-vulkan", "vulkan"),
    ("libggml-hip", "rocm"),
    ("libggml-cuda", "cuda"),
    ("libggml-metal", "metal"),
    ("libcudart", "cuda"),
];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FitQuery {
    pub context_tokens: Option<u32>,
    pub gpu_layers: Option<u32>,
    pub kv_cache_type: Option<String>,
    pub parallel_slots: Option<u32>,
    /// llama.cpp device names to estimate with; empty means every device the engine sees.
    pub devices: Option<String>,
}

impl FitQuery {
    fn is_draft(&self) -> bool {
        self.context_tokens.is_some()
            || self.gpu_layers.is_some()
            || self.kv_cache_type.is_some()
            || self.parallel_slots.is_some()
            || self.devices.is_some()
    }
}

fn fit_cache() -> &'static Mutex<HashMap<String, Vec<FitDevice>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<FitDevice>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn fit_gate() -> &'static tokio::sync::Semaphore {
    static GATE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Semaphore::new(1))
}

/// The arguments a launch of `spec` passes once Juiced's model defaults are added; the same
/// rule as the launch plan, so fit and settings views match the running engine.
pub(super) fn with_model_defaults(
    spec: &ModelSpec,
    mut args: Vec<String>,
    shape: &(DeclaredContext, ModelShape),
    companions: &crate::companions::Launch,
) -> Vec<String> {
    if spec.juiced_defaults && spec.execution_profile.native_model_id().is_none() {
        memory::LlamaDefaults::for_model(
            &shape.1,
            shape.0.architecture.as_deref(),
            recipe_backend(spec),
        )
        .on_gpu(runs_on_gpu(spec))
        .with_drafter(companions.draft_kind)
        .with_tuned(spec.current_tuning())
        .apply(&mut args);
    }
    args
}

fn read_shape(path: &Path) -> Option<(DeclaredContext, ModelShape)> {
    let mut file = std::fs::File::open(path).ok()?;
    crate::profiles::read_gguf_shape(&mut file).ok()
}

fn file_bytes(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |metadata| metadata.len())
}

/// Whether the model's engine build has a GPU backend; a build Juiced can't inspect counts as CPU.
pub(crate) fn runs_on_gpu(spec: &ModelSpec) -> bool {
    bundle_gpu(spec.execution_profile.runtime_bundle()).unwrap_or(false)
}

pub(super) fn bundle_gpu(bundle: Option<&BundleSpec>) -> Option<bool> {
    bundle.map(|bundle| gpu_backend(bundle).is_some())
}

fn gpu_backend(bundle: &BundleSpec) -> Option<&'static str> {
    bundle.files.iter().find_map(|file| {
        let name = file.path.file_name()?.to_str()?;
        GPU_LIBRARIES
            .iter()
            .find(|(prefix, _)| name.starts_with(prefix))
            .map(|(_, backend)| *backend)
    })
}

/// The backend whose measured recipes fit this model's engine. They were all measured on
/// llama.cpp's own builds, so ik_llama.cpp has none.
pub(crate) fn recipe_backend(spec: &ModelSpec) -> Option<&'static str> {
    if spec.execution_profile.adapter != crate::config::Provider::LlamaCpp {
        return None;
    }
    gpu_backend(spec.execution_profile.runtime_bundle()?)
}

fn companion_bytes(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    wanted: crate::artifacts::ArtifactRole,
) -> u64 {
    let in_place: u64 = spec
        .companions
        .iter()
        .filter(|companion| companion.role == wanted)
        .map(|companion| file_bytes(&companion.path))
        .sum();
    let managed: u64 = worker
        .and_then(|worker| worker._artifact.as_ref())
        .map(|artifact| {
            artifact
                .companions()
                .into_iter()
                .filter(|(_, role, _)| *role == wanted)
                .map(|(_, _, path)| file_bytes(path))
                .sum()
        })
        .unwrap_or(0);
    in_place.saturating_add(managed)
}

fn projector_bytes(spec: &ModelSpec, worker: Option<&Worker>, saved: &[String]) -> u64 {
    if crate::companions::text_only(saved)
        || spec.execution_profile.adapter == crate::config::Provider::Strata
    {
        return 0;
    }
    companion_bytes(spec, worker, crate::artifacts::ArtifactRole::Projector)
}

fn managed_companions(worker: Option<&Worker>) -> Vec<(String, ArtifactRole, PathBuf)> {
    worker
        .and_then(|worker| worker._artifact.as_ref())
        .map(|artifact| {
            artifact
                .companions()
                .into_iter()
                .map(|(name, role, path)| (name.to_owned(), role, path.to_owned()))
                .collect()
        })
        .unwrap_or_default()
}

/// The model file `llama-fit-params` opens. llama.cpp finds a split model's other parts from
/// the first part's name, so a stored split model is linked under part names as its launch
/// is; the stored path keys the cache so the temporary links do not defeat it.
pub(super) struct ProbeModel {
    stored: PathBuf,
    opened: PathBuf,
    /// Set for a real start: another model may have been unloaded since the last measurement.
    measure_again: bool,
    _links: Option<tempfile::TempDir>,
}

impl ProbeModel {
    pub(super) fn stored(path: &Path) -> Self {
        Self {
            stored: path.to_owned(),
            opened: path.to_owned(),
            measure_again: false,
            _links: None,
        }
    }

    fn of(spec: &ModelSpec, worker: Option<&Worker>) -> Result<Self, &'static str> {
        let unlinked = Self::stored(&spec.model_file);
        let Some(artifact) = worker.and_then(|worker| worker._artifact.as_ref()) else {
            return Ok(unlinked);
        };
        let companions = artifact.companions();
        let mut shards = companions
            .iter()
            .filter(|(_, role, _)| *role == ArtifactRole::WeightShard)
            .map(|(name, _, path)| (*name, *path))
            .peekable();
        if shards.peek().is_none() {
            return Ok(unlinked);
        }
        let links = tempfile::Builder::new()
            .prefix("juiced-fit-")
            .tempdir()
            .map_err(|_| "fit_params_split")?;
        let opened = artifact
            .primary_name()
            .and_then(|primary| {
                crate::engines::split::link_parts(primary, artifact.path(), shards, links.path())
            })
            .ok_or("fit_params_split")?;
        Ok(Self {
            opened,
            _links: Some(links),
            ..unlinked
        })
    }
}

/// The launch arguments with each `{member:NAME}` replaced by that companion's path, so
/// `llama-fit-params` loads the files the launch loads (a per-layer table given with `--ple`).
fn with_member_paths(spec: &ModelSpec, worker: Option<&Worker>, args: &[String]) -> Vec<String> {
    let members: Vec<(String, PathBuf)> = spec
        .companions
        .iter()
        .map(|companion| (companion.name.clone(), companion.path.clone()))
        .chain(
            managed_companions(worker)
                .into_iter()
                .map(|(name, _, path)| (name, path)),
        )
        .collect();
    let path = |name: &str| {
        members
            .iter()
            .find(|(known, _)| known == name)
            .and_then(|(_, path)| path.to_str())
    };
    args.iter()
        .map(|argument| {
            let (prefix, value) = argument
                .split_once('=')
                .filter(|(flag, _)| flag.starts_with('-'))
                .map_or(("", argument.as_str()), |(flag, value)| (flag, value));
            match value
                .strip_prefix("{member:")
                .and_then(|rest| rest.strip_suffix('}'))
                .and_then(path)
            {
                Some(path) if prefix.is_empty() => path.to_owned(),
                Some(path) => format!("{prefix}={path}"),
                None => argument.clone(),
            }
        })
        .collect()
}

/// What the launch does with the attached drafter and adapter, decided as the launch plan
/// decides it.
pub(super) fn companion_launch(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    saved: &[String],
    options: Option<&LaunchOptions>,
) -> crate::companions::Launch {
    let members = managed_companions(worker);
    let slots = options
        .and_then(|options| options.parallel_slots)
        .map_or(u64::from(spec.max_inflight), u64::from);
    let target = members
        .iter()
        .any(|(_, role, _)| *role == ArtifactRole::DraftModel)
        .then(|| crate::companions::read_header(&spec.model_file))
        .flatten()
        .and_then(|header| header.architecture);
    let borrowed: Vec<(&str, ArtifactRole, &Path)> = members
        .iter()
        .map(|(name, role, path)| (name.as_str(), *role, path.as_path()))
        .collect();
    crate::companions::launch(
        spec.execution_profile.adapter,
        saved,
        slots,
        &borrowed,
        target.as_deref(),
        spec.adapter_scale,
    )
}

fn companion_reserve(
    worker: Option<&Worker>,
    companions: &crate::companions::Launch,
    plan: &Plan,
) -> (u64, u64) {
    let members = managed_companions(worker);
    let path = |flag: &str| {
        let appended = companions
            .appended
            .iter()
            .find(|appended| appended.flag.starts_with(flag))?;
        members
            .iter()
            .find(|(name, _, _)| *name == appended.member)
            .map(|(_, _, path)| path.clone())
    };
    let draft = path("-md").map_or(0, |path: PathBuf| {
        let read = read_shape(&path);
        memory::drafter_bytes(
            read.as_ref().map(|(_, shape)| shape),
            read.as_ref()
                .and_then(|(declared, _)| declared.architecture.as_deref()),
            file_bytes(&path),
            companions.draft_kind == Some(crate::library::quant::DraftKind::Mtp),
            plan,
        )
    });
    let adapter = path("--lora").map_or(0, |path: PathBuf| file_bytes(&path));
    (draft, adapter)
}

/// The model file plus the other parts of a split model and a per-layer table file.
fn weight_bytes(spec: &ModelSpec, worker: Option<&Worker>) -> u64 {
    file_bytes(&spec.model_file)
        .saturating_add(companion_bytes(
            spec,
            worker,
            crate::artifacts::ArtifactRole::WeightShard,
        ))
        .saturating_add(companion_bytes(
            spec,
            worker,
            crate::artifacts::ArtifactRole::ExternalTensor,
        ))
}

/// The part of [`weight_bytes`] in per-layer table files: a `--ple` file, or a stored part
/// holding only the table.
fn table_bytes(spec: &ModelSpec, worker: Option<&Worker>) -> u64 {
    let managed = worker
        .and_then(|worker| worker._artifact.as_ref())
        .map(|artifact| artifact.companions())
        .unwrap_or_default();
    spec.companions
        .iter()
        .map(|companion| (companion.role, companion.path.as_path()))
        .chain(managed.into_iter().map(|(_, role, path)| (role, path)))
        .filter(|(role, path)| {
            *role == crate::artifacts::ArtifactRole::ExternalTensor
                || (*role == crate::artifacts::ArtifactRole::WeightShard
                    && crate::engines::split::is_table(path))
        })
        .map(|(_, path)| file_bytes(path))
        .fold(0u64, u64::saturating_add)
}

/// The memory plan a llama.cpp registration launches with: its resolved arguments, context
/// (trained when unset), slots and whether the runtime offloads to a GPU.
fn launch_plan(
    spec: &ModelSpec,
    args: &[String],
    options: &LaunchOptions,
    declared: &DeclaredContext,
) -> Plan {
    let context = options
        .context_tokens
        .map(u64::from)
        .or(declared.training_context_tokens)
        .unwrap_or(models::UNKNOWN_CONTEXT_TOKENS);
    let slots = options
        .parallel_slots
        .map_or(u64::from(spec.max_inflight), u64::from);
    let gpu = options.gpu_layers != Some(0)
        && bundle_gpu(spec.execution_profile.runtime_bundle()).unwrap_or(true);
    Plan::from_arguments(args, context, slots, gpu)
}

/// The automatic reservation for an existing llama.cpp registration, or `None` when the model
/// is not a readable GGUF.
pub(super) fn formula_reservation(spec: &ModelSpec, worker: Option<&Worker>) -> Option<(u64, u64)> {
    if !spec.execution_profile.adapter.llama_server() {
        return None;
    }
    let (template, options) = spec.execution_profile.resolved_arguments().ok()?;
    let options = options?;
    let read = read_shape(&spec.model_file)?;
    let companions = companion_launch(spec, worker, template.arguments(), Some(&options));
    let args = with_model_defaults(spec, template.arguments().to_vec(), &read, &companions);
    let (declared, shape) = read;
    let format = ModelFormat::Gguf {
        declared: declared.clone(),
        shape: Box::new(shape),
    };
    let projector = projector_bytes(spec, worker, template.arguments());
    let plan = launch_plan(spec, &args, &options, &declared);
    let (draft, adapter) = companion_reserve(worker, &companions, &plan);
    let model = weight_bytes(spec, worker).saturating_add(adapter);
    let legacy = models::legacy_resident_bytes(
        &format,
        model.saturating_add(projector),
        plan.context_tokens,
    );
    let table = table_bytes(spec, worker);
    let estimate = models::estimate_with(&format, model, projector, table, Some(&plan));
    estimate
        .breakdown
        .map(|_| (legacy, estimate.resident_bytes.saturating_add(draft)))
}

/// Replaces a reservation that earlier releases generated with the old formula, so existing
/// registrations get the corrected charge without an operator edit. Explicit values stay.
pub(super) fn refresh_reservation(mut spec: ModelSpec) -> ModelSpec {
    if spec.execution_profile.native_model_id().is_none()
        && let Some((legacy, corrected)) = formula_reservation(&spec, None)
        && spec.resident_bytes == legacy
        && corrected > 0
    {
        spec.resident_bytes = corrected;
    }
    spec
}

fn fit_key(bundle: &BundleSpec, model: &Path, args: &[String]) -> String {
    let metadata = std::fs::metadata(model).ok();
    let modified = metadata
        .as_ref()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|time| time.as_nanos());
    let entry = bundle
        .files
        .iter()
        .find(|file| file.path == bundle.entrypoint)
        .map(|file| file.sha256.as_str());
    let mut digest = Sha256::new();
    digest.update(
        serde_json::to_vec(&(
            "juiced-fit-params-v1",
            &bundle.root,
            entry,
            model,
            metadata.as_ref().map(std::fs::Metadata::len),
            modified,
            args,
        ))
        .unwrap_or_default(),
    );
    format!("{:x}", digest.finalize())
}

/// The bundle's `llama-fit-params` beside its `llama-server`, when the bundle records it as an
/// executable.
fn fit_executable(bundle: &BundleSpec) -> Option<(PathBuf, String)> {
    let directory = bundle.entrypoint.parent().unwrap_or(Path::new(""));
    let relative = directory.join(FIT_EXECUTABLE);
    bundle
        .files
        .iter()
        .find(|file| file.path == relative && file.role == FileRole::Executable)
        .map(|file| (bundle.root.join(&relative), file.sha256.clone()))
}

/// Runs the bundle's `llama-fit-params` with `args` and returns its standard output.
async fn run_fit_params(
    bundle: &BundleSpec,
    args: &[String],
    limit: Duration,
) -> Result<String, &'static str> {
    let (executable, sha256) = fit_executable(bundle).ok_or("fit_params_unavailable")?;
    let _permit = fit_gate()
        .acquire()
        .await
        .map_err(|_| "fit_params_unavailable")?;
    let verify = executable.clone();
    let verified = tokio::task::spawn_blocking(move || {
        crate::identity::file_digest(&verify, Instant::now() + FIT_TIMEOUT)
            .is_ok_and(|digest| digest == sha256)
    })
    .await
    .unwrap_or(false);
    if !verified {
        return Err("fit_params_changed");
    }
    let library_path = std::env::join_paths(
        bundle
            .library_directories
            .iter()
            .map(|directory| bundle.root.join(directory)),
    )
    .map_err(|_| "fit_params_path_encoding")?;
    let mut command = tokio::process::Command::new(&executable);
    crate::profiles::CapturedEnvironment::capture(None)
        .map_err(|_| "fit_params_environment")?
        .apply(&mut command);
    #[cfg(target_os = "linux")]
    command.env("LD_LIBRARY_PATH", library_path);
    #[cfg(target_os = "macos")]
    command.env("DYLD_LIBRARY_PATH", library_path);
    #[cfg(windows)]
    {
        let mut paths: Vec<_> = std::env::split_paths(&library_path).collect();
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        command.env(
            "PATH",
            std::env::join_paths(paths).map_err(|_| "fit_params_path_encoding")?,
        );
    }
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| "fit_params_spawn")?;
    let mut stdout = child.stdout.take().ok_or("fit_params_spawn")?;
    let read = async {
        use tokio::io::AsyncReadExt;
        let mut output = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let count = stdout.read(&mut buffer).await.ok()?;
            if count == 0 {
                break;
            }
            if output.len() + count > FIT_OUTPUT_LIMIT {
                return None;
            }
            output.extend_from_slice(&buffer[..count]);
        }
        child.wait().await.ok()?.success().then_some(output)
    };
    let output = tokio::time::timeout(limit, read)
        .await
        .map_err(|_| "fit_params_timeout")?
        .ok_or("fit_params_failed")?;
    Ok(String::from_utf8_lossy(&output).into_owned())
}

/// One device a llama.cpp build can offload to, as its `--list-devices` names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BackendDevice {
    pub name: String,
    pub description: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// Parses `--list-devices` output: `  CUDA0: NVIDIA GeForce RTX 5080 (15898 MiB, 13268 MiB free)`.
pub(crate) fn parse_device_list(output: &str) -> Vec<BackendDevice> {
    output
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.trim().split_once(": ")?;
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None;
            }
            let (description, memory) = rest.rsplit_once(" (")?;
            let (total, free) = memory.strip_suffix(" MiB free)")?.split_once(" MiB, ")?;
            let mib = |value: &str| value.trim().parse::<u64>().ok()?.checked_mul(1024 * 1024);
            Some(BackendDevice {
                name: name.to_owned(),
                description: description.trim().to_owned(),
                total_bytes: mib(total)?,
                free_bytes: mib(free)?,
            })
        })
        .take(64)
        .collect()
}

type DeviceCache = Mutex<HashMap<PathBuf, (Instant, Vec<BackendDevice>)>>;

fn device_cache() -> &'static DeviceCache {
    static CACHE: OnceLock<DeviceCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The devices the bundle's llama.cpp build sees, with the memory free on each, cached briefly
/// because every call starts the engine's tool.
pub(crate) async fn backend_devices(
    bundle: &BundleSpec,
) -> Result<Vec<BackendDevice>, &'static str> {
    const FRESH: Duration = Duration::from_secs(10);
    if let Some((at, devices)) = device_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&bundle.root).cloned())
        && at.elapsed() < FRESH
    {
        return Ok(devices);
    }
    let devices = parse_device_list(
        &run_fit_params(bundle, &["--list-devices".to_owned()], FIT_TIMEOUT).await?,
    );
    if let Ok(mut cache) = device_cache().lock() {
        cache.insert(bundle.root.clone(), (Instant::now(), devices.clone()));
    }
    Ok(devices)
}

fn path_text(path: &Path) -> Result<&str, &'static str> {
    path.to_str().ok_or("fit_params_path_encoding")
}

/// Runs the runtime's own `llama-fit-params` for the planned launch without loading weights.
pub(super) async fn fit_probe(
    bundle: &BundleSpec,
    model: &ProbeModel,
    launch_args: &[String],
) -> Result<Vec<FitDevice>, &'static str> {
    fit_executable(bundle).ok_or("fit_params_unavailable")?;
    let key = fit_key(
        bundle,
        &model.stored,
        &memory::fit_arguments(launch_args, path_text(&model.stored)?),
    );
    let args = memory::fit_arguments(launch_args, path_text(&model.opened)?);
    if let Some(devices) = fit_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
    {
        return Ok(devices.clone());
    }
    let output = run_fit_params(bundle, &args, FIT_TIMEOUT).await?;
    let devices = memory::parse_fit_print(&output).ok_or("fit_params_failed")?;
    let mut cache = fit_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if cache.len() >= FIT_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, devices.clone());
    Ok(devices)
}

/// A placement depends on the memory free when it is measured, so views reuse it only briefly
/// and a start never does.
const PLACEMENT_TTL: Duration = Duration::from_secs(30);

type PlacementCache = Mutex<HashMap<String, (Instant, memory::FitPlacement)>>;

fn placement_cache() -> &'static PlacementCache {
    static CACHE: OnceLock<PlacementCache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Asks the runtime's `llama-fit-params` where the planned launch's weights fit in the memory
/// free now.
pub(super) async fn placement_probe(
    bundle: &BundleSpec,
    model: &ProbeModel,
    launch_args: &[String],
    companion_bytes: u64,
    spare_mib: u64,
) -> Result<memory::FitPlacement, &'static str> {
    fit_executable(bundle).ok_or("fit_params_unavailable")?;
    let key = fit_key(
        bundle,
        &model.stored,
        &memory::placement_arguments(
            launch_args,
            path_text(&model.stored)?,
            companion_bytes,
            spare_mib,
        ),
    );
    let args = memory::placement_arguments(
        launch_args,
        path_text(&model.opened)?,
        companion_bytes,
        spare_mib,
    );
    if !model.measure_again
        && let Some((stored, placement)) = placement_cache()
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
        && stored.elapsed() < PLACEMENT_TTL
    {
        return Ok(placement.clone());
    }
    let limit = if model.measure_again {
        START_FIT_TIMEOUT
    } else {
        FIT_TIMEOUT
    };
    let output = run_fit_params(bundle, &args, limit).await?;
    let placement = memory::parse_fit_placement(&output).ok_or("fit_params_failed")?;
    let mut cache = placement_cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    cache.retain(|_, (stored, _)| stored.elapsed() < PLACEMENT_TTL);
    if cache.len() >= FIT_CACHE_ENTRIES {
        cache.clear();
    }
    cache.insert(key, (Instant::now(), placement.clone()));
    Ok(placement)
}

/// Whether the launch's physical batch is Juiced's GPU default rather than one the operator or
/// Tune chose, so placement may lower it.
fn juiced_batch(spec: &ModelSpec, template: &[String], args: &[String]) -> bool {
    let set =
        |args: &[String]| memory::has_flag(args, "--ubatch-size") || memory::has_flag(args, "-ub");
    !set(template) && !set(spec.current_tuning()) && set(args)
}

/// The placement for the planned launch. Juiced's larger GPU batch needs about 1.6 GiB more
/// working memory, and an MTP draft context more again. When experts sit in system memory
/// anyway the larger batch moves them to the GPU less often per prompt token, so it stays
/// unless llama.cpp's 512 keeps the whole model on the GPU or keeps clearly more of it there.
///
/// A dense layer in system memory slows every token, so a dense model that leaves less than the
/// usual margin still keeps all its layers on the GPU.
pub(super) async fn fitted_placement(
    bundle: &BundleSpec,
    model: &ProbeModel,
    launch_args: &[String],
    companion_bytes: u64,
    layers: Option<u64>,
    smaller_batch_bytes: Option<u64>,
) -> Result<memory::FitPlacement, &'static str> {
    let placement = placement_probe(
        bundle,
        model,
        launch_args,
        companion_bytes,
        memory::FIT_TARGET_MIB,
    )
    .await?;
    if !placement.fits(layers) && placement.overrides.is_empty() {
        let tight =
            placement_probe(bundle, model, launch_args, companion_bytes, TIGHT_FIT_MIB).await?;
        if tight.fits(layers) {
            return Ok(tight);
        }
    }
    let Some(smaller_bytes) = smaller_batch_bytes.filter(|_| !placement.fits(layers)) else {
        return Ok(placement);
    };
    let mut smaller = crate::launch_provenance::without(launch_args, &["-ub", "--ubatch-size"]);
    smaller.extend(["--ubatch-size".to_owned(), ENGINE_UBATCH.to_string()]);
    let mut lowered = placement_probe(
        bundle,
        model,
        &smaller,
        smaller_bytes,
        memory::FIT_TARGET_MIB,
    )
    .await?;
    if keeps_larger_batch(&placement, &lowered, layers) {
        return Ok(placement);
    }
    lowered.ubatch = Some(ENGINE_UBATCH);
    Ok(lowered)
}

/// Why the computed placement does not apply, or the inputs `llama-fit-params` needs.
pub(super) enum PlacementPlan {
    Skip(Placement),
    Probe {
        args: Vec<String>,
        layers: Option<u64>,
        companion_bytes: u64,
        /// The margin at llama.cpp's own batch, when Juiced's larger batch may be lowered.
        smaller_batch_bytes: Option<u64>,
    },
}

/// Decides whether a launch needs a computed placement. Only llama.cpp's own builds ship
/// `llama-fit-params`; ik_llama.cpp's `--fit` places the layers while it loads.
pub(super) fn placement_plan(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    read: &(DeclaredContext, ModelShape),
    gpu: bool,
) -> PlacementPlan {
    use crate::launch_provenance::Source;
    let skip = PlacementPlan::Skip(Placement::NotApplicable);
    let profile = &spec.execution_profile;
    if !profile.adapter.llama_server()
        || profile.native_model_id().is_some()
        || !spec.juiced_defaults
        || !gpu
    {
        return skip;
    }
    let Ok((template, options)) = profile.resolved_arguments() else {
        return skip;
    };
    if options.as_ref().and_then(|options| options.gpu_layers) == Some(0) {
        return skip;
    }
    let saved = crate::launch_provenance::template(
        profile.adapter,
        template.arguments(),
        spec.launch_origin
            .as_ref()
            .map(|origin| origin.arguments.as_slice()),
        crate::launch_provenance::Facts::default(),
    );
    let all_layers = |value: Option<&str>| {
        value
            .and_then(|value| value.parse::<u64>().ok())
            .zip(read.1.engine_layers())
            .is_some_and(|(value, layers)| value >= layers)
    };
    for flag in memory::PLACEMENT_FLAGS {
        if let Some(argument) = saved.find(flag)
            && argument.source == Source::Operator
            && !(spec.launch_origin.is_none()
                && memory::has_flag(std::slice::from_ref(&argument.flag), "-ngl")
                && all_layers(argument.value.as_deref()))
        {
            return PlacementPlan::Skip(Placement::Kept {
                source: Source::Operator,
                reason: format!(
                    "You set {} for this model, so Juiced keeps your placement.",
                    argument.flag
                ),
            });
        }
    }
    let companions = companion_launch(spec, worker, template.arguments(), options.as_ref());
    let defaults = memory::LlamaDefaults::for_model(
        &read.1,
        read.0.architecture.as_deref(),
        recipe_backend(spec),
    )
    .on_gpu(runs_on_gpu(spec))
    .with_drafter(companions.draft_kind)
    .with_tuned(spec.current_tuning());
    for entry in defaults.entries() {
        let flag = entry.flag.as_str();
        if PLACEMENT_FLAGS_BUT_OVERRIDES.contains(&flag) {
            let source: Source = entry.source.into();
            return PlacementPlan::Skip(Placement::Kept {
                source,
                reason: format!(
                    "{} sets {} for this model, so Juiced keeps that placement.",
                    match source {
                        Source::Tune => "Tune",
                        _ => "The measured recipe",
                    },
                    entry.flag
                ),
            });
        }
    }
    if profile.adapter == crate::config::Provider::IkLlamaCpp {
        if memory::has_flag(template.arguments(), "--fit")
            || memory::has_flag(spec.current_tuning(), "-ot")
        {
            return skip;
        }
        let projector = projector_bytes(spec, worker, template.arguments());
        return PlacementPlan::Skip(Placement::Engine {
            margin_mib: memory::FIT_TARGET_MIB.saturating_add(projector.div_ceil(1024 * 1024)),
            reason: "ik_llama.cpp keeps what does not fit in the free GPU memory in system memory."
                .into(),
        });
    }
    let args = with_model_defaults(spec, template.arguments().to_vec(), read, &companions);
    let plan = launch_plan(spec, &args, &options.unwrap_or_default(), &read.0);
    let margin =
        |plan: &Plan| placement_margin(spec, worker, &companions, template.arguments(), plan, read);
    PlacementPlan::Probe {
        companion_bytes: margin(&plan),
        smaller_batch_bytes: juiced_batch(spec, template.arguments(), &args)
            .then(|| margin(&engine_batch(&plan))),
        args,
        layers: read.1.engine_layers(),
    }
}

/// What the launch's companions hold beside the model's layers, which `llama-fit-params`
/// does not see: the drafter, the adapter and, unless image input is off, the projector.
fn companion_margin(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    companions: &crate::companions::Launch,
    saved: &[String],
    plan: &Plan,
) -> u64 {
    let (draft, adapter) = companion_reserve(worker, companions, plan);
    draft
        .saturating_add(adapter)
        .saturating_add(projector_bytes(spec, worker, saved))
}

/// The margin `llama-fit-params` leaves beyond the model: the companions plus the draft context
/// of an MTP head built into the model file, which the tool does not size either.
fn placement_margin(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    companions: &crate::companions::Launch,
    saved: &[String],
    plan: &Plan,
    read: &(DeclaredContext, ModelShape),
) -> u64 {
    let separate_drafter = companions
        .appended
        .iter()
        .any(|appended| appended.flag.starts_with("-md"));
    let built_in_draft = if separate_drafter {
        0
    } else {
        memory::llama(&read.1, read.0.architecture.as_deref(), 0, 0, 0, plan)
            .map_or(0, |breakdown| breakdown.draft_bytes)
    };
    companion_margin(spec, worker, companions, saved, plan).saturating_add(built_in_draft)
}

const ENGINE_UBATCH: u32 = 512;
/// The spare GPU memory a dense model needs to keep every layer there.
const TIGHT_FIT_MIB: u64 = 256;

fn engine_batch(plan: &Plan) -> Plan {
    let mut smaller = plan.clone();
    smaller.ubatch = u64::from(ENGINE_UBATCH);
    smaller
}

/// Expert layers Juiced's larger batch may push to system memory beyond what llama.cpp's 512
/// would. On a 16 GB RTX 5080, two more layers cost one chat 4% for 2.4 times faster prompts;
/// five more (four slots with MTP) cut chat from 42 to 18 tok/s.
const BATCH_LAYER_ALLOWANCE: usize = 2;

fn keeps_larger_batch(
    larger: &memory::FitPlacement,
    smaller: &memory::FitPlacement,
    layers: Option<u64>,
) -> bool {
    if smaller.fits(layers) {
        return false;
    }
    if larger.overrides.is_empty() && smaller.overrides.is_empty() {
        return larger.gpu_layers >= smaller.gpu_layers;
    }
    larger.overrides.len() <= smaller.overrides.len() + BATCH_LAYER_ALLOWANCE
}

/// Recipe and Tune tensor overrides (such as keeping a per-layer table on the CPU) combine with
/// a computed placement; their layer counts and expert offloads replace it.
const PLACEMENT_FLAGS_BUT_OVERRIDES: &[&str] = &[
    "-ngl",
    "--gpu-layers",
    "--n-gpu-layers",
    "-ts",
    "--tensor-split",
    "-ncmoe",
    "--n-cpu-moe",
    "-cmoe",
    "--cpu-moe",
];

/// Turns `llama-fit-params`' answer into the placement the launch uses.
pub(super) fn placement_outcome(
    probe: Result<memory::FitPlacement, &'static str>,
    layers: Option<u64>,
) -> Placement {
    match probe {
        Ok(placement) if placement.fits(layers) => Placement::Fits {
            reason: "llama-fit-params found room for every layer on the GPU.".into(),
        },
        Ok(placement) => {
            let rest = if placement.overrides.is_empty() {
                "the rest run"
            } else {
                "the rest of the experts run"
            };
            let placed = layers.map_or("what fits".to_owned(), |layers| {
                format!("{} of {} layers", placement.gpu_layers.max(0), layers + 1)
            });
            let reason = format!(
                "llama-fit-params placed {placed} on the GPU with the memory free now; {rest} from system memory."
            );
            Placement::Applied { placement, reason }
        }
        Err(code) => Placement::Unavailable {
            code: code.to_owned(),
            reason: match code {
                "fit_params_unavailable" => "This engine build has no llama-fit-params, so the model starts with every layer on the GPU as before.",
                _ => "llama-fit-params did not report a placement, so the model starts with every layer on the GPU as before.",
            }
            .into(),
        },
    }
}

/// Plans engines that size their GPU use from saved arguments again for the memory free now.
pub(super) async fn refit(spec: &mut ModelSpec, worker: &Worker) {
    use crate::config::Provider;
    let adapter = spec.execution_profile.adapter;
    if !matches!(adapter, Provider::KTransformers | Provider::MistralRs) {
        return;
    }
    let Some(free) = crate::memory_use::nvidia_free().await else {
        return;
    };
    if adapter == Provider::KTransformers {
        crate::ktransformers::refit(spec, free.largest_gpu);
    } else if spec.juiced_defaults {
        let model_bytes = weight_bytes(spec, Some(worker)).saturating_add(projector_bytes(
            spec,
            Some(worker),
            &spec.execution_profile.args,
        ));
        crate::mistralrs::refit(spec, model_bytes, free.all_gpus);
    }
}

/// The placement a launch of `spec` uses now.
pub(super) async fn weight_placement(
    spec: &ModelSpec,
    worker: Option<&Worker>,
    starting: bool,
) -> Placement {
    let model_file = spec.model_file.clone();
    let Some(read) = tokio::task::spawn_blocking(move || read_shape(&model_file))
        .await
        .ok()
        .flatten()
    else {
        return Placement::NotApplicable;
    };
    let bundle = spec.execution_profile.runtime_bundle();
    let gpu = bundle_gpu(bundle).unwrap_or(false);
    match (placement_plan(spec, worker, &read, gpu), bundle) {
        (PlacementPlan::Skip(placement), _) => placement,
        (PlacementPlan::Probe { .. }, None) => Placement::NotApplicable,
        (
            PlacementPlan::Probe {
                args,
                layers,
                companion_bytes,
                smaller_batch_bytes,
            },
            Some(bundle),
        ) => placement_outcome(
            match ProbeModel::of(spec, worker) {
                Ok(mut model) => {
                    model.measure_again = starting;
                    fitted_placement(
                        bundle,
                        &model,
                        &with_member_paths(spec, worker, &args),
                        companion_bytes,
                        layers,
                        smaller_batch_bytes,
                    )
                    .await
                }
                Err(code) => Err(code),
            },
            layers,
        ),
    }
}

impl Manager {
    /// Budget left for a new model's automatic context: the resident budget minus what models
    /// kept loaded (Hot) already reserve.
    pub(super) fn auto_fit_share(&self, exclude: &str) -> u64 {
        let hot: u64 = self
            .workers
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .filter(|worker| worker.spec.id != exclude)
            .filter(|worker| {
                worker
                    .observation
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .as_ref()
                    .is_some_and(|view| view.policy == Policy::Hot)
            })
            .map(|worker| worker.spec.resident_bytes)
            .fold(0u64, u64::saturating_add);
        self.budget.limit().saturating_sub(hot)
    }

    /// Budget capacity, and what is free for this worker, counting its own reservation as free
    /// while it is loaded.
    pub(super) fn budget_for(&self, worker: &Worker) -> (u64, u64, bool) {
        let loaded = worker
            .observation
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .is_some_and(|view| view.loaded || view.state == "loading");
        if let Some(snapshot) = self.admission.memory_snapshot() {
            let own = if loaded {
                worker
                    .spec
                    .resource_profile
                    .as_ref()
                    .map_or(0, |profile| profile.resident_bytes)
            } else {
                0
            };
            let capacity = snapshot.capacity_bytes.unwrap_or(0);
            let available = capacity
                .saturating_sub(snapshot.reserved_bytes)
                .saturating_sub(snapshot.essential_headroom_bytes)
                .saturating_add(own);
            return (capacity, available, loaded);
        }
        let used = self.budget.used.load(Ordering::Acquire);
        let own = if loaded {
            worker.spec.resident_bytes
        } else {
            0
        };
        (
            self.budget.limit(),
            self.budget.limit().saturating_sub(used.saturating_sub(own)),
            loaded,
        )
    }

    /// The devices the model's llama.cpp build can offload to, for choosing where it runs.
    pub async fn model_devices(&self, id: &str) -> Result<Value, ApiError> {
        let worker = self.worker(id)?;
        self.ensure_registered(&worker)?;
        let spec = &worker.spec;
        let listed = match spec.execution_profile.runtime_bundle() {
            Some(bundle) if spec.execution_profile.adapter.llama_server() => {
                backend_devices(bundle).await
            }
            _ => Err("devices_unsupported"),
        };
        Ok(match listed {
            Ok(devices) => json!({"schema_version": 1, "model": id, "devices": devices}),
            Err(code) => {
                json!({"schema_version": 1, "model": id, "devices": [], "unavailable": code})
            }
        })
    }

    pub async fn model_fit(&self, id: &str, query: FitQuery) -> Result<Value, ApiError> {
        let worker = self.worker(id)?;
        let (revision, running_placement) = {
            let state = worker.state.lock().await;
            (
                state.revision,
                state
                    .running
                    .as_ref()
                    .map(|run| run.plan.weight_placement().clone()),
            )
        };
        self.ensure_registered(&worker)?;
        let spec = &worker.spec;
        let invalid = |code: &'static str, message: &str| {
            ApiError::new(StatusCode::BAD_REQUEST, code, message.to_owned())
        };
        let (budget_bytes, available_bytes, loaded) = self.budget_for(&worker);
        if !spec.execution_profile.adapter.llama_server() {
            if query.is_draft() {
                return Err(invalid(
                    "fit_options_unsupported",
                    "Context, GPU layers, KV cache type and slots apply only to llama.cpp models.",
                ));
            }
            let total = spec.resident_bytes;
            return Ok(json!({
                "schema_version": 1, "model": id, "revision": revision, "source": "reservation",
                "breakdown": {"weights_bytes": total, "context_bytes": 0, "compute_bytes": 0, "projector_bytes": 0, "draft_bytes": 0, "other_bytes": 0},
                "total_bytes": total, "reservation_bytes": spec.resident_bytes,
                "budget_bytes": budget_bytes, "available_bytes": available_bytes, "loaded": loaded,
                "fits": total <= available_bytes, "largest_context_that_fits": null, "trained_context": null,
                "plan": null, "devices": [], "draft": false,
                "warnings": ["Only llama.cpp models have a per-setting memory layout; this is the saved reservation."],
            }));
        }
        let (template, saved) = spec
            .execution_profile
            .resolved_arguments()
            .map_err(|error| ApiError::new(StatusCode::CONFLICT, error.code, error.message))?;
        let saved = saved.unwrap_or_default();
        let draft = LaunchOptions {
            context_tokens: query.context_tokens.or(saved.context_tokens),
            gpu_layers: query.gpu_layers.or(saved.gpu_layers),
            parallel_slots: query.parallel_slots.or(saved.parallel_slots),
            devices: match query.devices.as_deref() {
                Some("") => None,
                Some(devices) => Some(devices.to_owned()),
                None => saved.devices.clone(),
            },
            ..saved
        };
        let resolved = draft
            .resolve(template.arguments())
            .map_err(|error| invalid(error.code, &error.message))?;
        let mut args = resolved.args;
        if let Some(kind) = &query.kv_cache_type {
            let kind = CacheType::parse(kind).ok_or_else(|| {
                invalid(
                    "invalid_kv_cache_type",
                    "KV cache type must be f32, f16, bf16, q8_0, q4_0, q4_1, q5_0, q5_1 or iq4_nl.",
                )
            })?;
            args = without_flags(&args, &["-ctk", "--cache-type-k", "-ctv", "--cache-type-v"]);
            args.extend([
                "--cache-type-k".into(),
                kind.name().into(),
                "--cache-type-v".into(),
                kind.name().into(),
            ]);
        }
        let model_file = spec.model_file.clone();
        let read = tokio::task::spawn_blocking(move || read_shape(&model_file))
            .await
            .ok()
            .flatten()
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::CONFLICT,
                    "model_metadata_unavailable",
                    "The model file is not a readable GGUF, so no memory layout is available.",
                )
            })?;
        let companions = companion_launch(spec, Some(&worker), &args, Some(&resolved.applied));
        let projector = projector_bytes(spec, Some(&worker), &args);
        let mut args = with_model_defaults(spec, args, &read, &companions);
        let gpu = resolved.applied.gpu_layers != Some(0)
            && bundle_gpu(spec.execution_profile.runtime_bundle()).unwrap_or(false);
        let draft_plan = launch_plan(spec, &args, &resolved.applied, &read.0);
        let margin =
            |plan: &Plan| placement_margin(spec, Some(&worker), &companions, &args, plan, &read);
        let (margin, engine_margin) = (margin(&draft_plan), margin(&engine_batch(&draft_plan)));
        let model = ProbeModel::of(spec, Some(&worker));
        let placement = match (
            placement_plan(spec, Some(&worker), &read, gpu),
            spec.execution_profile.runtime_bundle(),
        ) {
            _ if query.gpu_layers.is_some() => Placement::NotApplicable,
            (PlacementPlan::Probe { .. }, _) if running_placement.is_some() => {
                match running_placement {
                    Some(placement) if !query.is_draft() => placement,
                    _ => Placement::Unavailable {
                        code: "model_running".into(),
                        reason: "The running model holds the memory these settings would use, so Juiced places the layers when the model restarts.".into(),
                    },
                }
            }
            (PlacementPlan::Skip(placement), _) => placement,
            (
                PlacementPlan::Probe {
                    layers,
                    smaller_batch_bytes,
                    ..
                },
                Some(bundle),
            ) => placement_outcome(
                match &model {
                    Ok(model) => {
                        fitted_placement(
                            bundle,
                            model,
                            &with_member_paths(spec, Some(&worker), &args),
                            margin,
                            layers,
                            smaller_batch_bytes.map(|_| engine_margin),
                        )
                        .await
                    }
                    Err(code) => Err(*code),
                },
                layers,
            ),
            (PlacementPlan::Probe { .. }, None) => Placement::NotApplicable,
        };
        placement.apply(
            &mut args,
            &mut crate::launch_provenance::Provenance::default(),
        );
        let (declared, shape) = read;
        let table = table_bytes(spec, Some(&worker));
        let plan = launch_plan(spec, &args, &resolved.applied, &declared);
        let (_, adapter) = companion_reserve(Some(&worker), &companions, &plan);
        let model_bytes = weight_bytes(spec, Some(&worker)).saturating_add(adapter);
        let architecture = declared.architecture.as_deref();
        let formula = |plan: &Plan| {
            let (draft, _) = companion_reserve(Some(&worker), &companions, plan);
            let mut breakdown =
                memory::llama(&shape, architecture, model_bytes, projector, table, plan).unwrap_or(
                    Breakdown {
                        weights_bytes: model_bytes,
                        context_bytes: model_bytes / 4,
                        compute_bytes: models::WORKSPACE_ALLOWANCE_BYTES,
                        projector_bytes: projector,
                        ..Breakdown::default()
                    },
                );
            breakdown.draft_bytes = breakdown.draft_bytes.saturating_add(draft);
            breakdown
        };
        let estimate = formula(&plan);
        let mut warnings = Vec::new();
        let (breakdown, source, devices) = match spec.execution_profile.runtime_bundle() {
            Some(bundle) => match match &model {
                Ok(model) => {
                    fit_probe(
                        bundle,
                        model,
                        &with_member_paths(spec, Some(&worker), &args),
                    )
                    .await
                }
                Err(code) => Err(*code),
            } {
                Ok(devices) => (
                    memory::with_fit(&estimate, &devices),
                    "llama-fit-params",
                    devices,
                ),
                Err(code) => {
                    warnings.push(json!({"code": code, "message": "The runtime's llama-fit-params did not report a layout; the metadata estimate applies."}));
                    (estimate, "estimate", Vec::new())
                }
            },
            None => (estimate, "estimate", Vec::new()),
        };
        let total_bytes = breakdown.total();
        let offset = i128::from(total_bytes) - i128::from(estimate.total());
        let trained = declared.training_context_tokens;
        let total_at = |context: u64| {
            let mut at = plan.clone();
            at.context_tokens = context;
            u64::try_from(i128::from(formula(&at).total()) + offset).ok()
        };
        let streams = plan.streams();
        let largest = memory::auto_context(
            trained.map(|trained| trained.saturating_mul(streams)),
            available_bytes,
            total_at,
        );
        let mut largest = total_at(largest)
            .is_some_and(|total| total <= available_bytes)
            .then_some(largest);
        if let (Some(bundle), Ok(model), "llama-fit-params", Some(estimated)) = (
            spec.execution_profile.runtime_bundle(),
            &model,
            source,
            largest,
        ) {
            let args = without_flags(
                &with_member_paths(spec, Some(&worker), &args),
                &["-c", "--ctx-size"],
            );
            let current = (plan.context_tokens, total_bytes);
            let fallback = (total_bytes <= available_bytes).then_some(plan.context_tokens);
            let (mut known, mut candidate) = (current, Some(estimated));
            for _ in 0..ADVICE_PROBES {
                let Some(context) = candidate.filter(|context| Some(*context) > fallback) else {
                    candidate = None;
                    break;
                };
                let mut at = plan.clone();
                at.context_tokens = context;
                let mut args = args.clone();
                args.extend(["--ctx-size".into(), context.to_string()]);
                // The formula stands when the engine can't measure.
                let Ok(devices) = fit_probe(bundle, model, &args).await else {
                    break;
                };
                let total = memory::with_fit(&formula(&at), &devices).total();
                if total <= available_bytes {
                    break;
                }
                candidate = narrower_context(known, (context, total), available_bytes);
                known = (context, total);
            }
            largest = candidate.or(fallback);
        }
        let largest_slots = (!plan.kv_unified).then(|| {
            let per_request = plan.context_per_stream();
            let fits = |slots: u64| {
                let mut at = plan.clone();
                at.slots = slots;
                at.context_tokens = per_request.saturating_mul(slots);
                u64::try_from(i128::from(formula(&at).total()) + offset)
                    .is_ok_and(|total| total <= available_bytes)
            };
            (1..=MAX_FIT_SLOTS)
                .take_while(|slots| fits(*slots))
                .last()
                .unwrap_or(0)
        });
        if trained.is_some_and(|trained| plan.context_tokens / streams > trained) {
            warnings.push(json!({"code": "context_exceeds_trained", "message": "Each request's context is longer than the model was trained for."}));
        }
        if plan.mtp && !memory::has_mtp_head(&shape) && companions.draft_kind.is_none() {
            warnings.push(json!({"code": "mtp_head_missing", "message": "--spec-type draft-mtp is set but the GGUF has no MTP head."}));
        }
        if !matches!(
            plan.cache_type_v,
            CacheType::F16 | CacheType::F32 | CacheType::Bf16
        ) && plan.flash_attention == Some(false)
        {
            warnings.push(json!({"code": "quantized_v_requires_flash_attention", "message": "A quantized V cache needs flash attention."}));
        }
        if !query.is_draft() && spec.resident_bytes != total_bytes {
            warnings.push(json!({"code": "reservation_differs", "message": "The saved reservation differs from this layout; saving the settings updates it.", "reservation_bytes": spec.resident_bytes}));
        }
        Ok(json!({
            "schema_version": 1, "model": id, "revision": revision, "source": source,
            "breakdown": breakdown, "total_bytes": total_bytes, "reservation_bytes": spec.resident_bytes,
            "budget_bytes": budget_bytes, "available_bytes": available_bytes, "loaded": loaded,
            "fits": total_bytes <= available_bytes, "largest_context_that_fits": largest,
            "largest_slots_that_fit": largest_slots,
            "trained_context": trained, "plan": plan, "devices": devices, "draft": query.is_draft(),
            "placement": placement, "warnings": warnings,
        }))
    }
}

const ADVICE_PROBES: usize = 3;

/// The next context to measure after `missed` came out above `available`, on the line through
/// it and another measured point.
fn narrower_context(known: (u64, u64), missed: (u64, u64), available: u64) -> Option<u64> {
    const STEP: u64 = 1024;
    let run = missed.0.abs_diff(known.0);
    let rise = missed.1.abs_diff(known.1);
    let excess = missed.1.checked_sub(available)?;
    if run == 0 || rise == 0 {
        return None;
    }
    let back = (u128::from(excess) * u128::from(run)).div_ceil(u128::from(rise));
    let next = missed.0.checked_sub(u64::try_from(back).ok()?)? / STEP * STEP;
    (memory::MINIMUM_AUTO_CONTEXT..missed.0)
        .contains(&next)
        .then_some(next)
}

fn without_flags(args: &[String], flags: &[&str]) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut position = 0;
    while position < args.len() {
        let (flag, inline) = args[position]
            .split_once('=')
            .map_or((args[position].as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        if flags.contains(&flag) {
            position += if inline.is_some() { 1 } else { 2 };
        } else {
            kept.push(args[position].clone());
            position += 1;
        }
    }
    kept
}

/// One launch setting as saved, as passed to the running engine, and as the engine reports it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Settings {
    context: Option<u64>,
    gpu_layers: Option<u64>,
    slots: Option<u64>,
    threads: Option<u64>,
    kv_cache_type: Option<String>,
    flash_attention: Option<String>,
    mtp: Option<bool>,
    thinking: Option<String>,
}

fn flag_value<'a>(args: &'a [String], flags: &[&str]) -> Option<&'a str> {
    let mut found = None;
    let mut position = 0;
    while position < args.len() {
        let (flag, inline) = args[position]
            .split_once('=')
            .map_or((args[position].as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        if flags.contains(&flag) {
            found = inline.or_else(|| args.get(position + 1).map(String::as_str));
            position += if inline.is_some() { 1 } else { 2 };
        } else {
            position += 1;
        }
    }
    found
}

impl Settings {
    fn read(args: &[String], options: Option<&LaunchOptions>) -> Self {
        let key = flag_value(args, &["-ctk", "--cache-type-k"]);
        let value = flag_value(args, &["-ctv", "--cache-type-v"]);
        let kv_cache_type = match (key, value) {
            (None, None) => None,
            (key, value) if key == value => key.map(str::to_owned),
            (key, value) => Some(format!(
                "{}/{}",
                key.unwrap_or("f16"),
                value.unwrap_or("f16")
            )),
        };
        let kwargs = flag_value(args, &["--chat-template-kwargs"])
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let thinking = flag_value(args, &["-rea", "--reasoning"])
            .map(str::to_owned)
            .or_else(|| {
                (flag_value(args, &["--reasoning-budget"]) == Some("0")).then(|| "off".to_owned())
            })
            .or_else(|| {
                kwargs
                    .as_ref()
                    .and_then(|kwargs| kwargs.get("enable_thinking"))
                    .and_then(Value::as_bool)
                    .map(|enabled| if enabled { "on" } else { "off" }.to_owned())
            });
        Self {
            context: options
                .and_then(|options| options.context_tokens)
                .map(u64::from),
            gpu_layers: options
                .and_then(|options| options.gpu_layers)
                .map(u64::from),
            slots: options
                .and_then(|options| options.parallel_slots)
                .map(u64::from),
            threads: options.and_then(|options| options.threads).map(u64::from),
            kv_cache_type,
            flash_attention: flag_value(args, &["-fa", "--flash-attn"]).map(str::to_owned),
            mtp: flag_value(args, &["--spec-type"]).map(|kind| kind == "draft-mtp"),
            thinking,
        }
    }
}

struct Automatic {
    blocks: Option<u64>,
    mtp_head: bool,
    context: Option<u64>,
}

fn field(
    saved: Option<Value>,
    launched: Option<Option<Value>>,
    reported: Option<Value>,
    engine_default: Value,
    automatic: bool,
    model_default: bool,
) -> Value {
    let restart_needed = launched.as_ref().is_some_and(|launched| *launched != saved);
    let (effective, source) = if let Some(reported) = &reported {
        (reported.clone(), "reported")
    } else {
        let current = match &launched {
            Some(launched) => launched.clone(),
            None => saved.clone(),
        };
        match current {
            None => (engine_default, "engine"),
            Some(value) if model_default => (value, "model"),
            Some(value) if automatic => (value, "auto"),
            Some(value) => (value, "saved"),
        }
    };
    json!({
        "saved": saved,
        "launched": launched.flatten(),
        "effective": effective,
        "source": source,
        "restart_needed": restart_needed,
    })
}

fn settings_fields(
    saved: &Settings,
    launched: Option<&Settings>,
    reported: (Option<u64>, Option<u64>),
    automatic: &Automatic,
) -> Value {
    let number = |value: Option<u64>| value.map(Value::from);
    let text = |value: &Option<String>| value.clone().map(Value::from);
    let current = launched.unwrap_or(saved);
    json!({
        "context": field(
            number(saved.context), launched.map(|l| number(l.context)), number(reported.0),
            json!("trained"),
            automatic.context.is_some() && current.context == automatic.context, false,
        ),
        "gpu_layers": field(
            number(saved.gpu_layers), launched.map(|l| number(l.gpu_layers)), None, json!("auto"),
            current.gpu_layers.is_some_and(|layers| layers >= 999 || automatic.blocks.is_some_and(|blocks| layers >= blocks)), false,
        ),
        "slots": field(
            number(saved.slots), launched.map(|l| number(l.slots)), number(reported.1), json!("auto"),
            current.slots == Some(1), false,
        ),
        "threads": field(
            number(saved.threads), launched.map(|l| number(l.threads)), None, json!("auto"), false, false,
        ),
        "kv_cache_type": field(
            text(&saved.kv_cache_type), launched.map(|l| text(&l.kv_cache_type)), None, json!("f16"), false, false,
        ),
        "flash_attention": field(
            text(&saved.flash_attention), launched.map(|l| text(&l.flash_attention)), None, json!("auto"), false, false,
        ),
        "mtp": field(
            saved.mtp.map(Value::from), launched.map(|l| l.mtp.map(Value::from)), None, json!(false),
            false, current.mtp == Some(true) && automatic.mtp_head,
        ),
        "thinking": field(
            text(&saved.thinking), launched.map(|l| text(&l.thinking)), None, json!("auto"), false, false,
        ),
    })
}

/// What Juiced's model defaults add to this model's launch, where each comes from, and the sampler
/// a request gets when neither it nor the saved settings choose one.
fn defaults_view(
    spec: &ModelSpec,
    saved: &[String],
    planned: &[String],
    (declared, shape): &(DeclaredContext, ModelShape),
    companions: &crate::companions::Launch,
    build: Option<&str>,
) -> Value {
    let native = spec.execution_profile.native_model_id().is_some();
    let defaults = memory::LlamaDefaults::for_model(
        shape,
        declared.architecture.as_deref(),
        recipe_backend(spec),
    )
    .on_gpu(runs_on_gpu(spec))
    .with_drafter(companions.draft_kind)
    .with_tuned(spec.current_tuning());
    let mut seen: Vec<String> = Vec::new();
    let entries: Vec<Value> = defaults
        .entries()
        .into_iter()
        .map(|entry| {
            let state = if memory::has_flag(saved, &entry.flag) {
                "overridden"
            } else if seen.iter().any(|flag| memory::has_flag(std::slice::from_ref(flag), &entry.flag)) {
                "shadowed"
            } else if spec.juiced_defaults && !native {
                "applied"
            } else {
                "off"
            };
            seen.push(entry.flag.clone());
            json!({"flag": entry.flag, "value": entry.value, "source": entry.source, "reason": entry.reason, "evidence": entry.evidence, "state": state})
        })
        .collect();
    let value =
        |flags: &[&str]| -> Option<String> { flag_value(planned, flags).map(str::to_owned) };
    let from = |flags: &[&str], file: Option<Value>| -> Value {
        match value(flags) {
            Some(text) => {
                let source = if flags.iter().any(|flag| memory::has_flag(saved, flag)) {
                    "saved"
                } else {
                    "juiced"
                };
                json!({"value": text, "source": source})
            }
            None => file.map_or(
                Value::Null,
                |value| json!({"value": value, "source": "model-file"}),
            ),
        }
    };
    let sampling = shape.sampling;
    use crate::engines::recipes;
    let names = memory::recipe_names(shape, declared.architecture.as_deref());
    let request_sampling = recipes::sampling(names)
        .filter(|_| spec.operations.contains(&crate::config::Operation::Chat))
        .map(|recipe| {
            let mut view = json!(recipe);
            view["state"] = json!(if memory::sets_sampler(saved) {
                "overridden"
            } else if spec.juiced_defaults && !native {
                "applied"
            } else {
                "off"
            });
            view
        });
    let speeds = recipes::speeds(names);
    let elsewhere: Vec<&str> = match recipes::speed(names, recipe_backend(spec)) {
        Some(_) => Vec::new(),
        None => speeds
            .iter()
            .flat_map(|speed| speed.backends.iter().map(String::as_str))
            .collect(),
    };
    json!({
        "available": !native,
        "enabled": spec.juiced_defaults && !native,
        "tuned_trial": spec.tuned.as_ref().is_some_and(|tuned| tuned.measurements["trial"] == true),
        "tuned_stale": spec.tuned.as_ref().is_some_and(|tuned| tuned.runtime_package.as_deref() != spec.execution_profile.runtime_package()),
        "entries": entries,
        "engine_build": build,
        "request_sampling": request_sampling,
        "speed_measured_on": elsewhere,
        "sampler": {
            "temperature": from(&["--temp", "--temperature"], sampling.temperature.map(Value::from)),
            "top_k": from(&["--top-k"], sampling.top_k.map(Value::from)),
            "top_p": from(&["--top-p"], sampling.top_p.map(Value::from)),
            "min_p": from(&["--min-p"], sampling.min_p.map(Value::from)),
            "repeat_penalty": from(&["--repeat-penalty"], sampling.repeat_penalty.map(Value::from)),
        },
    })
}

/// Speculative decoding counters from llama-server's Prometheus `/metrics`.
pub(super) fn parse_mtp_metrics(text: &str) -> Option<Value> {
    let counter = |name: &str| {
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .find_map(|line| {
                let (key, value) = line.rsplit_once(' ')?;
                (key == name)
                    .then(|| value.trim().parse::<f64>().ok())
                    .flatten()
            })
    };
    let drafted = counter("llamacpp:spec_decode_num_draft_tokens_total")?;
    let accepted = counter("llamacpp:spec_decode_num_accepted_tokens_total")?;
    let drafts = counter("llamacpp:spec_decode_num_drafts_total");
    Some(json!({
        "source": "llamacpp:/metrics",
        "draft_tokens": drafted as u64,
        "accepted_tokens": accepted as u64,
        "drafts": drafts.map(|drafts| drafts as u64),
        "acceptance_rate": (drafted > 0.0).then(|| accepted / drafted),
        "accepted_per_draft": drafts.filter(|drafts| *drafts > 0.0).map(|drafts| accepted / drafts),
    }))
}

impl Manager {
    async fn engine_metrics(&self, base: &str) -> Option<String> {
        let mut response = self
            .client
            .get(format!("{base}/metrics"))
            .timeout(Duration::from_millis(500))
            .send()
            .await
            .ok()
            .filter(|response| response.status().is_success())?;
        let mut bytes = Vec::with_capacity(4096);
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).ok()
    }

    /// Per-setting provenance for the model inspector (`fields`) and MTP acceptance.
    pub(super) async fn launch_provenance(&self, id: &str) -> Option<(Value, Value, Value)> {
        let worker = self.worker(id).ok()?;
        let spec = &worker.spec;
        if !spec.execution_profile.adapter.llama_server() {
            return None;
        }
        let (template, options) = spec.execution_profile.resolved_arguments().ok()?;
        let model_file = spec.model_file.clone();
        let shape = tokio::task::spawn_blocking(move || read_shape(&model_file))
            .await
            .ok()
            .flatten();
        let companions =
            companion_launch(spec, Some(&worker), template.arguments(), options.as_ref());
        let planned = match &shape {
            Some(read) => {
                with_model_defaults(spec, template.arguments().to_vec(), read, &companions)
            }
            None => template.arguments().to_vec(),
        };
        let saved = Settings::read(&planned, options.as_ref());
        let running = {
            let state = worker.state.lock().await;
            state.running.as_ref().map(|run| {
                (
                    Settings::read(run.plan.arguments(), run.plan.effective()),
                    run.base.clone(),
                    memory::has_flag(run.plan.arguments(), "--metrics"),
                    crate::model_discovery::context_plan(
                        &crate::model_discovery::LaunchFacts::read(run.plan.arguments()),
                        None,
                    )
                    .unified,
                )
            })
        };
        let automatic = match &shape {
            Some((declared, shape)) => {
                let base_plan = Plan::from_arguments(&planned, 1, saved.slots.unwrap_or(1), true);
                let (_, adapter) = companion_reserve(Some(&worker), &companions, &base_plan);
                let model = weight_bytes(spec, Some(&worker)).saturating_add(adapter);
                let projector = projector_bytes(spec, Some(&worker), &planned);
                let table = table_bytes(spec, Some(&worker));
                let gpu = bundle_gpu(spec.execution_profile.runtime_bundle()).unwrap_or(true);
                let slots = saved.slots.unwrap_or(1);
                let share = self.auto_fit_share(id);
                let base = Plan::from_arguments(&planned, 1, slots, gpu);
                let context =
                    memory::default_context(declared.training_context_tokens, share, |context| {
                        let plan = Plan {
                            context_tokens: context,
                            ..base.clone()
                        };
                        let (draft, _) = companion_reserve(Some(&worker), &companions, &plan);
                        memory::llama(
                            shape,
                            declared.architecture.as_deref(),
                            model,
                            projector,
                            table,
                            &plan,
                        )
                        .map(|breakdown| breakdown.total().saturating_add(draft))
                    });
                Automatic {
                    blocks: shape.engine_layers(),
                    mtp_head: memory::has_mtp_head(shape),
                    context: Some(context),
                }
            }
            None => Automatic {
                blocks: None,
                mtp_head: false,
                context: None,
            },
        };
        let (reported, metrics) = match &running {
            Some((launched, base, metrics, unified)) => {
                let reported = self.profile_observation(base).await.ok().map_or(
                    (None, None),
                    |(props, slots)| {
                        let count = props.slots.or(u32::try_from(slots.len()).ok());
                        let streams = if *unified { Some(1) } else { count };
                        (
                            props
                                .per_request_tokens
                                .zip(streams)
                                .map(|(tokens, streams)| tokens.saturating_mul(u64::from(streams))),
                            count.map(u64::from),
                        )
                    },
                );
                let metrics = if launched.mtp == Some(true) && *metrics {
                    self.engine_metrics(base)
                        .await
                        .and_then(|text| parse_mtp_metrics(&text))
                } else {
                    None
                };
                (reported, metrics)
            }
            None => ((None, None), None),
        };
        let build = self
            .engine_tag(spec.execution_profile.runtime_package())
            .await;
        let defaults = shape.as_ref().map_or(Value::Null, |read| {
            defaults_view(
                spec,
                template.arguments(),
                &planned,
                read,
                &companions,
                build.as_deref(),
            )
        });
        let mut fields = settings_fields(
            &saved,
            running.as_ref().map(|(launched, _, _, _)| launched),
            reported,
            &automatic,
        );
        let chosen = crate::launch_provenance::template(
            spec.execution_profile.adapter,
            template.arguments(),
            spec.launch_origin
                .as_ref()
                .map(|origin| origin.arguments.as_slice()),
            crate::launch_provenance::Facts::default(),
        );
        for (key, flag) in [("context", "--ctx-size"), ("slots", "--parallel")] {
            fields[key]["set_by_operator"] =
                json!(chosen.find(flag).is_some_and(
                    |argument| argument.source == crate::launch_provenance::Source::Operator
                ));
        }
        Some((fields, metrics.unwrap_or(Value::Null), defaults))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn advice_the_engine_measures_as_too_large_is_narrowed() {
        const MIB: u64 = 1024 * 1024;
        let engine = |context: u64| (context, 16_000 * MIB + context * 99 * 1024);
        let available = 40_000 * MIB;
        for current in [8192, 524_288] {
            let next = narrower_context(engine(current), engine(1_048_576), available).unwrap();
            assert!(engine(next).1 <= available, "{next}");
            assert!(engine(next + 2048).1 > available, "{next}");
        }
        let nothing_fits = narrower_context(engine(8192), engine(262_144), 15_000 * MIB);
        assert_eq!(nothing_fits, None);
        assert_eq!(narrower_context(engine(8192), engine(8192), MIB), None);
    }

    #[test]
    fn device_lists_read_names_descriptions_and_memory() {
        let devices = super::parse_device_list(
            "ggml_cuda_init: found 1 CUDA devices\nAvailable devices:\n  CUDA0: NVIDIA GeForce RTX 5080 (15898 MiB, 13268 MiB free)\n  Vulkan1: AMD Radeon (gfx1150) (73728 MiB, 70000 MiB free)\n  junk line\n",
        );
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "CUDA0");
        assert_eq!(devices[0].description, "NVIDIA GeForce RTX 5080");
        assert_eq!(devices[0].free_bytes, 13268 * 1024 * 1024);
        assert_eq!(devices[1].description, "AMD Radeon (gfx1150)");
        assert!(super::parse_device_list("Available devices:\n").is_empty());
    }

    #[test]
    fn the_larger_batch_stays_only_while_it_costs_few_expert_layers() {
        let offload = |layers: std::ops::Range<u32>| memory::FitPlacement {
            context: 32768,
            gpu_layers: 42,
            tensor_split: None,
            overrides: layers
                .map(|layer| format!("blk\\.{layer}\\.ffn_.*=CPU"))
                .collect(),
            ubatch: None,
        };
        let fits = memory::FitPlacement {
            overrides: Vec::new(),
            gpu_layers: -1,
            ..offload(0..0)
        };
        assert!(super::keeps_larger_batch(
            &offload(13..41),
            &offload(15..41),
            Some(41)
        ));
        assert!(!super::keeps_larger_batch(
            &offload(3..41),
            &offload(8..41),
            Some(41)
        ));
        assert!(!super::keeps_larger_batch(
            &offload(39..41),
            &fits,
            Some(41)
        ));
        let dense = |gpu_layers| memory::FitPlacement {
            gpu_layers,
            ..offload(0..0)
        };
        assert!(super::keeps_larger_batch(&dense(30), &dense(30), Some(41)));
        assert!(!super::keeps_larger_batch(&dense(30), &dense(31), Some(41)));
    }

    use super::*;

    #[test]
    fn the_probe_names_each_companion_by_its_path() {
        let crate::config::Registration(mut spec) = serde_json::from_value(json!({
            "id": "table", "model_file": "/models/q4-00001-of-00002.gguf",
            "execution_profile": {"schema_version": 1, "adapter": "llama-cpp",
                "implementation_id": "llama-cpp", "command": "/opt/llama/llama-server",
                "args": ["--host", "127.0.0.1", "--port", "{port}", "--model", "{model}"],
                "options": {"context_tokens": 4096, "gpu_layers": 99, "parallel_slots": 1}},
            "resident_bytes": 1, "max_inflight": 1, "operations": ["chat/completions"],
        }))
        .unwrap();
        spec.companions = vec![crate::config::CompanionFile {
            name: "table-Q8_0.gguf".into(),
            role: ArtifactRole::ExternalTensor,
            path: "/tables/table-Q8_0.gguf".into(),
        }];
        let launch: Vec<String> = [
            "-c",
            "4096",
            "--ple",
            "{member:table-Q8_0.gguf}",
            "--shard={member:table-Q8_0.gguf}",
            "--mmproj",
            "{member:absent.gguf}",
        ]
        .map(str::to_owned)
        .into();
        assert_eq!(
            with_member_paths(&spec, None, &launch),
            [
                "-c",
                "4096",
                "--ple",
                "/tables/table-Q8_0.gguf",
                "--shard=/tables/table-Q8_0.gguf",
                "--mmproj",
                "{member:absent.gguf}",
            ]
        );
        assert_eq!(
            memory::placement_arguments(
                &with_member_paths(&spec, None, &launch),
                "/models/q4-00001-of-00002.gguf",
                0,
                memory::FIT_TARGET_MIB
            ),
            [
                "-m",
                "/models/q4-00001-of-00002.gguf",
                "-c",
                "4096",
                "--ple",
                "/tables/table-Q8_0.gguf",
                "--shard",
                "/tables/table-Q8_0.gguf",
            ]
        );
    }

    #[tokio::test]
    #[ignore = "requires JUICED_TEST_LLAMA_DIR (an extracted llama.cpp release) and JUICED_TEST_GGUF"]
    async fn real_llama_fit_params_probe() {
        let root = PathBuf::from(std::env::var_os("JUICED_TEST_LLAMA_DIR").unwrap());
        let model = PathBuf::from(std::env::var_os("JUICED_TEST_GGUF").unwrap());
        let sha256 = crate::identity::file_digest(
            &root.join(FIT_EXECUTABLE),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
        let bundle = BundleSpec {
            schema_version: 1,
            implementation_id: "llama-cpp".into(),
            root: root.clone(),
            entrypoint: "llama-server".into(),
            library_directories: vec![".".into()],
            files: vec![crate::runtime_bundle::BundleFile {
                path: FIT_EXECUTABLE.into(),
                sha256,
                role: FileRole::Executable,
            }],
        };
        let context = std::env::var("JUICED_TEST_CONTEXT").unwrap_or_else(|_| "4096".into());
        let args: Vec<String> = [
            "--ctx-size",
            &context,
            "--parallel",
            "1",
            "--gpu-layers",
            "999",
            "--slots",
            "--port",
            "1",
        ]
        .map(str::to_owned)
        .into();
        let started = Instant::now();
        let probe = ProbeModel::stored(&model);
        let devices = fit_probe(&bundle, &probe, &args).await.unwrap();
        let first = started.elapsed();
        let started = Instant::now();
        assert_eq!(fit_probe(&bundle, &probe, &args).await.unwrap(), devices);
        let cached = started.elapsed();
        assert!(cached < first);
        let (declared, shape) = read_shape(&model).unwrap();
        let gpu = devices
            .iter()
            .any(|device| device.device != "Host" && device.device != "CPU");
        let plan = Plan::from_arguments(&args, 4096, 1, gpu);
        let estimate = memory::llama(
            &shape,
            declared.architecture.as_deref(),
            file_bytes(&model),
            0,
            0,
            &plan,
        )
        .unwrap();
        let fitted = memory::with_fit(&estimate, &devices);
        println!(
            "devices={devices:?}\nfirst={first:?} cached={cached:?}\nestimate={estimate:?}\nfitted={fitted:?}"
        );
    }
}
