use super::*;
use crate::{
    config::Provider,
    engine_support::{Failure, Kind},
    engines::catalog::{self, Engine},
};
use serde_json::{Value, json};

const LOG_LINES: usize = 400;
/// Output capture runs on its own threads, so the engine's last lines may land just after it
/// exits.
const LOG_SETTLE: Duration = Duration::from_millis(600);

fn gguf_engine(adapter: Provider) -> bool {
    matches!(
        adapter,
        Provider::LlamaCpp | Provider::IkLlamaCpp | Provider::MistralRs
    )
}

fn display(engine: &str) -> String {
    Engine::parse(engine).map_or_else(
        || engine.to_owned(),
        |engine| engine.info().display.to_owned(),
    )
}

/// The files and launch arguments a model-scoped refusal was recorded against: the model
/// file (its size and time too, for a file Juiced does not store by digest), its stored
/// artifacts, its arguments with launch options and tuning, and its companions.
fn launch_identity(spec: &crate::config::ModelSpec) -> String {
    use sha2::{Digest, Sha256};
    let stamp = std::fs::metadata(&spec.model_file).ok().map(|metadata| {
        (
            metadata.len(),
            metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|time| time.as_nanos()),
        )
    });
    let arguments = spec
        .execution_profile
        .resolved_arguments()
        .map(|(template, _)| template.arguments().to_vec())
        .unwrap_or_else(|_| spec.execution_profile.args.clone());
    let identity = json!([
        spec.model_file,
        stamp,
        spec.artifact,
        spec.artifact_set,
        arguments,
        spec.current_tuning(),
        spec.juiced_defaults,
        spec.adapter_scale,
        spec.companions,
    ]);
    format!("{:x}", Sha256::digest(identity.to_string().as_bytes()))
}

/// Engines an operator can pick for the same GGUF files instead of `engine`, which run
/// `architecture`.
fn alternatives(engine: Engine, architecture: Option<&str>) -> impl Iterator<Item = Engine> {
    let base = engine.alternative_to().unwrap_or(engine);
    Engine::all().filter(move |candidate| {
        *candidate != engine
            && (*candidate == base || candidate.alternative_to() == Some(base))
            && candidate.architectures().is_none_or(|known| {
                architecture.is_some_and(|architecture| known.contains(&architecture))
            })
    })
}

impl Manager {
    /// The failure this model's engine build recorded for its architecture, or for this model
    /// as it launches now.
    pub(super) fn known_engine_failure(&self, worker: &Worker) -> Option<Failure> {
        let package = worker.spec.execution_profile.runtime_package()?;
        if !gguf_engine(worker.spec.execution_profile.adapter)
            || !self.engine_support.has_package(package)
        {
            return None;
        }
        let architecture = self.engine_support.architecture(&worker.spec.model_file);
        self.engine_support.lookup(
            package,
            architecture.as_deref(),
            &worker.spec.id,
            &launch_identity(&worker.spec),
        )
    }

