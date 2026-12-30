//! A model's optional companions: what the attached projector, drafter and adapter do at its
//! next launch, and attaching a LoRA adapter from a Hugging Face file (downloaded first) or a
//! stored artifact, with an optional scale, and detaching it again.

use super::{Manager, Worker, companion_sets};
use crate::{ApiError, artifacts::ArtifactRole, companions, library::FollowUp};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub(super) const ADAPTER_NAME: &str = "adapter.gguf";
const DRAFTER_NAME: &str = "drafter.gguf";
/// llama.cpp takes any scale; past this an adapter swamps the model it adjusts.
const MAXIMUM_SCALE: f64 = 4.0;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterChange {
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub artifact: Option<String>,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub expected_generation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrafterChange {
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub artifact: Option<String>,
    #[serde(default)]
    pub expected_generation: Option<u64>,
}

fn invalid(code: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message.to_owned())
}

fn unprocessable(code: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, message.to_owned())
}

fn checked_scale(scale: Option<f64>) -> Result<Option<f64>, ApiError> {
    match scale {
        Some(scale) if !scale.is_finite() || scale == 0.0 || scale.abs() > MAXIMUM_SCALE => {
            Err(invalid(
                "invalid_adapter_scale",
                "The adapter scale must be a number from -4 to 4 other than 0; 1 applies the adapter as trained.",
            ))
        }
        other => Ok(other),
    }
}

fn adapter_architecture(spec: &crate::config::ModelSpec) -> Result<String, ApiError> {
    if companions::adapter_support(spec.execution_profile.adapter) != companions::Support::Supported
    {
        return Err(unprocessable(
            "adapter_engine_unsupported",
            "Only models that run on llama.cpp take an adapter.",
        ));
    }
    if spec.artifact.is_none()
        || spec.execution_profile.native_model_id().is_some()
        || spec.resource_profile.is_some()
    {
        return Err(unprocessable(
            "adapter_model_unsupported",
            "Adapters attach to models Juiced stores. Add this model through Discover or Add model first.",
        ));
    }
    companions::read_header(&spec.model_file)
        .and_then(|header| header.architecture)
        .ok_or_else(|| {
            unprocessable(
                "model_metadata_unavailable",
                "The model file is not a readable GGUF, so its architecture is unknown.",
            )
        })
}

/// The stored model file a drafter would join.
fn drafter_model(spec: &crate::config::ModelSpec) -> Result<String, ApiError> {
    if companions::drafter_support(spec.execution_profile.adapter, None)
        == companions::Support::Unsupported
    {
        return Err(unprocessable(
            "drafter_engine_unsupported",
            "Only models that run on llama.cpp draft with a separate file.",
        ));
    }
    spec.artifact
        .clone()
        .filter(|_| {
            spec.execution_profile.native_model_id().is_none() && spec.resource_profile.is_none()
        })
        .ok_or_else(|| {
            unprocessable(
                "drafter_model_unsupported",
                "Drafters attach to models Juiced stores. Add this model through Discover or Add model first.",
            )
        })
}

impl Manager {
    fn adapter_target(&self, id: &str) -> Result<(Arc<Worker>, String), ApiError> {
        let worker = self.worker(id)?;
        let architecture = adapter_architecture(&worker.spec)?;
        Ok((worker, architecture))
    }

    /// Adds to each adapter in a library result the installed models it can attach to.
    pub async fn annotate_adapter_targets(&self, result: &mut Value) {
        let Some(entries) = result.get_mut("data").and_then(Value::as_array_mut) else {
            return;
        };
        if !entries.iter().any(|entry| {
            entry["adapters"]
                .as_array()
                .is_some_and(|list| !list.is_empty())
        }) {
            return;
        }
        let specs: Vec<crate::config::ModelSpec> = self
            .workers
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .map(|worker| worker.spec.clone())
            .collect();
        let Ok(architectures) = tokio::task::spawn_blocking(move || {
            specs
                .iter()
                .filter_map(|spec| Some((spec.id.clone(), adapter_architecture(spec).ok()?)))
                .collect::<Vec<_>>()
        })
        .await
        else {
            return;
        };
        for entry in entries {
            let Some(adapters) = entry.get_mut("adapters").and_then(Value::as_array_mut) else {
                continue;
            };
            for adapter in adapters {
                let targets: Vec<&str> = architectures
                    .iter()
                    .filter(|(_, architecture)| adapter["architecture"] == architecture.as_str())
                    .map(|(id, _)| id.as_str())
                    .collect();
                adapter["targets"] = json!(targets);
            }
        }
    }

