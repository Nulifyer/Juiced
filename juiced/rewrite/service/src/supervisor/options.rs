use super::{Manager, Worker, WorkerState, publication};
use crate::{
    ApiError,
    config::{Policy, Provider},
    execution_profile::ExecutionProfile,
    profiles::LaunchOptions,
};
use axum::{Json, http::StatusCode, response::IntoResponse};
use serde::Deserialize;
use std::sync::{Arc, atomic::Ordering};
use tokio::sync::OwnedMutexGuard;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OptionsApply {
    #[default]
    NextLoad,
    Reload,
}

/// The launch-affecting parts of a model a failed reload restores.
pub(super) struct LaunchSnapshot {
    execution_profile: ExecutionProfile,
    resident_bytes: u64,
    juiced_defaults: bool,
    tuned: Option<crate::config::TunedLaunch>,
}

impl LaunchSnapshot {
    fn of(spec: &crate::config::ModelSpec) -> Self {
        Self {
            execution_profile: spec.execution_profile.clone(),
            resident_bytes: spec.resident_bytes,
            juiced_defaults: spec.juiced_defaults,
            tuned: spec.tuned.clone(),
        }
    }

    fn restore(self, spec: &mut crate::config::ModelSpec) {
        spec.execution_profile = self.execution_profile;
        spec.resident_bytes = self.resident_bytes;
        spec.juiced_defaults = self.juiced_defaults;
        spec.tuned = self.tuned;
    }
}

#[derive(Debug)]
pub enum OptionsError {
    Api(ApiError),
    ReloadFailed {
        status: StatusCode,
        cause: &'static str,
        restored_revision: Option<u64>,
        restarted: bool,
    },
}

impl From<ApiError> for OptionsError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl OptionsError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Api(error) => error.code,
            Self::ReloadFailed { .. } => "options_reload_failed",
        }
    }
}

impl IntoResponse for OptionsError {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Api(error) => error.into_response(),
            Self::ReloadFailed {
                status,
                cause,
                restored_revision,
                restarted,
            } => {
                let message = match (restored_revision, restarted) {
                    (Some(_), true) => {
                        "The worker did not start with the new options. The previous options were restored and the worker restarted with them."
                    }
                    (Some(_), false) => {
                        "The worker did not start with the new options. The previous options were restored, but the worker did not restart. Inspect the worker before loading it again."
                    }
                    (None, _) => {
                        "The worker did not start with the new options, and the previous options could not be restored. Refresh and inspect the saved options."
                    }
                };
                (
                    status,
                    Json(serde_json::json!({"error": {
                        "code": "options_reload_failed",
                        "type": "juiced_error",
                        "message": message,
                        "cause": cause,
                        "rolled_back": restored_revision.is_some(),
                        "restored_revision": restored_revision,
                        "restarted": restarted,
                    }})),
                )
                    .into_response()
            }
        }
    }
}

const MAX_EXTRA_ARGUMENTS: usize = 256;

/// One settings edit: typed llama.cpp options with optional extra arguments, image defaults,
/// or asr4all options.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsChange {
    pub expected_revision: u64,
    #[serde(default)]
    pub options: Option<LaunchOptions>,
    #[serde(default)]
    pub extra_args: Option<Vec<String>>,
    #[serde(default)]
    pub image_defaults: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default)]
    pub asr_options: Option<serde_json::Map<String, serde_json::Value>>,
    /// A merge patch of the engine's declared settings (`engine_settings::settings`).
    #[serde(default)]
    pub engine_settings: Option<serde_json::Map<String, serde_json::Value>>,
    /// Turns Juiced's model defaults on or off for this model; applies at its next launch.
    #[serde(default)]
    pub juiced_defaults: Option<bool>,
    /// A Tune result to apply at launch, or `clear_tuned: true` to drop it.
    #[serde(default)]
    pub tuned: Option<crate::config::TunedLaunch>,
    #[serde(default)]
    pub clear_tuned: Option<bool>,
    #[serde(default)]
    pub apply: OptionsApply,
}

/// The parts of a llama.cpp profile one settings change may replace.
struct LlamaChange {
    options: Option<LaunchOptions>,
    extra_args: Option<Vec<String>>,
    juiced_defaults: Option<bool>,
    tuned: Option<Option<crate::config::TunedLaunch>>,
}

