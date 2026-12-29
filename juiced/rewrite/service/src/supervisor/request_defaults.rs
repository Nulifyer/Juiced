//! Values Juiced fills in when a client's request leaves them out. They apply per request, so
//! changing one never restarts the model.

use super::{Manager, publication};
use crate::{
    ApiError,
    config::{Config, ModelSpec, Operation, Provider, RequestDefaults},
};
use axum::http::StatusCode;
use serde::Deserialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// Omitted leaves a value as it is; `null` clears it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestDefaultsChange {
    #[serde(default, deserialize_with = "present")]
    pub thinking: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub language: Option<Option<String>>,
}

fn present<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(deserializer).map(Some)
}

#[derive(Default)]
pub(super) struct Saved(Mutex<HashMap<String, RequestDefaults>>);

impl Saved {
    pub(super) fn new(config: &Config) -> Self {
        let saved = Self::default();
        saved.refresh(config);
        saved
    }

    pub(super) fn refresh(&self, config: &Config) {
        *self.0.lock().unwrap_or_else(|error| error.into_inner()) = config
            .models
            .iter()
            .filter_map(|model| Some((model.id.clone(), model.request_defaults.clone()?)))
            .collect();
    }

    pub(super) fn get(&self, id: &str) -> RequestDefaults {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(id)
            .cloned()
            .unwrap_or_default()
    }
}

fn invalid(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, message)
}

/// Whether a request's language reaches the engine, or the engine picks it alone.
fn reads_language(spec: &ModelSpec) -> bool {
    spec.operations.contains(&Operation::Transcription)
        && matches!(
            spec.execution_profile.adapter,
            Provider::WhisperCpp | Provider::LlamaCpp
        )
}

fn reads_thinking(spec: &ModelSpec) -> bool {
    spec.operations.contains(&Operation::Chat) && spec.execution_profile.adapter.llama_server()
}

fn apply(spec: &mut ModelSpec, change: &RequestDefaultsChange) -> Result<(), ApiError> {
    let mut defaults = spec.request_defaults.clone().unwrap_or_default();
    if let Some(thinking) = &change.thinking {
        if thinking.is_some() && !reads_thinking(spec) {
            return Err(invalid(
                "thinking_default_unsupported",
                "A default thinking level applies only to chat models on llama.cpp.",
            ));
        }
        defaults.thinking = thinking
            .as_deref()
            .map(|level| {
                RequestDefaults::thinking_level(level).ok_or_else(|| {
                    invalid(
                        "invalid_thinking_default",
                        "thinking must be none or a level name such as low, medium or high.",
                    )
                })
            })
            .transpose()?;
    }
    if let Some(language) = &change.language {
        if language.is_some() && !reads_language(spec) {
            return Err(invalid(
                "language_default_unsupported",
                "This model's engine doesn't take a language.",
            ));
        }
        defaults.language = language
            .as_deref()
            .filter(|language| !language.eq_ignore_ascii_case("auto"))
            .map(|language| {
                RequestDefaults::language_code(language).ok_or_else(|| {
                    invalid(
                        "invalid_language_default",
                        "language must be auto or a two- or three-letter language code.",
                    )
                })
            })
            .transpose()?;
    }
    spec.request_defaults = (defaults != RequestDefaults::default()).then_some(defaults);
    Ok(())
}

impl Manager {
    pub(crate) fn request_defaults(&self, id: &str) -> RequestDefaults {
        self.request_defaults.get(id)
    }

    /// The language a transcription runs with when the client named none.
    pub(crate) fn default_language(&self, id: &str) -> String {
        self.request_defaults(id)
            .language
            .unwrap_or_else(|| "auto".to_owned())
    }

    pub(super) fn request_defaults_view(&self, id: &str) -> serde_json::Value {
        let Ok(worker) = self.worker(id) else {
            return serde_json::Value::Null;
        };
        let saved = self.request_defaults(id);
        let mut view = serde_json::Map::new();
        if reads_thinking(&worker.spec) {
            view.insert("thinking".into(), serde_json::json!(saved.thinking));
        }
        if reads_language(&worker.spec) {
            view.insert("language".into(), serde_json::json!(saved.language));
        }
        view.into()
    }

    pub async fn set_request_defaults(
        self: &Arc<Self>,
        id: &str,
        change: RequestDefaultsChange,
    ) -> Result<serde_json::Value, ApiError> {
        if change.thinking.is_none() && change.language.is_none() {
            return Err(invalid(
                "request_defaults_body",
                "Send thinking or language.",
            ));
        }
        let config = self.config.clone().lock_owned().await;
        let mut next = config.clone();
        let spec = next
            .models
            .iter_mut()
            .find(|model| model.id == id)
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::NOT_FOUND,
                    "unknown_model",
                    "The model is not registered.",
                )
            })?;
        apply(spec, &change)?;
        next.generation = next.generation.checked_add(1).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "revision_exhausted",
                "The configuration revision cannot advance.",
            )
        })?;
        let outcome = self
            .publish_configuration(config, next, publication::Effect::ConfigOnly)
            .await?;
        if outcome.warning {
            self.verify_storage().await?;
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "configuration_durability",
                "The default was saved, but directory durability is unconfirmed.",
            ));
        }
        Ok(serde_json::json!({"model": id, "request_defaults": self.request_defaults_view(id)}))
    }
}