    /// Attaches an adapter from Hugging Face (downloading it first), attaches a stored one,
    /// or changes the attached adapter's scale.
    pub async fn change_adapter(
        self: &Arc<Self>,
        id: &str,
        change: AdapterChange,
    ) -> Result<Value, ApiError> {
        let scale = checked_scale(change.scale)?;
        match (change.repo, change.file, change.artifact) {
            (Some(repo), Some(file), None) => {
                let (_, architecture) = self.adapter_target(id)?;
                let store = self.artifacts()?;
                let request = crate::library::PullRequest {
                    repo,
                    file: Some(file),
                    files: None,
                    revision: change.revision,
                    expected_generation: change.expected_generation.unwrap_or(store.generation()),
                    then: None,
                    skip_projector: true,
                };
                let then = FollowUp::Attach {
                    model: id.to_owned(),
                    architecture,
                    scale,
                };
                let view = self.library().pull_with(store, request, Some(then)).await?;
                if let Some(pull) = view["pull"].as_str() {
                    self.follow_pull(pull.to_owned());
                }
                Ok(view)
            }
            (None, None, Some(artifact)) => self.attach_adapter(id, &artifact, scale).await,
            (None, None, None) if scale.is_some() => self.set_adapter_scale(id, scale).await,
            _ => Err(invalid(
                "invalid_adapter_change",
                "Send repo and file to download an adapter, artifact to attach a stored one, or scale alone to change the attached adapter's scale.",
            )),
        }
    }

