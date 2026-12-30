use super::*;
use crate::engines::{
    ChoiceError,
    archive::{self, ArchiveError},
    catalog::{self, Build, Engine},
    download::{self, DownloadError},
    models,
};
use axum::response::IntoResponse;
use serde_json::{Value, json};

const RETAINED_JOBS: usize = 16;
const MAX_ARCHIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const STAGING: &str = "engine-staging";
const MOVE_BUSY_RETRY: Duration = Duration::from_secs(2);
const MOVE_BUSY_ATTEMPTS: u32 = 30;

#[derive(Clone, Serialize)]
pub(super) struct JobStatus {
    pub(super) state: &'static str,
    error: Option<&'static str>,
    package: Option<String>,
    pub(super) archive_sha256: Option<String>,
    pub(super) digest_source: Option<&'static str>,
    pub(super) total_bytes: Option<u64>,
    finished_at_unix_ms: Option<u64>,
    /// Models moved onto the new build from the builds it updates.
    moved_models: Vec<String>,
    /// Models that stayed on their build, with the reason.
    skipped_models: Vec<Value>,
    /// Models that did not start on the new build, with the reason and whether they went
    /// back to the build before.
    restart_failed_models: Vec<Value>,
    /// The build is being saved, so the install can no longer be cancelled.
    saving: bool,
}

pub(super) struct EngineJob {
    id: String,
    pub(super) build: Build,
    started_at_unix_ms: u64,
    pub(super) downloaded: AtomicU64,
    pub(super) runtime_downloaded: AtomicU64,
    status: Mutex<JobStatus>,
    pub(super) cancelled: AtomicBool,
}

pub(super) fn job_finished(state: Option<&str>) -> bool {
    matches!(state, Some("complete" | "failed" | "cancelled"))
}

impl EngineJob {
    pub(super) fn update(&self, change: impl FnOnce(&mut JobStatus)) {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        change(&mut status);
    }
    /// Whether the install was cancelled or the service is stopping.
    pub(super) fn stopped(
        self: &Arc<Self>,
        manager: &Arc<Manager>,
    ) -> impl Fn() -> bool + Send + Sync + use<> {
        let job = self.clone();
        let manager = Arc::downgrade(manager);
        move || {
            job.cancelled.load(Ordering::Acquire)
                || manager
                    .upgrade()
                    .is_none_or(|manager| manager.shutting_down.load(Ordering::Acquire))
        }
    }
    /// Closes the window for cancelling.
    pub(super) fn begin_saving(&self) -> Result<(), &'static str> {
        let mut status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.cancelled.load(Ordering::Acquire) {
            return Err("cancelled");
        }
        status.saving = true;
        Ok(())
    }
    fn cancel(&self) -> bool {
        let status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if status.saving || job_finished(Some(status.state)) {
            return false;
        }
        self.cancelled.store(true, Ordering::Release);
        true
    }
    fn view(&self) -> Value {
        let status = self
            .status
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        let finished = job_finished(Some(status.state));
        let cancelled = self.cancelled.load(Ordering::Acquire);
        let state = if cancelled && !finished {
            "cancelling"
        } else {
            status.state
        };
        json!({
            "id": self.id, "engine": self.build.engine, "backend": self.build.backend,
            "gpu_target": self.build.gpu_target, "repository": self.build.repository,
            "tag": catalog::release_tag(&self.build), "asset": self.build.asset, "state": state,
            "cancellable": !finished && !cancelled && !status.saving,
            "runtime": self.build.runtime.map(|runtime| json!({
                "name": runtime.name, "version": runtime.version, "asset": runtime.asset,
                "archive_bytes": runtime.archive_bytes, "archive_sha256": runtime.sha256,
            })),
            "environment": self.build.environment.map(|environment| json!({
                "version": environment.version, "installed_bytes": environment.installed_bytes,
            })),
            "downloaded_bytes": self.downloaded.load(Ordering::Acquire)
                + self.runtime_downloaded.load(Ordering::Acquire),
            "total_bytes": status.total_bytes, "archive_sha256": status.archive_sha256,
            "digest_source": status.digest_source, "package": status.package,
            "error": status.error, "started_at_unix_ms": self.started_at_unix_ms,
            "moved_models": status.moved_models,
            "skipped_models": status.skipped_models,
            "restart_failed_models": status.restart_failed_models,
            "finished_at_unix_ms": status.finished_at_unix_ms,
        })
    }
    fn active(&self) -> bool {
        !job_finished(Some(
            self.status
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .state,
        ))
    }
}

#[derive(Default)]
pub struct EngineJobs {
    jobs: Mutex<VecDeque<Arc<EngineJob>>>,
}

impl EngineJobs {
    pub(super) fn views(&self) -> Vec<Value> {
        self.jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .map(|job| job.view())
            .collect()
    }
    fn find(&self, id: &str) -> Option<Arc<EngineJob>> {
        self.jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|job| job.id == id)
            .cloned()
    }
    fn begin(&self, build: Build) -> Result<Arc<EngineJob>, ApiError> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|error| error.into_inner());
        if jobs.iter().any(|job| job.active()) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_install_busy",
                "Another engine installation is running. Wait for it to finish before starting another.",
            ));
        }
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "engine_job_identity",
                "An installation identity could not be generated.",
            )
        })?;
        let job = Arc::new(EngineJob {
            id: format!(
                "engine-{}",
                random
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>()
            ),
            build,
            started_at_unix_ms: unix_time_ms(),
            downloaded: AtomicU64::new(0),
            runtime_downloaded: AtomicU64::new(0),
            status: Mutex::new(JobStatus {
                state: "queued",
                error: None,
                package: None,
                archive_sha256: None,
                digest_source: None,
                total_bytes: Some(
                    build.archive_bytes + build.runtime.map_or(0, |runtime| runtime.archive_bytes),
                ),
                finished_at_unix_ms: None,
                moved_models: Vec::new(),
                skipped_models: Vec::new(),
                restart_failed_models: Vec::new(),
                saving: false,
            }),
            cancelled: AtomicBool::new(false),
        });
        while jobs.len() >= RETAINED_JOBS {
            jobs.pop_front();
        }
        jobs.push_back(job.clone());
        Ok(job)
    }
}

pub enum AddModelError {
    Api(ApiError),
    NotInstalled(Value),
}