/// Tune results carry only flags an operator could pass as extra arguments.
fn validate_tuned(tuned: &crate::config::TunedLaunch) -> Result<(), ApiError> {
    let invalid = |message: &str| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_tuned_arguments",
            message.to_owned(),
        )
    };
    if tuned.arguments.len() > crate::config::MAXIMUM_TUNED_ARGUMENTS {
        return Err(invalid("Send at most 16 tuned arguments."));
    }
    let mut position = 0;
    while position < tuned.arguments.len() {
        let flag = &tuned.arguments[position];
        let typed = crate::profiles::option_field(flag)
            .filter(|field| !crate::profiles::legacy_field(*field));
        match crate::runtime_arguments::passthrough(Provider::LlamaCpp, flag) {
            _ if typed.is_some() => {
                let value = tuned.arguments.get(position + 1).map_or("", String::as_str);
                if !typed.is_some_and(|field| crate::profiles::typed_value_valid(field, value)) {
                    return Err(invalid(&format!("{flag} {value} is not a valid value.")));
                }
                position += 2;
            }
            crate::runtime_arguments::Passthrough::Accepted(arity) => {
                position += 1 + usize::from(arity);
            }
            _ => {
                return Err(invalid(
                    "Tuned arguments must be llama-server flags Juiced accepts as extra arguments or typed settings such as --ubatch-size.",
                ));
            }
        }
    }
    if position != tuned.arguments.len() {
        return Err(invalid("A tuned flag is missing its value."));
    }
    Ok(())
}

/// The editable settings of a local profile beside its saved and effective typed options.
pub(super) fn settings_view(
    profile: &ExecutionProfile,
    effective: Option<&LaunchOptions>,
    view: &mut serde_json::Value,
) {
    view["saved"] = serde_json::json!(profile.options());
    view["effective_launch"] = serde_json::json!(effective);
    match profile.adapter {
        Provider::LlamaCpp | Provider::IkLlamaCpp => {
            view["defaults"] = LaunchOptions::engine_defaults();
            view["extra_args"] = serde_json::json!(profile.extra_arguments().unwrap_or_default());
        }
        Provider::StableDiffusionCpp => {
            view["image_defaults"] = crate::media::image_defaults_view(&profile.args);
        }
        Provider::Asr4all => {
            view["asr_options"] = crate::profiles::asr_options_view(&profile.args);
        }
        _ => {}
    }
    if let Some(fields) = crate::launch_fields::fields(profile.adapter) {
        view["launch_fields"] = fields.clone();
    }
    if profile.native_model_id().is_none()
        && !crate::engine_settings::settings(profile.adapter).is_empty()
    {
        view["engine_settings"] = serde_json::json!({
            "schema": crate::engine_settings::schema(profile.adapter),
            "values": crate::engine_settings::values(profile.adapter, &profile.args),
        });
    }
}

fn worker_busy() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "worker_busy",
        "Active or starting requests are using this worker. Retry after they finish; nothing was saved.",
    )
}

impl Manager {
    pub async fn set_options(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        options: LaunchOptions,
    ) -> Result<serde_json::Value, ApiError> {
        self.apply_options(id, expected_revision, options, OptionsApply::NextLoad)
            .await
            .map_err(|error| match error {
                OptionsError::Api(error) => error,
                OptionsError::ReloadFailed { status, cause, .. } => ApiError::new(
                    status,
                    cause,
                    "The worker did not start with the new options.",
                ),
            })
    }

    /// Puts back the tuned result each Tune run the service stopped during had replaced. Runs
    /// before Hot models start, so the trial never launches and no worker is busy.
    pub async fn recover_interrupted_tunes(self: &Arc<Self>) {
        for id in self.interrupted_tunes() {
            let Ok(worker) = self.worker(&id) else {
                continue;
            };
            // The trial records the earlier result as plain data, so check it like a new one.
            let previous = worker
                .spec
                .tuned
                .as_ref()
                .and_then(|tuned| {
                    serde_json::from_value::<crate::config::TunedLaunch>(
                        tuned.measurements["previous"].clone(),
                    )
                    .ok()
                })
                .filter(|previous| validate_tuned(previous).is_ok());
            let revision = worker.state.lock().await.revision;
            let change = LlamaChange {
                options: None,
                extra_args: None,
                juiced_defaults: None,
                tuned: Some(previous),
            };
            if let Err(error) = self
                .apply_llama(&id, revision, change, OptionsApply::NextLoad)
                .await
            {
                self.logs().service(
                    crate::logs::Level::Warning,
                    &format!(
                        "Tune for {id} was interrupted and its earlier result could not be put back: {}",
                        error.code()
                    ),
                );
            }
        }
    }

    pub async fn apply_options(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        options: LaunchOptions,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        self.apply_llama(
            id,
            expected_revision,
            LlamaChange {
                options: Some(options),
                extra_args: None,
                juiced_defaults: None,
                tuned: None,
            },
            apply,
        )
        .await
    }