    pub(super) async fn attach_adapter(
        self: &Arc<Self>,
        id: &str,
        artifact: &str,
        scale: Option<f64>,
    ) -> Result<Value, ApiError> {
        let (worker, architecture) = self.adapter_target(id)?;
        let store = self.artifacts()?;
        let model = worker.spec.artifact.clone().unwrap_or_default();
        let set = worker.spec.artifact_set.clone();
        let digest = artifact.to_owned();
        let (next, added, removed) = {
            let store = store.clone();
            tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
                let lease = store.reserve_lease(&digest).map_err(ApiError::from)?;
                let header = companions::read_header(lease.path());
                if header
                    .as_ref()
                    .and_then(|header| header.general_type.as_deref())
                    != Some("adapter")
                {
                    return Err(unprocessable(
                        "adapter_invalid",
                        "This file is not an adapter GGUF (general.type adapter).",
                    ));
                }
                let found = header.and_then(|header| header.architecture);
                if found.as_deref() != Some(architecture.as_str()) {
                    return Err(crate::library::adapter_mismatch(
                        found.as_deref(),
                        &architecture,
                    ));
                }
                let removed = attached_bytes(&store, set.as_deref(), ArtifactRole::Adapter);
                let next = companion_sets::with_member(
                    &store,
                    &model,
                    set.as_deref(),
                    ArtifactRole::Adapter,
                    Some(&digest),
                    ADAPTER_NAME,
                )?;
                Ok((next, lease.artifact().bytes, removed))
            })
            .await
            .map_err(|_| super::model_updates::interrupted())??
        };
        let from = worker.spec.artifact.clone().unwrap_or_default();
        let delta =
            i64::try_from(added).unwrap_or(i64::MAX) - i64::try_from(removed).unwrap_or(i64::MAX);
        self.switch_model_files(id, &from, from.clone(), Some(next), Some((scale, delta)))
            .await?;
        Ok(json!({"model": id, "adapter": {"artifact": artifact, "bytes": added, "scale": scale}}))
    }

    pub async fn detach_adapter(self: &Arc<Self>, id: &str) -> Result<Value, ApiError> {
        self.detach(id, ArtifactRole::Adapter).await?;
        Ok(json!({"model": id, "adapter": null}))
    }

    pub async fn detach_drafter(self: &Arc<Self>, id: &str) -> Result<Value, ApiError> {
        self.detach(id, ArtifactRole::DraftModel).await?;
        Ok(json!({"model": id, "drafter": null}))
    }

    /// Attaches a drafter the model's own repository publishes for its build (downloading it
    /// first), or a stored one.
    pub async fn change_drafter(
        self: &Arc<Self>,
        id: &str,
        change: DrafterChange,
    ) -> Result<Value, ApiError> {
        match (change.repo, change.file, change.artifact) {
            (Some(repo), Some(file), None) => {
                let model = drafter_model(&self.worker(id)?.spec)?;
                let store = self.artifacts()?;
                let request = crate::library::PullRequest {
                    repo,
                    file: Some(file),
                    files: None,
                    revision: change.revision,
                    expected_generation: change.expected_generation.unwrap_or(store.generation()),
                    then: None,
                    skip_projector: true,
                };
                let then = FollowUp::AttachDrafter {
                    model: id.to_owned(),
                    artifact: model,
                };
                let view = self.library().pull_with(store, request, Some(then)).await?;
                if let Some(pull) = view["pull"].as_str() {
                    self.follow_pull(pull.to_owned());
                }
                Ok(view)
            }
            (None, None, Some(artifact)) => self.attach_drafter(id, &artifact).await,
            _ => Err(invalid(
                "invalid_drafter_change",
                "Send repo and file to download a drafter, or artifact to attach a stored one.",
            )),
        }
    }

    pub(super) async fn attach_drafter(
        self: &Arc<Self>,
        id: &str,
        artifact: &str,
    ) -> Result<Value, ApiError> {
        let worker = self.worker(id)?;
        let model = drafter_model(&worker.spec)?;
        let store = self.artifacts()?;
        let set = worker.spec.artifact_set.clone();
        let digest = artifact.to_owned();
        let (next, added, removed) = {
            let model = model.clone();
            tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
                let lease = store.reserve_lease(&digest).map_err(ApiError::from)?;
                let name = companion_sets::stored_name(&store, &digest, DRAFTER_NAME);
                let header = companions::read_header(lease.path());
                if header.is_none()
                    || crate::library::resolve::draft_kind(&name, header.as_ref()).is_none()
                {
                    return Err(unprocessable(
                        "drafter_invalid",
                        "This file is not a draft model Juiced recognizes, such as an MTP, DFlash or EAGLE-3 GGUF.",
                    ));
                }
                let removed =
                    attached_bytes(&store, set.as_deref(), ArtifactRole::DraftModel);
                let next = companion_sets::with_member(
                    &store,
                    &model,
                    set.as_deref(),
                    ArtifactRole::DraftModel,
                    Some(&digest),
                    DRAFTER_NAME,
                )?;
                Ok((next, lease.artifact().bytes, removed))
            })
            .await
            .map_err(|_| super::model_updates::interrupted())??
        };
        let delta =
            i64::try_from(added).unwrap_or(i64::MAX) - i64::try_from(removed).unwrap_or(i64::MAX);
        self.switch_model_files(
            id,
            &model,
            model.clone(),
            Some(next),
            Some((worker.spec.adapter_scale, delta)),
        )
        .await?;
        Ok(json!({"model": id, "drafter": {"artifact": artifact, "bytes": added}}))
    }

    async fn detach(self: &Arc<Self>, id: &str, role: ArtifactRole) -> Result<(), ApiError> {
        let absent = move || match role {
            ArtifactRole::DraftModel => unprocessable(
                "drafter_not_attached",
                "This model has no drafter attached.",
            ),
            _ => unprocessable(
                "adapter_not_attached",
                "This model has no adapter attached.",
            ),
        };
        let worker = self.worker(id)?;
        let Some(set) = worker.spec.artifact_set.clone() else {
            return Err(absent());
        };
        let model = worker.spec.artifact.clone().unwrap_or_default();
        let store = self.artifacts()?;
        let (next, removed) = {
            let store = store.clone();
            tokio::task::spawn_blocking(move || -> Result<_, ApiError> {
                let removed = attached_bytes(&store, Some(&set), role);
                if removed == 0 {
                    return Err(absent());
                }
                let next = companion_sets::with_member(
                    &store,
                    &model,
                    Some(&set),
                    role,
                    None,
                    ADAPTER_NAME,
                )?;
                Ok((next, removed))
            })
            .await
            .map_err(|_| super::model_updates::interrupted())??
        };
        let from = worker.spec.artifact.clone().unwrap_or_default();
        let delta = -i64::try_from(removed).unwrap_or(i64::MAX);
        let scale = worker
            .spec
            .adapter_scale
            .filter(|_| role != ArtifactRole::Adapter);
        self.switch_model_files(id, &from, from.clone(), Some(next), Some((scale, delta)))
            .await
    }

    async fn set_adapter_scale(
        self: &Arc<Self>,
        id: &str,
        scale: Option<f64>,
    ) -> Result<Value, ApiError> {
        let worker = self.worker(id)?;
        let store = self.artifacts()?;
        let set = worker.spec.artifact_set.clone();
        let attached = tokio::task::spawn_blocking(move || {
            attached_bytes(&store, set.as_deref(), ArtifactRole::Adapter)
        })
        .await
        .map_err(|_| super::model_updates::interrupted())?;
        if attached == 0 {
            return Err(unprocessable(
                "adapter_not_attached",
                "This model has no adapter attached.",
            ));
        }
        let from = worker.spec.artifact.clone().unwrap_or_default();
        self.switch_model_files(
            id,
            &from,
            from.clone(),
            worker.spec.artifact_set.clone(),
            Some((scale.filter(|scale| *scale != 1.0), 0)),
        )
        .await?;
        Ok(json!({"model": id, "adapter": {"scale": scale}}))
    }
}