impl From<ApiError> for AddModelError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl IntoResponse for AddModelError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Api(error) => error.into_response(),
            Self::NotInstalled(body) => (StatusCode::CONFLICT, axum::Json(body)).into_response(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineInstall {
    pub engine: String,
    pub backend: String,
    pub expected_generation: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineRemove {
    pub engine: String,
    pub backend: String,
    /// One installed build; every build of the backend when omitted.
    #[serde(default)]
    pub package: Option<String>,
    /// Also removes a build that models keep only so they can go back to it.
    #[serde(default)]
    pub drop_rollback: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineCancel {
    pub job: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineSwitch {
    pub from_package: String,
    pub to_package: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelAdd {
    #[serde(default)]
    pub artifact: Option<String>,
    #[serde(default)]
    pub artifact_set: Option<String>,
    /// The stored artifacts of every part of one split GGUF, in any order.
    #[serde(default)]
    pub parts: Option<Vec<String>>,
    /// A llama.cpp vision projector: an artifact for stored models, a path for linked ones.
    #[serde(default)]
    pub projector: Option<String>,
    /// A linked split model's table file for its missing part, passed to llama.cpp with
    /// `--ple`; a stored set holds the table as a part instead.
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub policy: Option<Policy>,
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    /// Picks the engine when more than one reads the detected format (TheNoise or sd.cpp for
    /// split diffusion safetensors); otherwise it must name the detected engine.
    #[serde(default)]
    pub engine: Option<String>,
    /// Set by the service when it registers a file it found on disk: any scanned folder is
    /// readable, a taken default name gets a suffix, and a file that only serves another
    /// model is refused.
    #[serde(skip)]
    pub automatic: bool,
}

const UNIQUE_SUFFIXES: std::ops::RangeInclusive<u32> = 2..=9;
const TABLE_MEMBER: &str = "ple";
/// GGUF architectures that only feed another model, so they are never a model of their own.
const COMPANION_ARCHITECTURES: &[&str] = &["t5encoder", "clip"];

fn invalid(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message)
}

fn archive_failure(error: ArchiveError) -> &'static str {
    error.code()
}

impl Manager {
    /// The first of `id`, `id-2` … `id-9` that no model or alias has taken; `id` when all are.
    async fn free_id(&self, id: String) -> String {
        let config = self.config.lock().await;
        let taken = |candidate: &str| {
            config.models.iter().any(|model| model.id == candidate)
                || config.aliases.entries.contains_key(candidate)
        };
        if !taken(&id) {
            return id;
        }
        UNIQUE_SUFFIXES
            .map(|suffix| format!("{id}-{suffix}"))
            .find(|candidate| !taken(candidate))
            .unwrap_or(id)
    }

    pub(super) async fn host(
        &self,
    ) -> Result<(Arc<crate::hardware::Snapshot>, crate::hardware::Inventory), ApiError> {
        let snapshot = self.hardware.snapshot().await.map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "hardware_detection_unavailable",
                "Hardware detection did not complete. Retry later.",
            )
        })?;
        let inventory = crate::hardware::project(&self.runtime_definitions, &snapshot.report);
        Ok((snapshot, inventory))
    }

    pub(super) async fn package_inventory(&self) -> Result<Value, ApiError> {
        let reply = self.runtime_packages().await?;
        Ok(reply.value)
    }

    pub async fn engines(&self) -> Result<Value, ApiError> {
        let (snapshot, inventory) = self.host().await?;
        let packages = self.package_inventory().await?;
        let records = self.environment_records().await;
        let mut installed = crate::engines::installed_packages(&packages);
        installed.extend(Self::environment_packages(&records));
        let mut usage: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for model in &self.config.lock().await.models {
            let profile = &model.execution_profile;
            if let Some(package) = profile.runtime_package() {
                usage
                    .entry(package.to_owned())
                    .or_default()
                    .push(json!({"model": model.id, "selection": "current"}));
            }
            if let Some(package) = profile.previous_runtime_package() {
                usage
                    .entry(package.to_owned())
                    .or_default()
                    .push(json!({"model": model.id, "selection": "previous"}));
            }
        }
        let mut installed_view: Vec<Value> = packages["packages"]
            .as_array()
            .map(|packages| {
                packages
                    .iter()
                    .map(|package| {
                        let id = package["id"].as_str().unwrap_or_default();
                        json!({
                            "package": id,
                            "phase": package["phase"],
                            "engine": package["implementation_id"].as_str().and_then(Engine::parse),
                            "release": package["provenance"]["release"],
                            "declared_target": package["declared_target"],
                            "declared_host_match": package["declared_host_match"],
                            "reserved_bytes": package["reserved_bytes"],
                            "binding_leases": package["binding_leases"],
                            "models": usage.get(id).cloned().unwrap_or_default(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        installed_view.extend(self.environment_views(&records, &self.config.lock().await.models));
        let report = &snapshot.report;
        let recommendations: BTreeMap<_, _> = Engine::all()
            .map(|engine| {
                (
                    engine.recipe(),
                    crate::engines::recommended(engine, &inventory, &snapshot.report)
                        .map(|recommendation| recommendation.backend),
                )
            })
            .collect();
        Ok(json!({
            "schema_version": 1,
            "host": {"os": report.host.os, "architecture": report.host.architecture, "detection": report.host.detection},
            "generation": packages["generation"],
            "installation_active": packages["installation_active"],
            "recommendations": recommendations,
            "engines": Engine::all().map(Engine::descriptor).collect::<Vec<_>>(),
            "installable": crate::engines::installable(&inventory, report, &installed),
            "installed": installed_view,
            "jobs": self.engine_jobs.views(),
            "compatibility": "unqualified",
        }))
    }

    pub async fn install_engine(
        self: &Arc<Self>,
        request: EngineInstall,
    ) -> Result<(StatusCode, Value), ApiError> {
        let engine = Engine::parse(&request.engine).ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "unknown_engine",
                format!(
                    "Choose engine {}.",
                    Engine::all()
                        .map(Engine::name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })?;
        if catalog::UNPUBLISHED.contains(&(engine, request.backend.as_str())) {
            return Err(not_published());
        }
        if !catalog::builds()
            .any(|build| build.engine == engine && build.backend == request.backend)
        {
            return Err(invalid(
                "unknown_backend",
                "This engine has no installable build for that backend.",
            ));
        }
        if self.paused.load(Ordering::Acquire) || self.shutting_down.load(Ordering::Acquire) {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "runtime_import_paused",
                "Engine installation is unavailable while new work is paused or the service is stopping.",
            ));
        }
        let (snapshot, inventory) = self.host().await?;
        let build = catalog::resolve(engine, &request.backend, &snapshot.report).map_err(|reason| {
            ApiError::new(
                StatusCode::CONFLICT,
                "engine_build_unavailable",
                match reason {
                    catalog::Unresolved::HostUnsupported => "No build of this engine backend is published for this operating system and CPU architecture.",
                    catalog::Unresolved::NoMatchingGpu => "No build of this engine backend matches a detected GPU target.",
                    catalog::Unresolved::BackendUnknown | catalog::Unresolved::NotPublished => "This engine has no installable build for that backend.",
                    catalog::Unresolved::CpuUnsupported => "This engine build needs CPU instructions (AVX-512) this processor lacks. Install its Vulkan build instead.",
                },
            )
        })?;
        if inventory.backends.iter().any(|variant| {
            variant.recipe == catalog::recipe_of(engine, &request.backend)
                && variant.backend == request.backend
                && variant.state == crate::hardware::Availability::Unavailable
        }) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "backend_unavailable",
                "Hardware detection reports this backend as unavailable on this host. Review GET /system-info.",
            ));
        }
        let policy = self.config.lock().await.artifact_source_policy;
        if policy == crate::artifacts::SourcePolicy::Offline {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "engine_source_offline",
                "The artifact source policy is offline; engine downloads are disabled.",
            ));
        }
        self.environment_space(&build)?;
        let packages = self.package_inventory().await?;
        if packages["generation"].as_u64() != Some(request.expected_generation) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "manifest_revision_conflict",
                "Installed runtimes changed. Refresh GET /juiced/engines before retrying.",
            ));
        }
        let mut installed = crate::engines::installed_packages(&packages);
        installed.extend(Self::environment_packages(
            &self.environment_records().await,
        ));
        let same_build = |package: &&crate::engines::Installed| {
            package.installed
                && package.engine == Some(engine)
                && package.backend.as_deref() == Some(build.backend)
                && package.gpu_target.as_deref() == build.gpu_target
        };
        if let Some(existing) = installed
            .iter()
            .rev()
            .filter(same_build)
            .find(|package| package.tag.as_deref() == Some(catalog::release_tag(&build)))
            .map(|package| package.package.clone())
        {
            return Ok((
                StatusCode::OK,
                json!({"job": null, "already_installed": true, "package": existing, "build": build}),
            ));
        }
        // The archive, its extracted staging tree and the published package can coexist
        // until the import commits; the extracted size is estimated as twice the archive.
        let archive = build
            .archive_bytes
            .saturating_add(build.runtime.map_or(0, |runtime| runtime.archive_bytes));
        let root = self.config_path.parent().map(std::path::Path::to_owned);
        if let Some(root) = root {
            self.require_space(
                vec![
                    (root.join(STAGING), archive.saturating_mul(3)),
                    (
                        self.package_directory().unwrap_or_else(|| root.clone()),
                        archive.saturating_mul(2),
                    ),
                ],
                "install this engine",
            )
            .await?;
        }
        // The builds this one updates; their models move to it once it installs.
        let previous: Vec<String> = installed
            .iter()
            .filter(same_build)
            .map(|package| package.package.clone())
            .collect();
        let job = self.engine_jobs.begin(build)?;
        let manager = self.clone();
        let running = job.clone();
        let expected = request.expected_generation;
        tokio::spawn(async move {
            let result = manager.run_install(&running, policy, expected).await;
            if let Ok(package) = &result {
                running.update(|status| status.saving = true);
                running.cancelled.store(false, Ordering::Release);
                manager.engine_updated(running.build.engine, running.build.backend);
                let mut moved = Vec::new();
                let mut skipped = Vec::new();
                let mut restart_failed = Vec::new();
                for from_package in previous.iter().filter(|previous| *previous != package) {
                    if let Ok(reply) = manager
                        .switch_engine_models(EngineSwitch {
                            from_package: from_package.clone(),
                            to_package: package.clone(),
                        })
                        .await
                    {
                        moved.extend(
                            reply["moved"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|model| model.as_str().map(str::to_owned)),
                        );
                        skipped.extend(reply["skipped"].as_array().into_iter().flatten().cloned());
                        restart_failed.extend(
                            reply["restart_failed"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                    }
                }
                running.update(|status| {
                    status.moved_models = moved;
                    status.skipped_models = skipped;
                    status.restart_failed_models = restart_failed;
                });
                manager.resume_native_adoption();
                manager.retry_local_models();
            }
            running.update(|status| {
                match result {
                    Ok(package) => {
                        status.state = "complete";
                        status.package = Some(package);
                    }
                    Err("cancelled") => status.state = "cancelled",
                    Err(code) => {
                        status.state = "failed";
                        status.error = Some(code);
                    }
                }
                status.finished_at_unix_ms = Some(unix_time_ms());
            });
        });
        Ok((StatusCode::ACCEPTED, json!({"job": job.view()})))
    }

    async fn run_install(
        self: &Arc<Self>,
        job: &Arc<EngineJob>,
        policy: crate::artifacts::SourcePolicy,
        expected_generation: u64,
    ) -> Result<String, &'static str> {
        let build = job.build;
        if build.environment.is_some() {
            return self.run_environment_install(job, policy).await;
        }
        let releases = &self.engine_releases;
        job.update(|status| status.state = "resolving");
        let tested =
            catalog::builds().any(|pinned| pinned.tag == build.tag && pinned.asset == build.asset);
        let image = build.image.zip(build.sha256).map(|(_, manifest)| {
            let source = if tested {
                "pinned"
            } else {
                "registry-manifest"
            };
            (manifest.to_owned(), build.archive_bytes, source)
        });
        let (sha256, bytes, source) = match build.sha256.filter(|_| releases.pinned_digests) {
            _ if image.is_some() => image.unwrap_or_default(),
            Some(sha256) if tested => (sha256.to_owned(), build.archive_bytes, "pinned"),
            Some(sha256) => (sha256.to_owned(), build.archive_bytes, "github-release-api"),
            None => {
                let (sha256, bytes) = download::published_digest(
                    &build.release_api_url(&releases.api),
                    build.asset,
                    policy,
                )
                .await
                .map_err(DownloadError::code)?;
                (sha256, bytes, "github-release-api")
            }
        };
        if bytes == 0 || bytes > MAX_ARCHIVE_BYTES {
            return Err("engine_size_limit");
        }
        job.update(|status| {
            status.state = "downloading";
            status.archive_sha256 = Some(sha256.clone());
            status.digest_source = Some(source);
            status.total_bytes =
                Some(bytes + build.runtime.map_or(0, |runtime| runtime.archive_bytes));
        });
        let staging = self
            .config_path
            .parent()
            .ok_or("engine_storage")?
            .join(STAGING)
            .join(&job.id);
        let work = staging.clone();
        tokio::task::spawn_blocking(move || {
            // Installs are serialized, so any existing staging tree was left by an
            // interrupted earlier process.
            if let Some(abandoned) = work.parent() {
                match std::fs::remove_dir_all(abandoned) {
                    Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
            std::fs::create_dir_all(work.join("tree"))
        })
        .await
        .map_err(|_| "engine_storage")?
        .map_err(|_| "engine_storage")?;
        let result = self
            .stage_and_import(
                job,
                policy,
                &staging,
                (&sha256, bytes, source),
                expected_generation,
            )
            .await;
        let cleanup = staging.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = std::fs::remove_dir_all(&cleanup);
            if let Some(parent) = cleanup.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        })
        .await;
        result
    }

    async fn run_environment_install(
        self: &Arc<Self>,
        job: &Arc<EngineJob>,
        policy: crate::artifacts::SourcePolicy,
    ) -> Result<String, &'static str> {
        let staging = self
            .config_path
            .parent()
            .ok_or("engine_storage")?
            .join(STAGING)
            .join(&job.id);
        let work = staging.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(abandoned) = work.parent() {
                let _ = crate::engines::environments::remove(abandoned);
            }
            std::fs::create_dir_all(&work)
        })
        .await
        .map_err(|_| "engine_storage")?
        .map_err(|_| "engine_storage")?;
        let result = self.install_environment(job, policy, &staging).await;
        let _ = tokio::task::spawn_blocking(move || {
            let _ = crate::engines::environments::remove(&staging);
            if let Some(parent) = staging.parent() {
                let _ = std::fs::remove_dir(parent);
            }
        })
        .await;
        result
    }

    async fn stage_and_import(
        self: &Arc<Self>,
        job: &Arc<EngineJob>,
        policy: crate::artifacts::SourcePolicy,
        staging: &std::path::Path,
        (sha256, bytes, source): (&str, u64, &'static str),
        expected_generation: u64,
    ) -> Result<String, &'static str> {
        let build = job.build;
        if let Some(image) = build.image {
            return self
                .stage_image(
                    job,
                    policy,
                    image,
                    staging,
                    (sha256, bytes, source),
                    expected_generation,
                )
                .await;
        }
        let archive_path = staging.join("archive");
        let stopped = job.stopped(self);
        download::fetch(
            &self.engine_releases.archive_url(&build),
            policy,
            sha256,
            bytes,
            &archive_path,
            &job.downloaded,
            stopped,
        )
        .await
        .map_err(DownloadError::code)?;
        let runtime_path = staging.join("runtime");
        if let Some(runtime) = build.runtime {
            if runtime.archive_bytes > MAX_ARCHIVE_BYTES {
                return Err("engine_size_limit");
            }
            let stopped = job.stopped(self);
            download::fetch(
                &self.engine_releases.runtime_url(runtime),
                policy,
                runtime.sha256,
                runtime.archive_bytes,
                &runtime_path,
                &job.runtime_downloaded,
                stopped,
            )
            .await
            .map_err(DownloadError::code)?;
        }
        job.update(|status| status.state = "extracting");
        let tree = staging.join("tree");
        let specification = staging.join("import.json");
        let release = crate::runtime_packages::ReleaseSource {
            engine: build.engine.name().into(),
            backend: build.backend.into(),
            gpu_target: build.gpu_target.map(str::to_owned),
            repository: build.repository.into(),
            tag: build.tag.into(),
            asset: build.asset.into(),
            archive_sha256: sha256.to_owned(),
            archive_bytes: bytes,
            digest_source: source.into(),
            runtime: build
                .runtime
                .map(|runtime| crate::runtime_packages::RuntimeSource {
                    name: runtime.name.into(),
                    version: runtime.version.into(),
                    gpu_target: runtime.gpu_target.into(),
                    url: self.engine_releases.runtime_url(runtime),
                    archive_sha256: runtime.sha256.into(),
                    archive_bytes: runtime.archive_bytes,
                }),
        };
        let stopped = job.stopped(self);
        let job_state = job.clone();
        let described = tokio::task::spawn_blocking(move || {
            if stopped() {
                return Err("cancelled");
            }
            let runtime_archive = build.runtime.map(|_| runtime_path.as_path());
            let described = archive::assemble(
                &build,
                &archive_path,
                runtime_archive,
                &tree,
                &job_state.cancelled,
            )
            .map_err(archive_failure);
            let _ = std::fs::remove_file(&archive_path);
            let _ = std::fs::remove_file(&runtime_path);
            job_state.update(|status| status.state = "verifying");
            described
        })
        .await
        .map_err(|_| "engine_install_interrupted")??;
        self.import_described(job, described, release, &specification, expected_generation)
            .await
    }

    /// Downloads an image build's layers, each verified by its digest, and installs their
    /// kept members as one package.
    async fn stage_image(
        self: &Arc<Self>,
        job: &Arc<EngineJob>,
        policy: crate::artifacts::SourcePolicy,
        image: &'static catalog::Image,
        staging: &std::path::Path,
        (sha256, bytes, source): (&str, u64, &'static str),
        expected_generation: u64,
    ) -> Result<String, &'static str> {
        let build = job.build;
        let registry = self.engine_releases.registry.clone();
        let token = download::registry_token(&registry, image.repository, policy)
            .await
            .map_err(DownloadError::code)?;
        // Without pinned digests (test builds) the registry's manifest names the layers.
        let (image, sha256, bytes) = if self.engine_releases.pinned_digests {
            (image, sha256.to_owned(), bytes)
        } else {
            let manifest = download::image_manifest(&registry, image.repository, build.tag, policy)
                .await
                .map_err(DownloadError::code)?;
            let listed = crate::engines::upstream::from_manifest(build, &manifest)
                .ok_or("engine_digest_unavailable")?;
            job.update(|status| {
                status.total_bytes = Some(listed.archive_bytes);
                status.archive_sha256 = Some(manifest.digest.clone());
            });
            (
                listed.image.ok_or("engine_digest_unavailable")?,
                manifest.digest,
                listed.archive_bytes,
            )
        };
        let mut layers = Vec::with_capacity(image.layers.len());
        for layer in image.layers {
            if layer.bytes > MAX_ARCHIVE_BYTES {
                return Err("engine_size_limit");
            }
            let path = staging.join(format!("layer-{}.tar.gz", layer.position));
            let stopped = job.stopped(self);
            download::fetch_layer(
                (&registry, &token),
                &image.blob_url(&registry, layer.sha256),
                policy,
                (layer.sha256, layer.bytes),
                &path,
                &job.downloaded,
                stopped,
            )
            .await
            .map_err(DownloadError::code)?;
            job.runtime_downloaded
                .fetch_add(layer.bytes, Ordering::AcqRel);
            job.downloaded.store(0, Ordering::Release);
            layers.push((layer, path));
        }
        job.update(|status| status.state = "extracting");
        let tree = staging.join("tree");
        let release = crate::runtime_packages::ReleaseSource {
            engine: build.engine.name().into(),
            backend: build.backend.into(),
            gpu_target: build.gpu_target.map(str::to_owned),
            repository: format!("{}/{}", image.registry, image.repository),
            tag: build.tag.into(),
            asset: build.asset.into(),
            archive_sha256: sha256,
            archive_bytes: bytes,
            digest_source: source.into(),
            runtime: None,
        };
        let stopped = job.stopped(self);
        let job_state = job.clone();
        let described = tokio::task::spawn_blocking(move || {
            if stopped() {
                return Err("cancelled");
            }
            let described = archive::assemble_layers(&build, &layers, &tree, &job_state.cancelled)
                .map_err(archive_failure);
            job_state.update(|status| status.state = "verifying");
            described
        })
        .await
        .map_err(|_| "engine_install_interrupted")??;
        self.import_described(
            job,
            described,
            release,
            &staging.join("import.json"),
            expected_generation,
        )
        .await
    }

    /// Writes the import specification for an extracted engine and imports it.
    async fn import_described(
        self: &Arc<Self>,
        job: &Arc<EngineJob>,
        described: archive::Described,
        release: crate::runtime_packages::ReleaseSource,
        specification: &std::path::Path,
        expected_generation: u64,
    ) -> Result<String, &'static str> {
        let build = job.build;
        let written = specification.to_owned();
        tokio::task::spawn_blocking(move || -> Result<(), &'static str> {
            let licenses = catalog::licenses(&build);
            let request = crate::runtime_packages::ImportRequest {
                schema_version: 1,
                files: described
                    .sizes
                    .iter()
                    .map(|(path, bytes)| crate::runtime_packages::MemberBytes {
                        path: path.clone(),
                        bytes: *bytes,
                    })
                    .collect(),
                bundle: described.bundle,
                provenance: crate::runtime_packages::Provenance {
                    builder_id: "juiced-engine-installer".into(),
                    source_revision: build.tag.into(),
                    build_revision: format!("sha256:{}", release.archive_sha256),
                    declared_licenses: licenses,
                    declared_sbom: None,
                    release: Some(release),
                },
                declared_target: crate::runtime_packages::DeclaredTarget {
                    operating_system: build.os.into(),
                    architecture: build.architecture.into(),
                    abi: "gnu".into(),
                    compute_paths: vec![build.backend.into()],
                },
            };
            let bytes = serde_json::to_vec(&request).map_err(|_| "engine_specification")?;
            std::fs::write(&written, bytes).map_err(|_| "engine_storage")
        })
        .await
        .map_err(|_| "engine_install_interrupted")??;
        job.begin_saving()?;
        job.update(|status| status.state = "installing");
        let reply = self
            .import_runtime(specification.to_owned(), expected_generation)
            .await
            .map_err(|error| error.code)?;
        Ok(reply.value.package)
    }

    pub async fn add_model(self: &Arc<Self>, request: ModelAdd) -> Result<Value, AddModelError> {
        let sources = [
            request.path.is_some(),
            request.artifact.is_some() || request.artifact_set.is_some(),
            request.parts.is_some(),
        ];
        if sources.into_iter().filter(|given| *given).count() > 1 {
            return Err(invalid(
                "model_source_ambiguous",
                "Provide an artifact, an artifact set, split parts or a linked import path, not several.",
            )
            .into());
        }
        let mut in_place = Vec::new();
        let (
            artifact,
            artifact_set,
            name,
            format,
            file_bytes,
            table_bytes,
            projector_bytes,
            model_file,
            companions,
        ) = if let Some(path) = request.path.as_deref() {
            let table = request.table.as_deref();
            let linked = if request.automatic {
                self.scanned_import(path, table).await?
            } else {
                self.linked_import(path, table).await?
            };
            if models::is_projector(&linked.format) {
                return Err(super::companion_sets::projector_needs_model().into());
            }
            let parts = u32::try_from(linked.parts.len()).unwrap_or(u32::MAX);
            for (index, part) in linked.parts.iter().enumerate().skip(1) {
                in_place.push(crate::config::CompanionFile {
                    name: crate::engines::split::name("part", index as u32 + 1, parts),
                    role: crate::artifacts::ArtifactRole::WeightShard,
                    path: part.path.clone(),
                });
            }
            if let Some(table) = &linked.table {
                in_place.push(crate::config::CompanionFile {
                    name: TABLE_MEMBER.into(),
                    role: crate::artifacts::ArtifactRole::ExternalTensor,
                    path: table.path.clone(),
                });
            }
            let mut projector_bytes = 0;
            if let Some(raw) = request.projector.as_deref() {
                let projector = self.linked_import(raw, None).await?;
                if !models::is_projector(&projector.format) {
                    return Err(super::companion_sets::projector_invalid().into());
                }
                projector_bytes = projector.bytes;
                in_place.push(crate::config::CompanionFile {
                    name: "mmproj".into(),
                    role: crate::artifacts::ArtifactRole::Projector,
                    path: projector.path,
                });
            }
            let companions = in_place
                .iter()
                .map(|companion| models::Companion {
                    name: companion.name.clone(),
                    role: companion.role,
                })
                .collect();
            (
                None,
                None,
                Some(linked.name),
                linked.format,
                linked
                    .bytes
                    .saturating_add(linked.table.as_ref().map_or(0, |table| table.bytes)),
                linked.table.as_ref().map_or(0, |table| table.bytes),
                projector_bytes,
                linked.path,
                companions,
            )
        } else {
            let store = self.artifacts()?;
            let set_id = request.artifact_set.clone();
            let requested_artifact = request.artifact.clone();
            let parts = request.parts.clone();
            let projector = request.projector.clone();
            let inspect = store.clone();
            let (artifact, artifact_set, name) =
                tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
                    let (artifact, set) = match (requested_artifact, set_id, parts) {
                        (None, None, None) => {
                            return Err(invalid(
                                "artifact_required",
                                "Provide an artifact, an artifact set or split parts.",
                            ));
                        }
                        (_, _, Some(parts)) => {
                            let set = super::companion_sets::split_set(
                                &inspect,
                                &parts,
                                projector.as_deref(),
                            )?;
                            return set_primary(&inspect, None, set);
                        }
                        (artifact, Some(set), None) => {
                            let (artifact, set, name) = set_primary(&inspect, artifact, set)?;
                            if projector.is_none() {
                                return Ok((artifact, set, name));
                            }
                            (artifact, set)
                        }
                        (Some(artifact), None, None) => {
                            if projector.is_some() {
                                (artifact, None)
                            } else {
                                let name = inspect.source_file_name(&artifact);
                                let set = companion_set(&inspect, &artifact)?;
                                return Ok((artifact, set, name));
                            }
                        }
                    };
                    let projector = projector.as_deref().unwrap_or_default();
                    let set = super::companion_sets::with_projector(
                        &inspect,
                        &artifact,
                        set.as_deref(),
                        projector,
                    )?;
                    set_primary(&inspect, Some(artifact), set)
                })
                .await
                .map_err(|_| interrupted())??;
            let held_artifact = artifact.clone();
            let held_set = artifact_set.clone();
            let held_name = name.clone();
            let (format, file_bytes, table_bytes, projector_bytes, model_file, companions) =
                tokio::task::spawn_blocking(move || {
                    let lease = store
                        .hold_binding_with(&held_artifact, held_set.as_deref(), true)
                        .map_err(ApiError::from)?;
                    let path = lease.path().to_owned();
                    let (format, bytes) = match lease.primary_name() {
                        Some(primary)
                            if models::checkpoint_primary(primary)
                                && !lease.companions().is_empty() =>
                        {
                            let members: Vec<(&str, &std::path::Path)> = lease
                                .companions()
                                .into_iter()
                                .map(|(name, _, path)| (name, path))
                                .collect();
                            models::detect_checkpoint_set(primary, &path, &members)
                        }
                        _ => models::detect(&path),
                    }
                    .map_err(format_error)?;
                    if models::is_projector(&format) {
                        return Err(super::companion_sets::projector_needs_model());
                    }
                    if matches!(format, models::ModelFormat::Gguf { .. }) {
                        super::companion_sets::verify_stored(
                            lease.primary_name(),
                            &path,
                            &lease.companions(),
                        )?;
                    }
                    let mut total = bytes;
                    let mut table = 0u64;
                    let mut projector = 0u64;
                    let mut companions = Vec::new();
                    for (name, role, path) in lease.companions() {
                        if role == crate::artifacts::ArtifactRole::Voice {
                            models::voices(path).map_err(format_error)?;
                        }
                        let size = std::fs::metadata(path)
                            .map_err(|_| format_error(models::FormatError::Unavailable))?
                            .len();
                        if role == crate::artifacts::ArtifactRole::Projector {
                            projector = projector.saturating_add(size);
                        } else {
                            total = total.saturating_add(size);
                        }
                        if role == crate::artifacts::ArtifactRole::ExternalTensor
                            || (role == crate::artifacts::ArtifactRole::WeightShard
                                && crate::engines::split::is_table(path))
                        {
                            table = table.saturating_add(size);
                        }
                        companions.push(models::Companion {
                            name: name.to_owned(),
                            role,
                        });
                    }
                    let format = match format {
                        models::ModelFormat::MoonshineOrt { .. } => {
                            models::ModelFormat::MoonshineOrt {
                                model_arch: lease
                                    .companions()
                                    .into_iter()
                                    .find(|(name, role, _)| {
                                        *name == models::MOONSHINE_CONFIG
                                            && *role
                                                == crate::artifacts::ArtifactRole::Configuration
                                    })
                                    .map(|(_, _, path)| models::moonshine_arch(path))
                                    .transpose()
                                    .map_err(format_error)?,
                            }
                        }
                        models::ModelFormat::Gguf { .. } => {
                            let sidecar = held_name.as_deref().map(models::moss_sidecar);
                            match lease
                                .companions()
                                .into_iter()
                                .find(|(name, _, _)| Some(*name) == sidecar.as_deref())
                                .map(|(_, _, path)| models::moss_family(path))
                                .transpose()
                                .map_err(format_error)?
                                .flatten()
                            {
                                Some(family) => models::ModelFormat::MossGguf { family },
                                None => format,
                            }
                        }
                        other => other,
                    };
                    Ok::<_, ApiError>((format, total, table, projector, path, companions))
                })
                .await
                .map_err(|_| interrupted())??;
            (
                Some(artifact),
                artifact_set,
                name,
                format,
                file_bytes,
                table_bytes,
                projector_bytes,
                model_file,
                companions,
            )
        };
        let format = match format {
            models::ModelFormat::Gguf { .. } if request.path.is_some() => {
                let sidecar = model_file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(|name| model_file.with_file_name(models::moss_sidecar(name)));
                match sidecar.filter(|sidecar| sidecar.is_file()) {
                    Some(sidecar) => {
                        tokio::task::spawn_blocking(move || models::moss_family(&sidecar))
                            .await
                            .map_err(|_| interrupted())?
                            .map_err(format_error)?
                            .map_or(format, |family| models::ModelFormat::MossGguf { family })
                    }
                    None => format,
                }
            }
            other => other,
        };
        if request.automatic
            && let models::ModelFormat::Gguf { declared, .. } = &format
            && declared
                .architecture
                .as_deref()
                .is_some_and(|architecture| COMPANION_ARCHITECTURES.contains(&architecture))
        {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "companion_file",
                "This file is a text encoder or projector for another model, not a model.",
            )
            .into());
        }
        let format = select_engine(format, request.engine.as_deref())?;
        let companion_arguments =
            models::companion_arguments(&format, &companions).map_err(|error| match error {
                models::CompanionError::Required(code @ "audio_projector_required") => {
                    ApiError::new(
                        StatusCode::CONFLICT,
                        code,
                        "This speech model needs its audio encoder, the mmproj file published beside it. Download the model again with its projector.",
                    )
                }
                models::CompanionError::Required(code) => ApiError::new(
                    StatusCode::CONFLICT,
                    code,
                    "This model needs companion files. Publish an artifact set with its voices, VAE or text-encoder members and add that set.",
                ),
                models::CompanionError::Unsupported => {
                    ApiError::from(crate::artifacts::ArtifactError::SetUnsupported)
                }
            })?;
        let checkpoint_id = match (&format, artifact.as_deref(), request.id.is_none()) {
            (
                models::ModelFormat::Transformers { .. }
                | models::ModelFormat::OnnxClassifier { .. },
                Some(artifact),
                true,
            ) => self
                .artifacts()
                .ok()
                .and_then(|store| self.library().checkpoint_id(&store, artifact)),
            _ => None,
        };
        // The pull that published the set knows its variant, such as an EXL3 bitrate branch.
        let pulled_id = match (&request.id, artifact_set.as_deref()) {
            (None, Some(set)) => self.library().set_suggested_id(set),
            _ => None,
        };
        let id = match request.id.or(pulled_id).or(checkpoint_id) {
            Some(id) => id,
            None => models::native_default_id(&format)
                .or_else(|| name.as_deref().and_then(models::default_id))
                .ok_or_else(|| {
                    invalid(
                        "model_id_required",
                        "No file name is recorded for this artifact. Provide an explicit id.",
                    )
                })?,
        };
        let id = if request.automatic {
            self.free_id(id).await
        } else {
            id
        };
        if id.trim().is_empty()
            || id.trim() != id
            || id.len() > 256
            || id.contains(',')
            || id.chars().any(char::is_control)
        {
            return Err(invalid(
                "invalid_model_id",
                "Model IDs must be nonempty literal text of at most 256 bytes without commas or surrounding whitespace.",
            )
            .into());
        }
        let engine = match request.engine.as_deref() {
            None => format.engine(),
            Some(name) => Engine::parse(name)
                .filter(|engine| format.engines().contains(engine))
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::CONFLICT,
                        "engine_format_mismatch",
                        format!(
                            "This model can run on {} only.",
                            format
                                .engines()
                                .into_iter()
                                .map(Engine::name)
                                .collect::<Vec<_>>()
                                .join(" or ")
                        ),
                    )
                })?,
        };
        if engine != Engine::LlamaCpp && companion_arguments.iter().any(|flag| flag == "--ple") {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_table_unsupported",
                format!(
                    "This model's n-gram table is a separate file, which only llama.cpp loads (--ple). {} can't run it; choose llama.cpp.",
                    engine.name()
                ),
            )
            .into());
        }
        let (snapshot, inventory) = self.host().await?;
        let packages = self.package_inventory().await?;
        let mut installed = crate::engines::installed_packages(&packages);
        installed.extend(Self::environment_packages(
            &self.environment_records().await,
        ));
        let choice = crate::engines::choose(
            engine,
            &inventory,
            &snapshot.report,
            &installed,
            request.backend.as_deref(),
        )
        .map_err(|error| match error {
            ChoiceError::NoUsableBackend => AddModelError::Api(ApiError::new(
                StatusCode::CONFLICT,
                "no_usable_backend",
                "Hardware detection found no available core backend for this engine.",
            )),
            ChoiceError::NotSelectable(_) => AddModelError::Api(ApiError::new(
                StatusCode::CONFLICT,
                "backend_not_selectable",
                "Automatic registration accepts only available core backends; experimental and system backends require an explicit registration.",
            )),
            ChoiceError::NotInstalled {
                backend,
                gpu_target,
                installable,
            } => AddModelError::NotInstalled(json!({
                "error": {
                    "code": "engine_not_installed",
                    "message": format!("Install the {} {backend} engine first with POST /juiced/engines/install.", engine.name()),
                    "type": "juiced_error",
                },
                "install": {
                    "engine": engine.name(), "backend": backend, "gpu_target": gpu_target,
                    "installable": installable, "expected_generation": packages["generation"],
                },
            })),
        })?;
        let estimate = match &format {
            gguf @ models::ModelFormat::Gguf { declared, shape }
                if crate::engines::memory::llama(
                    shape,
                    declared.architecture.as_deref(),
                    file_bytes,
                    projector_bytes,
                    table_bytes,
                    &crate::engines::memory::Plan::new(1, 1, choice.gpu),
                )
                .is_some() =>
            {
                let defaults = crate::engines::memory::LlamaDefaults::for_model(
                    shape,
                    declared.architecture.as_deref(),
                    (engine == Engine::LlamaCpp).then_some(choice.backend.as_str()),
                )
                .on_gpu(choice.gpu);
                let plan = |context| {
                    let mut plan = crate::engines::memory::Plan::new(context, 1, choice.gpu);
                    plan.mtp = defaults.mtp;
                    if gguf.pooled().is_some() {
                        plan.cache_ram_mib = Some(0);
                    }
                    if let Some(batch) = gguf.pooled_batch(context) {
                        plan.ubatch = batch;
                    }
                    plan
                };
                let share = self.auto_fit_share(&id);
                let context = crate::engines::memory::default_context(
                    gguf.trained_context(),
                    share,
                    |context| {
                        models::estimate_with(
                            &format,
                            file_bytes,
                            projector_bytes,
                            table_bytes,
                            Some(&plan(context)),
                        )
                        .breakdown
                        .map(|breakdown| breakdown.total())
                    },
                );
                models::estimate_with(
                    &format,
                    file_bytes,
                    projector_bytes,
                    table_bytes,
                    Some(&plan(context)),
                )
            }
            _ => models::estimate(
                &format,
                file_bytes.saturating_add(projector_bytes),
                models::context_tokens(&format),
            ),
        };
        let cpu_threads = snapshot
            .report
            .devices
            .cpu
            .as_ref()
            .and_then(|cpu| cpu.physical_cores.or(cpu.usable_threads));
        let mut registration = models::registration(&models::ProfileInputs {
            id: &id,
            model_file: &model_file,
            artifact: artifact.as_deref(),
            artifact_set: artifact_set.as_deref(),
            package: &choice.package,
            backend: &choice.backend,
            gpu: choice.gpu,
            cpu_threads,
            format: &format,
            estimate: &estimate,
            companion_arguments: &companion_arguments,
        });
        if engine.provider().python_environment() {
            self.environment_registration(&mut registration, &choice, &snapshot.report)
                .await?;
        }
        if engine == Engine::ExLlamaV3 {
            crate::exllamav3::registration(
                &mut registration,
                estimate
                    .context_tokens
                    .unwrap_or(models::DEFAULT_CONTEXT_TOKENS),
                crate::exllamav3::PARALLEL,
            );
        }
        if engine == Engine::Sglang
            && let models::ModelFormat::Transformers { checkpoint } = &format
        {
            let context = estimate
                .context_tokens
                .unwrap_or(models::DEFAULT_CONTEXT_TOKENS);
            let hint = format!("{id} {}", model_file.display());
            crate::sglang::registration(
                &mut registration,
                context,
                crate::sglang::PARALLEL,
                &crate::sglang::family_arguments(&checkpoint.architecture, Some(&hint)),
            );
        }
        if engine == Engine::IkLlamaCpp {
            crate::ik_llama::registration(&mut registration);
        }
        if engine == Engine::Ds4 {
            models::ds4_registration(&mut registration, estimate.context_tokens, file_bytes);
        }
        if engine == Engine::Strata {
            let mtp = matches!(&format, models::ModelFormat::Gguf { shape, .. }
                if shape.nextn_predict_layers.is_some_and(|layers| layers > 0));
            crate::strata::registration(
                &mut registration,
                estimate
                    .context_tokens
                    .unwrap_or(models::DEFAULT_CONTEXT_TOKENS),
                mtp,
            );
        }
        if engine == Engine::MistralRs {
            crate::mistralrs::registration(
                &mut registration,
                estimate.context_tokens,
                estimate.kv_bytes,
                &choice.backend,
            );
        }
        if choice.backend == crate::hrx::BACKEND
            && let Some(args) = registration["execution_profile"]["args"].as_array_mut()
        {
            args.extend(crate::hrx::DEVICE.map(|value| json!(value)));
        }
        let crate::config::Registration(mut spec) =
            serde_json::from_value(registration.clone()).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "automatic_profile_invalid",
                    "The automatically built execution profile was rejected by the registration schema.",
                )
            })?;
        spec.companions = in_place;
        if spec.execution_profile.adapter == crate::config::Provider::StableDiffusionCpp
            && let Some(repo) = self.model_repository(&spec).await
            && let Some(image) = crate::engines::recipes::image(&repo)
        {
            spec.execution_profile.args =
                crate::media::apply_image_defaults(&spec.execution_profile.args, image)?;
        }
        spec.launch_origin = crate::config::LaunchOrigin::of(&spec.execution_profile);
        {
            let config = self.config.lock().await;
            if config.admission.memory.mode == crate::admission::MemoryMode::Legacy
                && spec.resident_bytes > config.resident_budget_bytes
            {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "model_exceeds_memory_budget",
                    format!(
                        "Needs about {} of memory, more than the {} memory budget. Raise the budget under Loading policy.",
                        crate::disk::human(spec.resident_bytes),
                        crate::disk::human(config.resident_budget_bytes)
                    ),
                )
                .into());
            }
        }
        let mut view = self.register(spec).await?;
        if let Some(policy) = request.policy.filter(|policy| *policy != Policy::Disabled) {
            view = self.apply_policy(&id, policy, view.revision).await?;
        }
        Ok(json!({
            "schema_version": 1,
            "model": view,
            "engine": engine.name(),
            "backend": choice.backend,
            "package": choice.package,
            "reason": choice.reason,
            "format": format,
            "artifact_set": artifact_set,
            "companions": companions.iter().map(|companion| json!({"name": companion.name, "role": companion.role})).collect::<Vec<_>>(),
            "execution_profile": registration["execution_profile"],
            "estimate": estimate,
            "compatibility": "unqualified",
        }))
    }
}