    pub async fn apply_settings(
        self: &Arc<Self>,
        id: &str,
        change: SettingsChange,
    ) -> Result<serde_json::Value, OptionsError> {
        let SettingsChange {
            expected_revision,
            options,
            extra_args,
            image_defaults,
            asr_options,
            engine_settings,
            juiced_defaults,
            tuned,
            clear_tuned,
            apply,
        } = change;
        if let Some(tuned) = &tuned {
            validate_tuned(tuned)?;
        }
        let tuned = match (tuned, clear_tuned) {
            (Some(_), Some(true)) => {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "options_body",
                    "Send tuned or clear_tuned, not both.",
                )
                .into());
            }
            (Some(tuned), _) => Some(Some(tuned)),
            (None, Some(true)) => Some(None),
            (None, _) => None,
        };
        match (
            options.is_some()
                || extra_args.is_some()
                || juiced_defaults.is_some()
                || tuned.is_some(),
            image_defaults,
            asr_options,
            engine_settings,
        ) {
            (true, None, None, None) => {
                self.apply_llama(
                    id,
                    expected_revision,
                    LlamaChange {
                        options,
                        extra_args,
                        juiced_defaults,
                        tuned,
                    },
                    apply,
                )
                .await
            }
            (false, Some(patch), None, None) => {
                self.apply_image_defaults(id, expected_revision, patch, apply)
                    .await
            }
            (false, None, Some(patch), None) => {
                self.apply_asr_options(id, expected_revision, patch, apply)
                    .await
            }
            (false, None, None, Some(patch)) => {
                self.apply_engine_settings(id, expected_revision, patch, apply)
                    .await
            }
            _ => Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "options_body",
                "Send options, extra_args and juiced_defaults, image_defaults, asr_options, or engine_settings.",
            )
            .into()),
        }
    }

    async fn apply_llama(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        change: LlamaChange,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        let LlamaChange {
            options,
            extra_args,
            juiced_defaults,
            tuned,
        } = change;
        if let Some(options) = &options {
            options.validate().map_err(|error| {
                ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message)
            })?;
        }
        if extra_args
            .as_ref()
            .is_some_and(|extras| extras.len() > MAX_EXTRA_ARGUMENTS)
        {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_extra_arguments",
                "Send at most 256 extra arguments.",
            )
            .into());
        }
        let worker = self.worker(id)?;
        if apply == OptionsApply::Reload {
            self.flush_sessions(&worker).await;
        }
        let mut state = worker.state.clone().lock_owned().await;
        self.ensure_registered(&worker)?;
        if state.revision != expected_revision {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "revision_conflict",
                "The profile changed. Refresh before saving options.",
            )
            .into());
        }
        if !worker.spec.execution_profile.adapter.llama_server() {
            return Err(ApiError::new(
                StatusCode::NOT_IMPLEMENTED,
                "typed_options_unsupported",
                "Select an explicit llama-cpp provider before using these typed options.",
            )
            .into());
        }
        if worker.spec.execution_profile.native_model_id().is_some() {
            let Some(options) = options
                .filter(|_| extra_args.is_none() && juiced_defaults.is_none() && tuned.is_none())
            else {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    "native_options_authority",
                    "Imported native settings edit only the context; their engine arguments stay with the native settings.",
                )
                .into());
            };
            if apply == OptionsApply::Reload {
                return Err(ApiError::new(
                    StatusCode::NOT_IMPLEMENTED,
                    "reload_unsupported",
                    "Native settings apply on the next load. Unload the worker before changing them.",
                )
                .into());
            }
            drop(state);
            return Ok(self
                .set_native_options(worker, expected_revision, options)
                .await?);
        }
        if let Some(extras) = &extra_args {
            worker
                .spec
                .execution_profile
                .clone()
                .set_local_extra_arguments(extras)
                .map_err(|error| {
                    ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message)
                })?;
        }
        let restart = self.restart_needed(&worker, &mut state, apply)?;
        let projector_worker = worker.clone();
        let budget = (!self.memory_protected()).then_some(self.budget.limit());
        let parent = self
            .config_path
            .parent()
            .expect("configuration parent")
            .to_owned();
        let (replacement, previous) = self
            .replace_local_profile(worker, state, move |spec| {
                if let Some(options) = options {
                    spec.execution_profile
                        .set_local_options(options)
                        .map_err(|_| {
                            ApiError::new(
                                StatusCode::CONFLICT,
                                "native_settings_authority",
                                "Native options must be changed through their committed settings generation.",
                            )
                        })?;
                }
                if let Some(extras) = &extra_args {
                    spec.execution_profile
                        .set_local_extra_arguments(extras)
                        .map_err(|error| {
                            ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message)
                        })?;
                }
                if let Some(enabled) = juiced_defaults {
                    spec.juiced_defaults = enabled;
                }
                if let Some(tuned) = tuned {
                    spec.tuned = tuned;
                }
                // Protected request profiles fix their slot count, so only the plain budget
                // lets the admission slots follow the launch's --parallel.
                if budget.is_some()
                    && let Some(slots) = spec
                        .execution_profile
                        .resolved_arguments()
                        .ok()
                        .and_then(|(_, applied)| applied)
                        .and_then(|applied| applied.parallel_slots)
                {
                    spec.max_inflight = slots;
                }
                if let Some((_, corrected)) = super::fit::formula_reservation(
                    &spec.resolved(&parent),
                    Some(&projector_worker),
                )
                {
                    if budget.is_some_and(|budget| corrected > budget) {
                        return Err(ApiError::new(
                            StatusCode::CONFLICT,
                            "reservation_exceeds_budget",
                            format!(
                                "These settings need {:.1} GiB, more than the {:.1} GiB resident budget. Lower the context or slots; nothing was saved.",
                                corrected as f64 / 1073741824.0,
                                budget.unwrap_or_default() as f64 / 1073741824.0
                            ),
                        ));
                    }
                    spec.resident_bytes = corrected;
                }
                Ok(())
            })
            .await?;
        self.finish_options(id, replacement, previous, restart, apply)
            .await
    }

    pub async fn apply_image_defaults(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        patch: serde_json::Map<String, serde_json::Value>,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        let worker = self.worker(id)?;
        if worker.spec.execution_profile.adapter != Provider::StableDiffusionCpp {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "image_defaults_unsupported",
                "Image defaults apply only to stable-diffusion-cpp image models.",
            )
            .into());
        }
        crate::media::apply_image_defaults(&worker.spec.execution_profile.args, &patch)?;
        let mut state = worker.state.clone().lock_owned().await;
        self.ensure_registered(&worker)?;
        if state.revision != expected_revision {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "revision_conflict",
                "The profile changed. Refresh before saving options.",
            )
            .into());
        }
        let restart = self.restart_needed(&worker, &mut state, apply)?;
        let (replacement, previous) = self
            .replace_local_profile(worker, state, move |spec| {
                spec.execution_profile.args =
                    crate::media::apply_image_defaults(&spec.execution_profile.args, &patch)?;
                Ok(())
            })
            .await?;
        self.finish_options(id, replacement, previous, restart, apply)
            .await
    }

    pub async fn apply_asr_options(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        patch: serde_json::Map<String, serde_json::Value>,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        let invalid = |error: crate::profiles::Error| {
            ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message)
        };
        let worker = self.worker(id)?;
        if worker.spec.execution_profile.adapter != Provider::Asr4all {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "asr_options_unsupported",
                "These options apply only to asr4all speech models.",
            )
            .into());
        }
        crate::profiles::apply_asr_options(&worker.spec.execution_profile.args, &patch)
            .map_err(invalid)?;
        let mut state = worker.state.clone().lock_owned().await;
        self.ensure_registered(&worker)?;
        if state.revision != expected_revision {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "revision_conflict",
                "The profile changed. Refresh before saving options.",
            )
            .into());
        }
        let restart = self.restart_needed(&worker, &mut state, apply)?;
        let (replacement, previous) = self
            .replace_local_profile(worker, state, move |spec| {
                spec.execution_profile.args =
                    crate::profiles::apply_asr_options(&spec.execution_profile.args, &patch)
                        .map_err(invalid)?;
                Ok(())
            })
            .await?;
        self.finish_options(id, replacement, previous, restart, apply)
            .await
    }

    pub async fn apply_engine_settings(
        self: &Arc<Self>,
        id: &str,
        expected_revision: u64,
        patch: serde_json::Map<String, serde_json::Value>,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        let invalid = |error: crate::runtime_arguments::Error| {
            ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message)
        };
        let worker = self.worker(id)?;
        let adapter = worker.spec.execution_profile.adapter;
        if worker.spec.execution_profile.native_model_id().is_some() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "native_options_authority",
                "Imported native settings keep their engine arguments with the native settings.",
            )
            .into());
        }
        let next =
            crate::engine_settings::apply(adapter, &worker.spec.execution_profile.args, &patch)
                .map_err(invalid)?;
        crate::runtime_arguments::ArgumentTemplate::for_profile(
            adapter,
            &worker.spec.execution_profile.command,
            &next,
        )
        .map_err(invalid)?;
        let mut state = worker.state.clone().lock_owned().await;
        self.ensure_registered(&worker)?;
        if state.revision != expected_revision {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "revision_conflict",
                "The profile changed. Refresh before saving options.",
            )
            .into());
        }
        let restart = self.restart_needed(&worker, &mut state, apply)?;
        let budget = (!self.memory_protected()).then_some(self.budget.limit());
        let companion_worker = worker.clone();
        let parent = self
            .config_path
            .parent()
            .expect("configuration parent")
            .to_owned();
        let (replacement, previous) = self
            .replace_local_profile(worker, state, move |spec| {
                let text_only = crate::companions::text_only(&spec.execution_profile.args);
                let before = crate::engine_settings::values(adapter, &spec.execution_profile.args);
                let old_cache = cache_bytes(adapter, &spec.model_file, &spec.execution_profile.args, &before);
                spec.execution_profile.args =
                    crate::engine_settings::apply(adapter, &spec.execution_profile.args, &patch)
                        .map_err(invalid)?;
                let after = crate::engine_settings::values(adapter, &spec.execution_profile.args);
                let new_cache = cache_bytes(adapter, &spec.model_file, &spec.execution_profile.args, &after);
                // A KV cache sized up front is part of the reservation, so it moves with it.
                if let (Some(old), Some(new)) = (old_cache, new_cache) {
                    let resident = spec.resident_bytes.saturating_sub(old).saturating_add(new);
                    if new > old && budget.is_some_and(|budget| resident > budget) {
                        return Err(ApiError::new(
                            StatusCode::CONFLICT,
                            "reservation_exceeds_budget",
                            format!(
                                "These settings need {:.1} GiB, more than the {:.1} GiB resident budget. Lower the KV cache; nothing was saved.",
                                resident as f64 / 1073741824.0,
                                budget.unwrap_or_default() as f64 / 1073741824.0
                            ),
                        ));
                    }
                    spec.resident_bytes = resident;
                }
                // Leaving the projector out, or bringing it back, moves a llama.cpp reservation.
                if text_only != crate::companions::text_only(&spec.execution_profile.args)
                    && let Some((_, corrected)) = super::fit::formula_reservation(
                        &spec.resolved(&parent),
                        Some(&companion_worker),
                    )
                {
                    spec.resident_bytes = corrected;
                }
                // Protected request profiles fix their slot count, so only the plain budget
                // lets the admission slots follow the engine's parallel requests.
                if budget.is_some()
                    && let Some(slots) = after["parallel_slots"].as_u64()
                {
                    spec.max_inflight = u32::try_from(slots).unwrap_or(u32::MAX);
                }
                Ok(())
            })
            .await?;
        self.finish_options(id, replacement, previous, restart, apply)
            .await
    }

    fn restart_needed(
        &self,
        worker: &Arc<Worker>,
        state: &mut WorkerState,
        apply: OptionsApply,
    ) -> Result<bool, ApiError> {
        Ok(match apply {
            OptionsApply::NextLoad => {
                if state.running.is_some()
                    || worker.preparing.load(Ordering::Acquire)
                    || worker.active.load(Ordering::Acquire) != 0
                    || self.processes.snapshot(&worker.spec.id).is_some()
                {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "worker_in_use",
                        "Unload this worker before changing its launch profile, or apply the options with a reload. Saved policy is preserved.",
                    ));
                }
                false
            }
            OptionsApply::Reload => {
                Self::reap(state);
                if worker.active.load(Ordering::Acquire) != 0
                    || worker.preparing.load(Ordering::Acquire)
                {
                    return Err(worker_busy());
                }
                Self::process_available(worker, state.running.is_some())?;
                state.policy != Policy::Disabled
                    && (state.running.is_some() || state.policy == Policy::Hot)
            }
        })
    }

    async fn finish_options(
        self: &Arc<Self>,
        id: &str,
        replacement: Arc<Worker>,
        previous: LaunchSnapshot,
        restart: bool,
        apply: OptionsApply,
    ) -> Result<serde_json::Value, OptionsError> {
        let mut view = if restart {
            match self.restart_worker(&replacement).await {
                Ok(()) => self.options(id).await?,
                Err(error) => {
                    return Err(self.roll_back_options(replacement, previous, error).await);
                }
            }
        } else {
            self.options(id).await?
        };
        if apply == OptionsApply::Reload {
            view["apply"] = serde_json::json!("reload");
            view["restarted"] = serde_json::json!(restart);
        }
        // The view is read after any restart and can already show a later writer's change. Its
        // revision stays the one this save published, so a caller saving again on top of it
        // gets a conflict instead of overwriting that change.
        view["revision"] = serde_json::json!(replacement.spec.revision);
        Ok(view)
    }

    pub(super) async fn restart_worker(&self, worker: &Arc<Worker>) -> Result<(), ApiError> {
        let state = worker.state.lock().await;
        let revision = state.revision;
        self.ensure_loaded(worker, state, Some(revision))
            .await
            .map(drop)
    }

    async fn roll_back_options(
        self: &Arc<Self>,
        failed: Arc<Worker>,
        previous: LaunchSnapshot,
        error: ApiError,
    ) -> OptionsError {
        let state = failed.state.clone().lock_owned().await;
        let restored = if failed.active.load(Ordering::Acquire) != 0
            || failed.preparing.load(Ordering::Acquire)
        {
            None
        } else {
            self.replace_local_profile(failed, state, move |spec| {
                previous.restore(spec);
                Ok(())
            })
            .await
            .ok()
        };
        let (restored_revision, restarted) = match restored {
            Some((worker, _)) => {
                let revision = worker.state.lock().await.revision;
                (Some(revision), self.restart_worker(&worker).await.is_ok())
            }
            None => (None, false),
        };
        OptionsError::ReloadFailed {
            status: error.status,
            cause: error.code,
            restored_revision,
            restarted,
        }
    }

    async fn replace_local_profile(
        self: &Arc<Self>,
        worker: Arc<Worker>,
        mut state: OwnedMutexGuard<WorkerState>,
        change: impl FnOnce(&mut crate::config::ModelSpec) -> Result<(), ApiError>,
    ) -> Result<(Arc<Worker>, LaunchSnapshot), ApiError> {
        let id = worker.spec.id.clone();
        self.ensure_registered(&worker)?;
        let config = self.config.clone().lock_owned().await;
        let mut next = config.clone();
        next.generation = next.generation.checked_add(1).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "revision_exhausted",
                "The configuration revision cannot advance.",
            )
        })?;
        let spec = next
            .models
            .iter_mut()
            .find(|model| model.id == id)
            .expect("registered model");
        let previous = LaunchSnapshot::of(spec);
        change(spec)?;
        spec.revision = next.generation;
        let applied = spec
            .execution_profile
            .resolved_arguments()
            .map_err(|error| ApiError::new(StatusCode::BAD_REQUEST, error.code, error.message))?
            .1;
        if applied
            .and_then(|applied| applied.parallel_slots)
            .is_some_and(|slots| slots != spec.max_inflight)
        {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "slot_resize_requires_registration",
                "Changing physical slot count requires an explicit new registration.",
            ));
        }
        next.validate().map_err(|_| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "invalid_profile",
                "The saved launch profile is invalid.",
            )
        })?;
        let resolved = next
            .models
            .iter()
            .find(|model| model.id == id)
            .expect("registered model")
            .resolved(self.config_path.parent().expect("configuration parent"));
        let resolved = self.bind_runtime(resolved).await?;
        let replacement = Self::create_worker(
            resolved,
            worker._artifact.clone(),
            &self.admission,
            &self.processes,
            Some(worker.slots.clone()),
        )?;
        let stopped = state.running.is_some();
        if let Some(run) = state.running.as_mut() {
            if let Err(error) = run.child.stop().await {
                state.error = Some("worker_cleanup_pending");
                Self::publish(&worker, &state);
                return Err(super::process_error(error));
            }
            state.running = None;
            state.error = None;
            Self::publish(&worker, &state);
        }
        let previous_worker = worker.clone();
        let outcome = match self
            .publish_configuration(
                config,
                next,
                publication::Effect::Replace {
                    previous: worker,
                    state,
                    replacement: replacement.clone(),
                },
            )
            .await
        {
            Ok(outcome) => outcome,
            Err(error) => {
                if stopped {
                    let _ = self.restart_worker(&previous_worker).await;
                }
                return Err(error);
            }
        };
        if outcome.warning {
            self.verify_storage().await?;
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "configuration_durability",
                "Options committed but directory durability is unconfirmed. Refresh before retrying.",
            ));
        }
        Ok((replacement, previous))
    }
}