impl Manager {
    /// The attached projector, drafter and adapter, each with its size and whether the next
    /// launch uses it.
    /// The upstream release an installed engine package came from, such as `b13741`.
    pub(super) async fn engine_tag(&self, package: Option<&str>) -> Option<String> {
        let package = package?;
        let inventory = self.package_inventory().await.ok()?;
        inventory["packages"]
            .as_array()?
            .iter()
            .find(|entry| entry["id"] == package)?["provenance"]["release"]["tag"]
            .as_str()
            .map(str::to_owned)
    }

    pub(super) async fn companions_view(&self, id: &str) -> Value {
        let Ok(worker) = self.worker(id) else {
            return Value::Null;
        };
        let spec = &worker.spec;
        let provider = spec.execution_profile.adapter;
        let Ok((template, options)) = spec.execution_profile.resolved_arguments() else {
            return Value::Null;
        };
        let launch = super::fit::companion_launch(
            spec,
            Some(&worker),
            template.arguments(),
            options.as_ref(),
        );
        let build = self
            .engine_tag(spec.execution_profile.runtime_package())
            .await
            .as_deref()
            .and_then(companions::build_number);
        let members: Vec<(String, ArtifactRole, u64)> = worker
            ._artifact
            .as_ref()
            .map(|artifact| {
                artifact
                    .companions()
                    .into_iter()
                    .map(|(name, role, path)| {
                        let bytes = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
                        (name.to_owned(), role, bytes)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let in_place = spec.companions.iter().map(|companion| {
            let bytes = std::fs::metadata(&companion.path).map_or(0, |metadata| metadata.len());
            (companion.name.clone(), companion.role, bytes)
        });
        let all: Vec<(String, ArtifactRole, u64)> = members.into_iter().chain(in_place).collect();
        let find = |wanted: ArtifactRole| all.iter().find(|(_, role, _)| *role == wanted);
        let projector = find(ArtifactRole::Projector).map(|(name, _, bytes)| {
            json!({"name": name, "bytes": bytes, "in_use": !launch.drop_projector
                && spec.execution_profile.adapter != crate::config::Provider::Strata})
        });
        let slots = options
            .as_ref()
            .and_then(|options| options.parallel_slots)
            .map_or(u64::from(spec.max_inflight), u64::from);
        let drafter = find(ArtifactRole::DraftModel).map(|(name, _, bytes)| {
            let support = companions::drafter_support(provider, build);
            let idle = match companions::drafter_use(provider, template.arguments(), slots) {
                companions::DrafterUse::Idle(reason) => Some(reason),
                companions::DrafterUse::Bound { .. } => None,
            };
            let kind = launch
                .draft_kind
                .or_else(|| companions::stored_draft_kind(name, None, None));
            json!({
                "name": name, "bytes": bytes,
                "kind": kind, "spec_type": kind.map(|kind| kind.spec_type()),
                "in_use": idle.is_none() && support == companions::Support::Supported,
                "idle_reason": idle, "support": support,
            })
        });
        let adapter = find(ArtifactRole::Adapter).map(|(name, _, bytes)| {
            json!({
                "name": name, "bytes": bytes, "scale": spec.adapter_scale.unwrap_or(1.0),
                "in_use": companions::adapter_support(provider) == companions::Support::Supported,
            })
        });
        json!({"projector": projector, "drafter": drafter, "adapter": adapter})
    }
}

fn attached_bytes(
    store: &crate::artifacts::ArtifactStore,
    set: Option<&str>,
    role: ArtifactRole,
) -> u64 {
    set.and_then(|set| store.artifact_set(set).ok())
        .map(|view| {
            view.specification
                .members
                .iter()
                .filter(|member| member.role == role)
                .map(|member| member.bytes)
                .sum()
        })
        .unwrap_or(0)
}