/// TheNoise and sd.cpp both read split diffusion safetensors, so the caller picks; any other
/// named engine must be one that reads the detected format, such as ds4 or mistral.rs for GGUF.
fn select_engine(
    format: models::ModelFormat,
    engine: Option<&str>,
) -> Result<models::ModelFormat, ApiError> {
    let Some(name) = engine else {
        return Ok(format);
    };
    let engine = crate::engines::catalog::Engine::parse(name).ok_or_else(|| {
        invalid(
            "unknown_engine",
            "engine must name a Juiced engine such as sd.cpp or thenoise.",
        )
    })?;
    match (engine, format) {
        (
            crate::engines::catalog::Engine::TheNoise,
            models::ModelFormat::Diffusion {
                container: models::Container::Safetensors,
                architecture,
                ..
            },
        ) => Ok(models::ModelFormat::TheNoiseDiffusion { architecture }),
        (engine, format) if format.engines().contains(&engine) => Ok(format),
        (crate::engines::catalog::Engine::Strata, models::ModelFormat::Gguf { .. }) => {
            Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_architecture_unsupported",
                "Strata runs only Qwen3.6-35B-A3B GGUF files (architecture qwen35moe) and their fine-tunes.",
            ))
        }
        _ => Err(ApiError::new(
            StatusCode::CONFLICT,
            "engine_format_mismatch",
            "The named engine cannot run this model file.",
        )),
    }
}