/// The KV cache an engine allocates up front, from its saved settings.
fn cache_bytes(
    adapter: crate::config::Provider,
    model_file: &std::path::Path,
    args: &[String],
    values: &serde_json::Value,
) -> Option<u64> {
    match adapter {
        crate::config::Provider::ExLlamaV3 => {
            crate::exllamav3::registered_cache_bytes(model_file, args)
        }
        crate::config::Provider::Sglang | crate::config::Provider::KTransformers => {
            crate::sglang::registered_pool_bytes(model_file, args)
        }
        _ => values["kv_cache_bytes"].as_u64(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supervisor::tests::manager;

    fn threads(count: u32) -> LaunchOptions {
        LaunchOptions {
            threads: Some(count),
            ..Default::default()
        }
    }

    #[test]
    fn apply_defaults_to_next_load_and_rejects_unknown_modes() {
        assert_eq!(OptionsApply::default(), OptionsApply::NextLoad);
        assert_eq!(
            serde_json::from_str::<OptionsApply>("\"reload\"").unwrap(),
            OptionsApply::Reload
        );
        assert_eq!(
            serde_json::from_str::<OptionsApply>("\"next_load\"").unwrap(),
            OptionsApply::NextLoad
        );
        assert!(serde_json::from_str::<OptionsApply>("\"later\"").is_err());
    }

    #[tokio::test]
    async fn settings_save_typed_options_and_extra_arguments_together() {
        let (_directory, manager) = manager();
        let change: SettingsChange = serde_json::from_value(serde_json::json!({
            "expected_revision": 1,
            "options": {"temperature": 0.6, "top_k": 20, "flash_attention": "on", "cache_type_k": "q8_0"},
            "extra_args": ["--spec-draft-n-max", "8", "--jinja"],
        }))
        .unwrap();
        let view = manager.apply_settings("one", change).await.unwrap();
        assert_eq!(view["saved"]["temperature"], 0.6);
        assert!(view["saved"].get("batch_size").is_none());
        assert_eq!(view["effective_launch"]["top_k"], 20);
        assert_eq!(view["defaults"]["top_k"], 40);
        assert_eq!(
            view["extra_args"],
            serde_json::json!(["--spec-draft-n-max", "8", "--jinja"])
        );
        let revision = view["revision"].as_u64().unwrap();
        let persisted = crate::config::Config::read(&manager.config_path).unwrap();
        let profile = &persisted.models[0].execution_profile;
        assert!(
            profile
                .args
                .windows(2)
                .any(|pair| pair == ["--spec-draft-n-max", "8"])
        );
        let (template, _) = profile.resolved_arguments().unwrap();
        assert!(
            template
                .arguments()
                .windows(2)
                .any(|pair| pair == ["--temp", "0.6"])
        );

        let only_extras: SettingsChange = serde_json::from_value(serde_json::json!({
            "expected_revision": revision, "extra_args": []
        }))
        .unwrap();
        let view = manager.apply_settings("one", only_extras).await.unwrap();
        assert_eq!(view["extra_args"], serde_json::json!([]));
        assert_eq!(view["saved"]["temperature"], 0.6);
        let revision = view["revision"].as_u64().unwrap();
        for (body, code) in [
            (
                serde_json::json!({"expected_revision": revision, "extra_args": ["--top-k", "4"]}),
                "extra_argument_typed",
            ),
            (
                serde_json::json!({"expected_revision": revision, "extra_args": ["--host", "0.0.0.0"]}),
                "extra_argument_managed",
            ),
            (
                serde_json::json!({"expected_revision": revision, "options": {"top_p": 2}}),
                "invalid_launch_options",
            ),
            (
                serde_json::json!({"expected_revision": revision, "asr_options": {"threads": 2}}),
                "asr_options_unsupported",
            ),
            (
                serde_json::json!({"expected_revision": revision}),
                "options_body",
            ),
            (
                serde_json::json!({"expected_revision": revision, "options": {}, "image_defaults": {}}),
                "options_body",
            ),
        ] {
            let change: SettingsChange = serde_json::from_value(body.clone()).unwrap();
            let error = manager.apply_settings("one", change).await.unwrap_err();
            assert_eq!(error.code(), code, "{body}");
        }
        assert_eq!(manager.options("one").await.unwrap()["revision"], revision);
    }

    #[tokio::test]
    async fn reload_with_active_requests_is_busy_and_saves_nothing() {
        let (_directory, manager) = manager();
        let worker = manager.worker("one").unwrap();
        let before = manager.options("one").await.unwrap();
        worker.active.fetch_add(1, Ordering::AcqRel);
        let error = manager
            .apply_options("one", 1, threads(3), OptionsApply::Reload)
            .await
            .unwrap_err();
        worker.active.fetch_sub(1, Ordering::AcqRel);
        assert_eq!(error.code(), "worker_busy");
        assert_eq!(manager.options("one").await.unwrap(), before);
        assert!(!manager.config_path.exists());
        assert!(Arc::ptr_eq(&manager.worker("one").unwrap(), &worker));
    }

    #[tokio::test]
    async fn failed_hot_reload_restores_previous_options_at_a_newer_revision() {
        let (_directory, manager) = manager();
        let hot = manager.set_policy("one", Policy::Hot, 1).await.unwrap();
        let before = manager.options("one").await.unwrap();
        let error = manager
            .apply_options("one", hot.revision, threads(3), OptionsApply::Reload)
            .await
            .unwrap_err();
        let OptionsError::ReloadFailed {
            cause,
            restored_revision: Some(restored),
            restarted: false,
            ..
        } = error
        else {
            panic!("unexpected reload outcome {error:?}");
        };
        assert_ne!(cause, "options_reload_failed");
        assert!(restored > hot.revision + 1);
        let after = manager.options("one").await.unwrap();
        assert_eq!(after["saved"], before["saved"]);
        assert_eq!(after["revision"], restored);
        let persisted = crate::config::Config::read(&manager.config_path).unwrap();
        let model = &persisted.models[0];
        assert_eq!(model.revision, restored);
        assert_eq!(model.policy, Policy::Hot);
        assert_eq!(
            model
                .execution_profile
                .options()
                .cloned()
                .unwrap_or_default(),
            serde_json::from_value::<LaunchOptions>(before["saved"].clone()).unwrap_or_default()
        );
        let stale = manager
            .apply_options("one", hot.revision, threads(4), OptionsApply::Reload)
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "revision_conflict");
    }

    #[tokio::test]
    async fn startup_puts_back_the_result_an_interrupted_tune_replaced() {
        let (_directory, manager) = manager();
        let revision = manager.options("one").await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        let previous = serde_json::json!({"arguments": ["--ubatch-size", "1024"], "measured_at_ms": 1, "measurements": {}});
        let trial = crate::config::TunedLaunch {
            arguments: vec!["--flash-attn".into(), "on".into()],
            runtime_package: None,
            measured_at_ms: 2,
            measurements: serde_json::json!({"trial": true, "run": "r", "previous": previous}),
        };
        let change = LlamaChange {
            options: None,
            extra_args: None,
            juiced_defaults: None,
            tuned: Some(Some(trial)),
        };
        let saved = manager
            .apply_llama("one", revision, change, OptionsApply::NextLoad)
            .await
            .unwrap();
        let committed = manager.options("one").await.unwrap()["revision"].clone();
        assert_eq!(saved["revision"], committed);
        assert_eq!(manager.interrupted_tunes(), ["one"]);
        manager.recover_interrupted_tunes().await;
        assert!(manager.interrupted_tunes().is_empty());
        let model = &crate::config::Config::read(&manager.config_path)
            .unwrap()
            .models[0];
        assert_eq!(
            model.tuned.as_ref().unwrap().arguments,
            ["--ubatch-size", "1024"]
        );
    }

    #[tokio::test]
    async fn startup_clears_an_interrupted_trial_whose_earlier_result_is_invalid() {
        let (_directory, manager) = manager();
        let revision = manager.options("one").await.unwrap()["revision"]
            .as_u64()
            .unwrap();
        let previous = serde_json::json!({"arguments": ["--host", "0.0.0.0"], "measured_at_ms": 1, "measurements": {}});
        let change = LlamaChange {
            options: None,
            extra_args: None,
            juiced_defaults: None,
            tuned: Some(Some(crate::config::TunedLaunch {
                arguments: Vec::new(),
                runtime_package: None,
                measured_at_ms: 2,
                measurements: serde_json::json!({"trial": true, "run": "r", "previous": previous}),
            })),
        };
        manager
            .apply_llama("one", revision, change, OptionsApply::NextLoad)
            .await
            .unwrap();
        manager.recover_interrupted_tunes().await;
        let model = &crate::config::Config::read(&manager.config_path)
            .unwrap()
            .models[0];
        assert_eq!(model.tuned, None);
    }

    #[test]
    fn tuned_typed_flags_need_a_valid_value() {
        let tuned = |arguments: &[&str]| crate::config::TunedLaunch {
            arguments: arguments
                .iter()
                .map(|&argument| argument.to_owned())
                .collect(),
            runtime_package: None,
            measured_at_ms: 1,
            measurements: serde_json::Value::Null,
        };
        assert!(validate_tuned(&tuned(&["--ubatch-size", "1024", "--flash-attn", "on"])).is_ok());
        assert!(validate_tuned(&tuned(&["--ubatch-size", "banana"])).is_err());
        assert!(validate_tuned(&tuned(&["--flash-attn", "sometimes"])).is_err());
        assert!(validate_tuned(&tuned(&["--ubatch-size"])).is_err());
    }

    #[tokio::test]
    async fn failed_hot_reload_restores_the_defaults_switch_and_tuned_result() {
        let (_directory, manager) = manager();
        let hot = manager.set_policy("one", Policy::Hot, 1).await.unwrap();
        let tuned = crate::config::TunedLaunch {
            arguments: vec!["--ubatch-size".into(), "1024".into()],
            runtime_package: None,
            measured_at_ms: 1,
            measurements: serde_json::Value::Null,
        };
        let error = manager
            .apply_llama(
                "one",
                hot.revision,
                LlamaChange {
                    options: None,
                    extra_args: None,
                    juiced_defaults: Some(false),
                    tuned: Some(Some(tuned)),
                },
                OptionsApply::Reload,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            OptionsError::ReloadFailed {
                restored_revision: Some(_),
                ..
            }
        ));
        let model = &crate::config::Config::read(&manager.config_path)
            .unwrap()
            .models[0];
        assert!(model.juiced_defaults);
        assert_eq!(model.tuned, None);
    }
}