    /// Reads why a GGUF engine exited during its load; records a refusal it recognises.
    pub(super) async fn diagnose_engine_failure(
        &self,
        worker: &Worker,
        generation: u64,
    ) -> Option<Failure> {
        let adapter = worker.spec.execution_profile.adapter;
        if !gguf_engine(adapter) {
            return None;
        }
        let started = Instant::now();
        let diagnosis = loop {
            let lines = self
                .logs
                .worker_lines(&worker.record_model, generation, LOG_LINES);
            if let Some(diagnosis) = crate::engine_support::classify(&lines) {
                break diagnosis;
            }
            if started.elapsed() >= LOG_SETTLE {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let package = worker.spec.execution_profile.runtime_package();
        let installed = match package {
            Some(package) => self.package_inventory().await.ok().and_then(|inventory| {
                crate::engines::installed_packages(&inventory)
                    .into_iter()
                    .find(|installed| installed.package == package)
            }),
            None => None,
        };
        let engine = installed
            .as_ref()
            .and_then(|installed| installed.engine)
            .or_else(|| adapter.implementation_id().and_then(Engine::parse));
        let architecture = if diagnosis.kind == Kind::Architecture {
            Some(diagnosis.detail.clone())
        } else {
            self.engine_support.architecture(&worker.spec.model_file)
        };
        let failure = Failure {
            engine: engine
                .map_or_else(|| "llama.cpp".to_owned(), |engine| engine.name().to_owned()),
            backend: installed
                .as_ref()
                .and_then(|installed| installed.backend.clone()),
            package: package.unwrap_or_default().to_owned(),
            version: installed.and_then(|installed| installed.tag),
            architecture,
            kind: diagnosis.kind,
            detail: diagnosis.detail,
            line: diagnosis.line,
            model: worker.spec.id.clone(),
            launch: Some(launch_identity(&worker.spec)),
            failed_at_unix_ms: unix_time_ms(),
        };
        self.logs.service(
            crate::logs::Level::Warning,
            &format!(
                "Worker {}: {}",
                worker.spec.id,
                failure.message(&display(&failure.engine))
            ),
        );
        if package.is_some() {
            self.engine_support
                .record(failure.clone(), self.config_root.as_ref());
        }
        Some(failure)
    }

    /// The refusal, with what the update source offers: a newer build of the same engine, the
    /// build this release of Juiced was tested with, and other engines for the same files.
    pub(super) async fn engine_support_offer(&self, failure: &Failure) -> Value {
        let engine = Engine::parse(&failure.engine);
        let architecture = failure.architecture.as_deref();
        let mut update = Value::Null;
        let mut tested = Value::Null;
        let mut others = Vec::new();
        if let Ok((snapshot, inventory)) = self.host().await {
            if let (Some(engine), Some(backend)) = (engine, failure.backend.as_deref())
                && let Ok(pinned) = catalog::resolve(engine, backend, &snapshot.report)
            {
                let pinned_tag = catalog::release_tag(&pinned);
                tested = json!(pinned_tag);
                let newest = self
                    .engine_updates
                    .newer(&pinned)
                    .map_or_else(|| pinned_tag.to_owned(), |update| update.tag);
                let newer = failure.version.as_deref().is_none_or(|installed| {
                    newest != installed
                        && crate::engines::upstream::later(&newest, installed) != Some(false)
                });
                if newer {
                    update = json!({"tag": newest, "tested": newest == pinned_tag});
                }
            }
            if let Some(engine) = engine {
                let installed = self
                    .package_inventory()
                    .await
                    .map(|inventory| crate::engines::installed_packages(&inventory))
                    .unwrap_or_default();
                let offered = crate::engines::installable_offering(
                    &inventory,
                    &snapshot.report,
                    &installed,
                    &|build| self.engine_updates.newer(build),
                );
                for candidate in alternatives(engine, architecture) {
                    let builds: Vec<_> = installed
                        .iter()
                        .filter(|package| package.installed && package.engine == Some(candidate))
                        .collect();
                    let refused = !builds.is_empty()
                        && builds.iter().all(|package| {
                            self.engine_support
                                .lookup(
                                    &package.package,
                                    architecture,
                                    &failure.model,
                                    failure.launch.as_deref().unwrap_or_default(),
                                )
                                .is_some()
                        });
                    let installable = offered.iter().any(|row| {
                        row.engine == candidate
                            && row.availability == Some(crate::hardware::Availability::Available)
                    });
                    if !refused && (!builds.is_empty() || installable) {
                        others.push(json!({
                            "engine": candidate.name(),
                            "display": candidate.info().display,
                            "installed": !builds.is_empty(),
                        }));
                    }
                }
            }
        }
        let checked = self.engine_updates.view()["checked_at_unix_ms"].is_u64();
        let mut message = failure.message(&display(&failure.engine));
        if update.is_null() && checked {
            message = failure.reason(&display(&failure.engine));
            message.push_str(" No newer build is published.");
            if let Some(other) = others.first() {
                message.push_str(&format!(
                    " {} can also run this model's files.",
                    other["display"].as_str().unwrap_or_default()
                ));
            }
        }
        json!({
            "engine": failure.engine,
            "display": display(&failure.engine),
            "backend": failure.backend,
            "package": failure.package,
            "version": failure.version,
            "architecture": failure.architecture,
            "kind": failure.kind,
            "detail": failure.detail,
            "log_line": failure.line,
            "model": failure.model,
            "failed_at_unix_ms": failure.failed_at_unix_ms,
            "message": message,
            "update": update,
            "tested_tag": tested,
            "updates_checked": checked,
            "alternatives": others,
        })
    }

    pub(super) async fn engine_unsupported(&self, failure: &Failure) -> ApiError {
        let offer = self.engine_support_offer(failure).await;
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "engine_unsupported_model",
            offer["message"].as_str().unwrap_or_default().to_owned(),
        )
    }

    pub(super) async fn engine_support_overlay(&self, worker: &Worker, view: &mut ModelView) {
        if let Some(failure) = self.known_engine_failure(worker) {
            view.engine_support = Some(self.engine_support_offer(&failure).await);
        }
    }

    /// Forgets an engine backend's recorded refusals once a newer build of it installs.
    pub(super) fn engine_updated(&self, engine: Engine, backend: &str) {
        self.engine_support
            .forget_backend(engine.name(), backend, self.config_root.as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(file: &std::path::Path, extra: &[&str]) -> crate::config::ModelSpec {
        let mut args = vec![
            "--host",
            "127.0.0.1",
            "--port",
            "{port}",
            "--model",
            "{model}",
        ];
        args.extend(extra);
        let crate::config::Registration(spec) = serde_json::from_value(json!({
            "id": "one", "model_file": file,
            "execution_profile": {"schema_version": 1, "adapter": "llama-cpp",
                "implementation_id": "llama-cpp", "command": "/opt/llama/llama-server",
                "args": args, "options": {"context_tokens": 4096, "gpu_layers": 0,
                "parallel_slots": 1}},
            "resident_bytes": 1, "max_inflight": 1, "operations": ["chat/completions"],
        }))
        .unwrap();
        spec
    }

    #[test]
    fn a_models_launch_identity_changes_with_its_arguments_files_and_companions() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("m.gguf");
        std::fs::write(&file, b"GGUF one").unwrap();
        let base = spec(&file, &[]);
        assert_eq!(launch_identity(&base), launch_identity(&base.clone()));
        let flagged = spec(&file, &["--jinja"]);
        assert_ne!(launch_identity(&base), launch_identity(&flagged));
        let mut stored = base.clone();
        stored.artifact = Some("a".repeat(64));
        assert_ne!(launch_identity(&base), launch_identity(&stored));
        let mut scaled = base.clone();
        scaled.adapter_scale = Some(0.5);
        assert_ne!(launch_identity(&base), launch_identity(&scaled));
        let before = launch_identity(&base);
        std::fs::write(&file, b"GGUF replaced in place").unwrap();
        assert_ne!(before, launch_identity(&base));
    }
}