pub(super) fn format_error(error: models::FormatError) -> ApiError {
    match error {
        models::FormatError::Invalid(models::COMPONENT_NOT_PRIMARY) => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            models::COMPONENT_NOT_PRIMARY,
            "This file is one network of a generation model. Add the model's main file (the ACE-Step DiT, the ThinkSound MMDiT or the TRELLIS ss_flow) with its companions as one set.",
        ),
        models::FormatError::Unavailable => ApiError::new(
            StatusCode::CONFLICT,
            "artifact_unavailable",
            "The artifact file could not be inspected.",
        ),
        models::FormatError::Unsupported => ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_model_format",
            "Juiced can't tell which engine runs this file.",
        ),
        models::FormatError::Invalid(code) => ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            code,
            "The model metadata is invalid or exceeds inspection limits.",
        ),
    }
}

/// The primary artifact and name of `set`, which must match `artifact` when one is given.
fn set_primary(
    store: &crate::artifacts::ArtifactStore,
    artifact: Option<String>,
    set: String,
) -> Result<(String, Option<String>, Option<String>), ApiError> {
    let view = store.artifact_set(&set).map_err(ApiError::from)?;
    let primary = view
        .specification
        .members
        .iter()
        .find(|member| member.name == view.specification.primary)
        .ok_or_else(|| ApiError::from(crate::artifacts::ArtifactError::SetBinding))?;
    if artifact.is_some_and(|artifact| artifact != primary.artifact) {
        return Err(ApiError::from(crate::artifacts::ArtifactError::SetBinding));
    }
    Ok((
        primary.artifact.clone(),
        Some(set),
        Some(primary.name.clone()),
    ))
}

