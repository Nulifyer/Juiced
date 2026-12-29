use super::*;
use crate::engines::{
    catalog::{self, Build},
    upstream,
};
use serde_json::Value;
use std::collections::BTreeSet;

const PASSES: u32 = 3;
const PASS_RETRY: Duration = Duration::from_secs(5 * 60);
const JOB_POLL: Duration = Duration::from_millis(500);
const BUSY_RETRY: Duration = Duration::from_secs(60);
const BUSY_ROUNDS: u32 = 60;

/// `JUICED_ENGINE_UPDATES=manual` leaves updates to the operator. The older variable had the
/// same meaning.
fn automatic() -> bool {
    ["JUICED_ENGINE_UPDATES", "JUICED_ENGINE_UPDATE_CHECKS"]
        .into_iter()
        .all(|name| std::env::var(name).as_deref() != Ok("manual"))
}

impl Manager {
    /// Moves installed engines to the builds this version of Juiced pins, so updating Juiced
    /// updates its engines. Runs after Hot models have loaded: each keeps answering on its
    /// old build until the new one is ready.
    pub async fn update_engines(self: &Arc<Self>) {
        if !automatic() {
            return;
        }
        for pass in 1..=PASSES {
            if self.config.lock().await.artifact_source_policy
                == crate::artifacts::SourcePolicy::Offline
            {
                return;
            }
            let mut failed = false;
            match self.engines_behind().await {
                Ok(builds) => {
                    for build in builds {
                        if let Err(error) = self.update_engine(&build).await {
                            failed = true;
                            self.logs.service(
                                crate::logs::Level::Warning,
                                &format!(
                                    "{} {} did not update to {}: {error}.",
                                    build.engine.name(),
                                    build.backend,
                                    catalog::release_tag(&build)
                                ),
                            );
                        }
                    }
                }
                Err(_) => failed = true,
            }
            if !failed || pass == PASSES || self.shutting_down.load(Ordering::Acquire) {
                return;
            }
            tokio::time::sleep(PASS_RETRY).await;
        }
    }

    async fn installed_engines(&self) -> Result<(u64, Vec<crate::engines::Installed>), ApiError> {
        let packages = self.package_inventory().await?;
        let mut installed = crate::engines::installed_packages(&packages);
        installed.extend(Self::environment_packages(
            &self.environment_records().await,
        ));
        Ok((
            packages["generation"].as_u64().unwrap_or_default(),
            installed,
        ))
    }

    /// The pinned build of every installed engine backend whose installed builds are all older.
    async fn engines_behind(&self) -> Result<Vec<Build>, ApiError> {
        let (snapshot, _) = self.host().await?;
        let (_, installed) = self.installed_engines().await?;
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
            .filter(|build| {
                let mut same = installed
                    .iter()
                    .filter(|package| same_build(package, build))
                    .peekable();
                same.peek().is_some()
                    && same.all(|package| {
                        package
                            .tag
                            .as_deref()
                            .is_none_or(|tag| upstream::behind(catalog::release_tag(build), tag))
                    })
            })
            .collect())
    }

    async fn update_engine(self: &Arc<Self>, build: &Build) -> Result<(), String> {
        let (generation, installed) = self
            .installed_engines()
            .await
            .map_err(|error| error.code.to_owned())?;
        let previous: Vec<String> = installed
            .into_iter()
            .filter(|package| same_build(package, build))
            .map(|package| package.package)
            .collect();
        let (_, started) = self
            .install_engine(EngineInstall {
                engine: build.engine.name().into(),
                backend: build.backend.into(),
                expected_generation: generation,
            })
            .await
            .map_err(|error| error.code.to_owned())?;
        let Some(id) = started["job"]["id"].as_str() else {
            return Ok(());
        };
        let job = loop {
            let job = self
                .engine_job(id)
                .ok_or_else(|| "engine_install_interrupted".to_owned())?;
            match job["state"].as_str() {
                Some("complete") => break job,
                Some("failed") => {
                    return Err(job["error"].as_str().unwrap_or("engine_install").to_owned());
                }
                _ => tokio::time::sleep(JOB_POLL).await,
            }
        };
        let package = job["package"].as_str().unwrap_or_default().to_owned();
        self.logs.service(
            crate::logs::Level::Info,
            &format!(
                "Updated {} {} to {}.",
                build.engine.name(),
                build.backend,
                catalog::release_tag(build)
            ),
        );
        if job["skipped_models"]
            .as_array()
            .is_some_and(|models| busy(models))
        {
            self.move_busy_models(&previous, &package).await;
        }
        // A build that a model runs on, or ran on before this update, is refused here and stays.
        for old in previous.iter().filter(|old| **old != package) {
            let _ = self
                .remove_engine_builds(build.engine, build.backend, Some(old))
                .await;
        }
        Ok(())
    }

    async fn move_busy_models(self: &Arc<Self>, previous: &[String], package: &str) {
        for _ in 0..BUSY_ROUNDS {
            tokio::time::sleep(BUSY_RETRY).await;
            let mut waiting = false;
            for from_package in previous.iter().filter(|previous| *previous != package) {
                if let Ok(reply) = self
                    .switch_engine_models(EngineSwitch {
                        from_package: from_package.clone(),
                        to_package: package.to_owned(),
                    })
                    .await
                {
                    waiting |= reply["skipped"]
                        .as_array()
                        .is_some_and(|models| busy(models));
                }
            }
            if !waiting || self.shutting_down.load(Ordering::Acquire) {
                return;
            }
        }
    }
}

fn same_build(package: &crate::engines::Installed, build: &Build) -> bool {
    package.installed
        && package.engine == Some(build.engine)
        && package.backend.as_deref() == Some(build.backend)
        && package.gpu_target.as_deref() == build.gpu_target
}

fn busy(models: &[Value]) -> bool {
    models.iter().any(|model| model["code"] == "worker_busy")
}
