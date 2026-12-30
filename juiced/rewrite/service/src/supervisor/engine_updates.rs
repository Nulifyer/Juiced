use super::*;
use crate::engines::{
    Installed,
    catalog::{self, Build},
    upstream,
};
use std::collections::BTreeSet;

const INSTALL_PASSES: u32 = 3;
const INSTALL_RETRY: Duration = Duration::from_secs(5 * 60);
const JOB_POLL: Duration = Duration::from_millis(500);
const MOVE_ROUNDS: u32 = 60;
const MOVE_RETRY: Duration = Duration::from_secs(60);
/// Install failures that another try can fix. The rest would download the same archive again
/// only to fail the same way.
const PASSING_FAILURES: &[&str] = &[
    "engine_network",
    "engine_download_deadline",
    "engine_source_status",
    "engine_install_busy",
    "engine_install_interrupted",
    "manifest_revision_conflict",
    "runtime_import_busy",
    "runtime_import_paused",
];

/// `JUICED_ENGINE_UPDATES=manual` leaves updates to the operator. The older variable had the
/// same meaning.
fn automatic() -> bool {
    ["JUICED_ENGINE_UPDATES", "JUICED_ENGINE_UPDATE_CHECKS"]
        .into_iter()
        .all(|name| std::env::var(name).as_deref() != Ok("manual"))
}

/// One installed engine backend: the build this Juiced pins and what is installed of it.
struct Installation {
    build: Build,
    /// The installed build of the pinned release or a later one.
    current: Option<String>,
    older: Vec<String>,
}

impl Manager {
    /// Moves installed engines to the builds this version of Juiced pins, so updating Juiced
    /// updates its engines. Runs after Hot models have loaded, so they answer on their old
    /// build while the new one downloads. A later start finishes what this one could not.
    pub async fn update_engines(self: &Arc<Self>) {
        if !automatic() {
            return;
        }
        for pass in 1..=INSTALL_PASSES {
            if !self.install_pinned_engines().await || pass == INSTALL_PASSES {
                break;
            }
            tokio::time::sleep(INSTALL_RETRY).await;
        }
        for round in 1..=MOVE_ROUNDS {
            if !self.finish_engine_moves().await || round == MOVE_ROUNDS {
                break;
            }
            tokio::time::sleep(MOVE_RETRY).await;
        }
    }

    /// The installed engines that update with Juiced. A model on a Python environment is bound
    /// to its interpreter and cannot be moved, so those stay with the operator.
    async fn installations(&self) -> Result<Vec<Installation>, ApiError> {
        let (snapshot, _) = self.host().await?;
        let installed = crate::engines::installed_packages(&self.package_inventory().await?);
        let backends: BTreeSet<_> = installed
            .iter()
            .filter(|package| package.installed)
            .filter_map(|package| Some((package.engine?, package.backend.clone()?)))
            .collect();
        Ok(backends
            .into_iter()
            .filter_map(|(engine, backend)| {
                catalog::resolve(engine, &backend, &snapshot.report).ok()
            })
            .filter(|build| build.environment.is_none())
            .filter_map(|build| {
                let (older, current): (Vec<&Installed>, Vec<_>) = installed
                    .iter()
                    .filter(|package| {
                        package.installed
                            && package.engine == Some(build.engine)
                            && package.backend.as_deref() == Some(build.backend)
                            && package.gpu_target.as_deref() == build.gpu_target
                            && package.tag.is_some()
                    })
                    .partition(|package| {
                        package
                            .tag
                            .as_deref()
                            .is_some_and(|tag| upstream::behind(catalog::release_tag(&build), tag))
                    });
                (!older.is_empty()).then(|| Installation {
                    build,
                    current: current.last().map(|package| package.package.clone()),
                    older: older
                        .into_iter()
                        .map(|package| package.package.clone())
                        .collect(),
                })
            })
            .collect())
    }

    /// Installs the pinned build of every engine that has only older ones. True when a failure
    /// is worth another try.
    async fn install_pinned_engines(self: &Arc<Self>) -> bool {
        if self.config.lock().await.artifact_source_policy
            == crate::artifacts::SourcePolicy::Offline
        {
            return false;
        }
        let Ok(installations) = self.installations().await else {
            return true;
        };
        let mut retry = false;
        for Installation { build, .. } in installations
            .into_iter()
            .filter(|installation| installation.current.is_none())
        {
            let name = format!("{} {}", build.engine.name(), build.backend);
            let tag = catalog::release_tag(&build);
            match self.install_pinned(&build).await {
                Ok(()) => self.logs.service(
                    crate::logs::Level::Info,
                    &format!("Updated {name} to {tag}."),
                ),
                Err(code) => {
                    retry |= PASSING_FAILURES.contains(&code.as_str());
                    self.logs.service(
                        crate::logs::Level::Warning,
                        &format!("{name} did not update to {tag}: {code}."),
                    );
                }
            }
        }
        retry
    }

    async fn install_pinned(self: &Arc<Self>, build: &Build) -> Result<(), String> {
        let packages = self
            .package_inventory()
            .await
            .map_err(|error| error.code.to_owned())?;
        let (_, started) = self
            .install_engine(EngineInstall {
                engine: build.engine.name().into(),
                backend: build.backend.into(),
                expected_generation: packages["generation"].as_u64().unwrap_or_default(),
            })
            .await
            .map_err(|error| error.code.to_owned())?;
        let Some(id) = started["job"]["id"].as_str() else {
            return Ok(());
        };
        loop {
            let job = self
                .engine_job(id)
                .ok_or_else(|| "engine_install_interrupted".to_owned())?;
            match job["state"].as_str() {
                Some("complete") => return Ok(()),
                Some("cancelled") => return Err("cancelled".to_owned()),
                Some("failed") => {
                    return Err(job["error"].as_str().unwrap_or("engine_install").to_owned());
                }
                _ => tokio::time::sleep(JOB_POLL).await,
            }
        }
    }

    /// Moves the models an update left on an older build and removes the builds nothing uses.
    /// True while a model is too busy to move.
    async fn finish_engine_moves(self: &Arc<Self>) -> bool {
        let Ok(installations) = self.installations().await else {
            return true;
        };
        let mut waiting = false;
        for Installation {
            build,
            current,
            older,
        } in installations
        {
            let Some(current) = current else {
                continue;
            };
            // A model whose previous build is the current one was put back, by the operator or
            // because it did not start there.
            let left: Vec<String> = self
                .config
                .lock()
                .await
                .models
                .iter()
                .filter(|model| {
                    let profile = &model.execution_profile;
                    profile
                        .runtime_package()
                        .is_some_and(|package| older.iter().any(|old| old == package))
                        && profile.previous_runtime_package() != Some(current.as_str())
                })
                .map(|model| model.id.clone())
                .collect();
            if !left.is_empty() {
                let reply = self.move_engine_models(left, &current).await;
                waiting |= reply["skipped"].as_array().is_some_and(|models| {
                    models.iter().any(|model| model["code"] == "worker_busy")
                });
            }
            // A build that a model runs on, or ran on before, is refused here and stays.
            for old in &older {
                let _ = self
                    .remove_engine_builds(build.engine, build.backend, Some(old), false)
                    .await;
            }
        }
        waiting
    }
}