/// A primary that anchors exactly one complete companion set adds that set; split shards
/// and ambiguous anchors stay explicit.
fn companion_set(
    store: &crate::artifacts::ArtifactStore,
    artifact: &str,
) -> Result<Option<String>, ApiError> {
    let digests = std::collections::BTreeSet::from([artifact.to_owned()]);
    let presence = store.presence(&digests).map_err(ApiError::from)?;
    let mut found = None;
    for id in presence.sets.get(artifact).into_iter().flatten() {
        let Ok(view) = store.artifact_set(id) else {
            continue;
        };
        let specification = &view.specification;
        let anchored = specification
            .members
            .iter()
            .any(|member| member.name == specification.primary && member.artifact == artifact);
        if anchored
            && view.members_present
            && specification.members.len() > 1
            && specification
                .members
                .iter()
                .all(|member| member.role != crate::artifacts::ArtifactRole::WeightShard)
        {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(id.clone());
        }
    }
    Ok(found)
}

fn not_published() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "engine_not_published",
        "This engine has no published release build. Import a locally built runtime package with POST /juiced/runtime-packages/import.",
    )
}

fn interrupted() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "model_add_interrupted",
        "Automatic registration was interrupted. Inspect the catalog before retrying.",
    )
}

impl Manager {
    /// Resolves the build `install_engine` would fetch, without fetching it. `arch` stands in
    /// for GPU detection so callers can check targets this host lacks.
    pub async fn engine_dry_run(
        &self,
        engine: Engine,
        backend: &str,
        arch: Option<&str>,
    ) -> Result<Value, ApiError> {
        let (snapshot, _) = self.host().await?;
        let host = &snapshot.report.host;
        let unresolved = |reason: &str| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "engine_build_unavailable",
                format!("No install metadata resolves for this recipe and backend ({reason})."),
            )
        };
        let (build, supported) = match arch {
            Some(arch) => {
                let candidates: Vec<&Build> = catalog::builds()
                    .filter(|build| {
                        build.engine == engine
                            && build.backend == backend
                            && build.os == host.os
                            && build.architecture == host.architecture
                    })
                    .collect();
                let family = catalog::rocm_asset_family(arch);
                match candidates.iter().find(|build| {
                    build.gpu_target.is_none()
                        || build.gpu_target == Some(arch)
                        || build.gpu_target == Some(family)
                }) {
                    Some(build) => (**build, true),
                    None => (
                        **candidates
                            .first()
                            .ok_or_else(|| unresolved("backend_unknown"))?,
                        false,
                    ),
                }
            }
            None => (
                catalog::resolve(engine, backend, &snapshot.report)
                    .map_err(|reason| unresolved(&format!("{reason:?}")))?,
                true,
            ),
        };
        Ok(json!({
            "engine": engine.name(), "backend": backend, "arch": arch.unwrap_or(""),
            "repo": build.repository, "version": build.tag, "filename": build.asset,
            "gpu_target": build.gpu_target,
            "url": self.engine_releases.archive_url(&build),
            "supports_split_archive": false, "supported": supported,
        }))
    }

    /// Removes every installed package of one engine backend that no registration uses.
    pub async fn uninstall_engine(
        self: &Arc<Self>,
        engine: Engine,
        backend: &str,
    ) -> Result<Value, ApiError> {
        self.remove_engine_builds(engine, backend, None, false)
            .await
    }

    /// Removes the installed builds of one engine backend, or only `package` when given. Builds
    /// a model still uses are refused with `engine_in_use`, as are builds a model can go back to
    /// unless `drop_rollback` is set.
    pub async fn remove_engine_builds(
        self: &Arc<Self>,
        engine: Engine,
        backend: &str,
        only: Option<&str>,
        drop_rollback: bool,
    ) -> Result<Value, ApiError> {
        if self
            .engine_jobs
            .views()
            .iter()
            .any(|job| !job_finished(job["state"].as_str()))
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_install_busy",
                "An engine installation is running. Wait for it to finish before removing one.",
            ));
        }
        if let Some(result) = self.uninstall_environments(engine, backend, only).await {
            return result;
        }
        let packages = self.package_inventory().await?;
        let targets: Vec<String> = crate::engines::installed_packages(&packages)
            .into_iter()
            .filter(|package| {
                package.engine == Some(engine)
                    && package.backend.as_deref() == Some(backend)
                    && only.is_none_or(|only| package.package == only)
            })
            .map(|package| package.package)
            .collect();
        if targets.is_empty() {
            return Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "engine_not_installed",
                format!("{} {backend} is not installed.", engine.recipe()),
            ));
        }
        let config = self.config.clone().lock_owned().await;
        let users_of =
            |package: fn(&crate::execution_profile::ExecutionProfile) -> Option<&str>| {
                config
                    .models
                    .iter()
                    .filter(|model| {
                        package(&model.execution_profile)
                            .is_some_and(|package| targets.iter().any(|target| target == package))
                    })
                    .map(|model| model.id.clone())
                    .collect::<Vec<String>>()
            };
        let users = users_of(crate::execution_profile::ExecutionProfile::runtime_package);
        if !users.is_empty() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_in_use",
                format!(
                    "Delete or re-point the models that use this backend first: {}.",
                    users.join(", ")
                ),
            ));
        }
        let rollbacks =
            users_of(crate::execution_profile::ExecutionProfile::previous_runtime_package);
        if !rollbacks.is_empty() && !drop_rollback {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_in_use",
                format!(
                    "Kept so these models can go back to it: {}. Set drop_rollback to remove it anyway.",
                    rollbacks.join(", ")
                ),
            ));
        }
        if rollbacks.is_empty() {
            drop(config);
        } else {
            self.drop_rollbacks(config, &rollbacks).await?;
        }
        let store = self.runtime_packages.get().cloned().ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "runtime_packages_unavailable",
                "Installed engine storage is unavailable.",
            )
        })?;
        let removed = tokio::task::spawn_blocking(move || {
            let mut freed = 0u64;
            let mut removed = Vec::new();
            for package in targets {
                let generation = store
                    .inventory()
                    .ok()
                    .and_then(|inventory| inventory["generation"].as_u64())
                    .unwrap_or_default();
                freed += store
                    .remove(&package, generation)
                    .map_err(|error| (error, removed.clone()))?;
                removed.push(package);
            }
            Ok::<_, (crate::runtime_packages::Error, Vec<String>)>((removed, freed))
        })
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "engine_uninstall_interrupted",
                "Engine removal was interrupted. Review GET /juiced/engines before retrying.",
            )
        })?;
        match removed {
            Ok((removed, freed)) => Ok(json!({
                "engine": engine.name(), "backend": backend,
                "removed_packages": removed, "freed_bytes": freed,
            })),
            Err((error, removed)) => Err(ApiError::new(
                if error.reason() == "package_in_use" {
                    StatusCode::CONFLICT
                } else {
                    StatusCode::INTERNAL_SERVER_ERROR
                },
                "engine_uninstall_failed",
                format!(
                    "Engine removal stopped ({}) after removing {} package(s). Retry to finish.",
                    error.reason(),
                    removed.len()
                ),
            )),
        }
    }

    /// Forgets the previous build of `models`, whether they are loaded or not.
    async fn drop_rollbacks(
        self: &Arc<Self>,
        config: tokio::sync::OwnedMutexGuard<Config>,
        models: &[String],
    ) -> Result<(), ApiError> {
        let mut next = config.clone();
        next.generation = next.generation.checked_add(1).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "revision_exhausted",
                "The configuration generation cannot advance.",
            )
        })?;
        for model in &mut next.models {
            if models.contains(&model.id)
                && let Some(current) = model.execution_profile.runtime_package().map(str::to_owned)
            {
                model
                    .execution_profile
                    .select_runtime_package(current, None)
                    .map_err(|message| {
                        ApiError::new(StatusCode::CONFLICT, "invalid_runtime_revision", message)
                    })?;
            }
        }
        let outcome = self
            .publish_configuration(config, next, publication::Effect::ConfigOnly)
            .await?;
        for id in models {
            if let Ok(worker) = self.worker(id) {
                worker.spec.execution_profile.drop_rollback();
            }
        }
        if outcome.warning {
            self.verify_storage().await?;
        }
        Ok(())
    }

    pub fn cancel_engine_install(&self, id: &str) -> Result<Value, ApiError> {
        let job = self.engine_jobs.find(id).ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "engine_job_not_found",
                "This engine install is no longer listed.",
            )
        })?;
        if !job.cancel() {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "engine_install_finishing",
                "This engine install has finished or is saving its files, so it can't be cancelled.",
            ));
        }
        Ok(json!({"job": job.view()}))
    }

    /// Moves every model that runs on `from_package` to `to_package`. A loaded or Hot model
    /// restarts on the new build; one that fails to start goes back to the build it left and
    /// is reported in `restart_failed`.
    /// A model serving requests is retried until it is idle, then reported in `skipped`.
    pub async fn switch_engine_models(
        self: &Arc<Self>,
        request: EngineSwitch,
    ) -> Result<Value, ApiError> {
        if request.from_package == request.to_package {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "engine_switch_same",
                "Choose a different build to move the models to.",
            ));
        }
        let models: Vec<String> = self
            .config
            .lock()
            .await
            .models
            .iter()
            .filter(|model| {
                model.execution_profile.runtime_package() == Some(request.from_package.as_str())
            })
            .map(|model| model.id.clone())
            .collect();
        let mut reply = self.move_engine_models(models, &request.to_package).await;
        reply["from_package"] = json!(request.from_package);
        Ok(reply)
    }

    /// Moves `models` to `to_package`. A model that does not start there goes back to the
    /// build it ran on.
    pub(super) async fn move_engine_models(
        self: &Arc<Self>,
        models: Vec<String>,
        to_package: &str,
    ) -> Value {
        let mut moved = Vec::new();
        let mut skipped = Vec::new();
        let mut restart_failed = Vec::new();
        for id in models {
            let mut attempts = 0;
            let result = loop {
                attempts += 1;
                let revision = match self.runtime_selection(&id).await {
                    Ok(selection) => selection["revision"].as_u64().unwrap_or_default(),
                    Err(error) => break Err(error),
                };
                match self
                    .move_runtime(id.clone(), revision, to_package.to_owned())
                    .await
                {
                    Err(error)
                        if matches!(error.code, "worker_busy" | "preparation_pending")
                            && !self.shutting_down.load(Ordering::Acquire) =>
                    {
                        if attempts == MOVE_BUSY_ATTEMPTS {
                            break Err(ApiError::new(
                                StatusCode::CONFLICT,
                                "worker_busy",
                                "The model stayed busy, so it keeps its build. Move it later.",
                            ));
                        }
                        tokio::time::sleep(MOVE_BUSY_RETRY).await;
                    }
                    other => break other,
                }
            };
            match result {
                Ok(view) => {
                    if let Some(error) = view.get("restart_error") {
                        let restored = self.return_runtime(&id).await;
                        self.logs.service(
                            crate::logs::Level::Warning,
                            &format!(
                                "{id} did not start on its new engine build ({}) and {}.",
                                error["code"].as_str().unwrap_or("unknown"),
                                if restored {
                                    "went back to the one before"
                                } else {
                                    "could not go back to the one before"
                                }
                            ),
                        );
                        restart_failed.push(json!({
                            "model": id, "code": error["code"], "message": error["message"],
                            "restored": restored,
                        }));
                        if restored {
                            continue;
                        }
                    }
                    moved.push(id);
                }
                Err(error) => {
                    skipped.push(json!({"model": id, "code": error.code, "message": error.message}))
                }
            }
        }
        json!({
            "to_package": to_package,
            "moved": moved, "skipped": skipped, "restart_failed": restart_failed,
        })
    }

    /// One engine installation job, for callers that wait on `install_engine`.
    pub fn engine_job(&self, id: &str) -> Option<Value> {
        self.engine_jobs
            .views()
            .into_iter()
            .find(|job| job["id"] == id)
    }
}
