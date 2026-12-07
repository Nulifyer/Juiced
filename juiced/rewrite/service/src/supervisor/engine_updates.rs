use super::*;
use crate::engines::{
    catalog::{self, Build, Engine},
    download,
    upstream::{self, Listing, Source, Update},
};
use serde_json::{Value, json};

/// How long a check stays current before the engine list starts another in the background.
const FRESH: Duration = Duration::from_secs(6 * 60 * 60);

type Key = (Engine, &'static str, Option<&'static str>, &'static str);
/// Updates found, and the sources that could not be read.
type Found = (Vec<(Key, Update)>, Vec<String>);

fn key(build: &Build) -> Key {
    (
        build.engine,
        build.backend,
        build.gpu_target,
        build.architecture,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineUpdateCheck {
    /// One engine's name, or `all`.
    pub engine: String,
}

#[derive(Default)]
struct State {
    checked_unix_ms: Option<u64>,
    checked: Option<Instant>,
    checking: bool,
    updates: Vec<(Key, Update)>,
    failed: Vec<String>,
}

/// The newest upstream release of each engine build this host can run, from the last check.
#[derive(Default)]
pub struct EngineUpdates {
    state: Mutex<State>,
}

impl EngineUpdates {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// A newer upstream release of `build`, when the last check found one.
    pub(super) fn newer(&self, build: &Build) -> Option<Update> {
        let wanted = key(build);
        self.lock()
            .updates
            .iter()
            .find(|(key, update)| *key == wanted && upstream::differs(build, update))
            .map(|(_, update)| update.clone())
    }

    pub(super) fn view(&self) -> Value {
        let state = self.lock();
        json!({
            "checked_at_unix_ms": state.checked_unix_ms,
            "checking": state.checking,
            "failed_repositories": state.failed,
        })
    }

    /// Claims the next check; `false` while one runs or, unless `forced`, the last is fresh.
    fn begin(&self, forced: bool) -> bool {
        let mut state = self.lock();
        if state.checking || (!forced && state.checked.is_some_and(|at| at.elapsed() < FRESH)) {
            return false;
        }
        state.checking = true;
        true
    }

    fn finish(&self, result: Option<Found>) {
        let mut state = self.lock();
        state.checking = false;
        if let Some((updates, failed)) = result {
            state.updates = updates;
            state.failed = failed;
        }
        state.checked = Some(Instant::now());
        state.checked_unix_ms = Some(unix_time_ms());
    }
}

/// Automatic checks are on unless `JUICED_ENGINE_UPDATE_CHECKS=manual`; the operator can
/// always check from the Engines page.
fn automatic() -> bool {
    std::env::var("JUICED_ENGINE_UPDATE_CHECKS").as_deref() != Ok("manual")
}

impl Manager {
    /// Reads the newest releases of the engine builds this host can run from their upstream
    /// projects. Builds whose project is unreachable keep their last known state.
    pub async fn check_engine_updates(
        self: &Arc<Self>,
        request: EngineUpdateCheck,
    ) -> Result<Value, ApiError> {
        let only = match request.engine.as_str() {
            "all" => None,
            name => Some(Engine::parse(name).ok_or_else(|| {
                ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "unknown_engine",
                    "Name an engine from GET /juiced/engines, or all.",
                )
            })?),
        };
        let policy = self.config.lock().await.artifact_source_policy;
        if policy == crate::artifacts::SourcePolicy::Offline {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "engine_source_offline",
                "The artifact source policy is offline; engine update checks are disabled.",
            ));
        }
        if !self.engine_updates.begin(true) {
            return Ok(self.engine_updates.view());
        }
        let result = self.read_upstream(policy, only).await;
        self.engine_updates.finish(result.ok());
        Ok(self.engine_updates.view())
    }

    /// Starts a background check when automatic checks are on and the last one is stale.
    pub async fn refresh_engine_updates(self: &Arc<Self>) {
        let policy = self.config.lock().await.artifact_source_policy;
        if policy == crate::artifacts::SourcePolicy::Offline
            || !automatic()
            || !self.engine_updates.begin(false)
        {
            return;
        }
        let manager = self.clone();
        tokio::spawn(async move {
            let result = manager.read_upstream(policy, None).await;
            manager.engine_updates.finish(result.ok());
        });
    }

    async fn read_upstream(
        &self,
        policy: crate::artifacts::SourcePolicy,
        only: Option<Engine>,
    ) -> Result<Found, ApiError> {
        let (snapshot, _) = self.host().await?;
        let mut builds: Vec<(Build, Source)> = Vec::new();
        for build in catalog::builds().filter(|build| only.is_none_or(|only| build.engine == only))
        {
            if builds
                .iter()
                .any(|(known, _)| known.engine == build.engine && known.backend == build.backend)
            {
                continue;
            }
            if let Ok(resolved) = catalog::resolve(build.engine, build.backend, &snapshot.report)
                && let Some(source) = upstream::source(&resolved)
            {
                builds.push((resolved, source));
            }
        }
        let mut sources: Vec<Source> = builds.iter().map(|(_, source)| *source).collect();
        sources.sort_unstable();
        sources.dedup();
        let releases = &self.engine_releases;
        let listings = futures_util::future::join_all(sources.iter().map(|source| async move {
            match source {
                Source::Github(repository) => {
                    download::releases(&upstream::releases_url(&releases.api, repository), policy)
                        .await
                        .map(Listing::Github)
                }
                Source::Pypi(package) => {
                    download::pypi(&upstream::pypi_url(&releases.pypi, package), policy)
                        .await
                        .map(Listing::Pypi)
                }
                Source::Registry(_, repository) => {
                    download::image_tags(&releases.registry, repository, policy)
                        .await
                        .map(Listing::Registry)
                }
            }
        }))
        .await;
        let mut updates = Vec::new();
        let mut failed = Vec::new();
        for (source, listing) in sources.iter().zip(listings) {
            let Ok(listing) = listing else {
                failed.push(source.name());
                continue;
            };
            for (build, _) in builds.iter().filter(|(_, from)| from == source) {
                let update = match (&listing, build.image) {
                    (Listing::Registry(tags), Some(image)) => {
                        let Some(tag) = upstream::newest_tag(build, tags) else {
                            continue;
                        };
                        match download::image_manifest(
                            &releases.registry,
                            image.repository,
                            &tag,
                            policy,
                        )
                        .await
                        {
                            Ok(manifest) => upstream::image_update(build, &tag, &manifest),
                            Err(_) => {
                                if !failed.contains(&source.name()) {
                                    failed.push(source.name());
                                }
                                None
                            }
                        }
                    }
                    (listing, _) => upstream::newer(build, listing),
                };
                if let Some(update) = update {
                    updates.push((key(build), update));
                }
            }
        }
        // Builds this check did not read, or whose source failed, keep what the previous
        // check found for them.
        let previous = self.engine_updates.lock().updates.clone();
        updates.extend(previous.into_iter().filter(|((engine, backend, ..), _)| {
            !builds.iter().any(|(build, source)| {
                build.engine == *engine
                    && build.backend == *backend
                    && !failed.contains(&source.name())
            })
        }));
        Ok((updates, failed))
    }
}
