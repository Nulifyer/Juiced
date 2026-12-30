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
    collections::{BTreeMap, HashMap},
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
    #[serde(default, deserialize_with = "present")]
    pub voice: Option<Option<String>>,
    /// Saved voices to add, change or, with `null`, remove. The others stay.
    #[serde(default)]
    pub voices: Option<BTreeMap<String, Option<String>>>,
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

fn speaks(spec: &ModelSpec) -> bool {
    spec.operations.contains(&Operation::Speech)
}

/// `pack` holds the engine's own voices when it lists any.
fn checked_voice(spec: &ModelSpec, pack: &[String], voice: &str) -> Result<String, ApiError> {
    let voice = RequestDefaults::voice_text(voice).ok_or_else(|| {
        invalid(
            "invalid_voice",
            "A voice must be nonempty text of at most 1024 bytes.",
        )
    })?;
    if spec.execution_profile.adapter != Provider::Kokoros {
        return Ok(voice);
    }
    if !crate::media::valid_voice_selection(&voice) {
        return Err(invalid(
            "invalid_voice",
            "Use a voice of this model, or a blend like af_sarah.4+af_nicole.6.",
        ));
    }
    let known = |name: &str| {
        pack.iter().any(|listed| listed == name)
            || (!voice.contains('+')
                && crate::media::OPENAI_VOICE_ALIASES
                    .iter()
                    .any(|(alias, _)| *alias == name))
    };
    match voice
        .split('+')
        .map(|part| part.split('.').next().unwrap_or(part))
        .find(|name| !pack.is_empty() && !known(name))
    {
        Some(missing) => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "voice_unknown",
            format!("This model has no voice named {missing}."),
        )),
        None => Ok(voice),
    }
}

fn apply_voices(
    spec: &ModelSpec,
    defaults: &mut RequestDefaults,
    pack: &[String],
    change: &RequestDefaultsChange,
) -> Result<(), ApiError> {
    if change.voice.is_none() && change.voices.is_none() {
        return Ok(());
    }
    if !speaks(spec) {
        return Err(invalid(
            "voice_default_unsupported",
            "Voices apply only to text-to-speech models.",
        ));
    }
    for (name, voice) in change.voices.iter().flatten() {
        let name = RequestDefaults::voice_name(name).ok_or_else(|| {
            invalid(
                "invalid_voice_name",
                "Name a voice with up to 64 letters, digits, spaces, dashes or underscores. The name default is taken.",
            )
        })?;
        let replaced = defaults
            .saved_voice(&name)
            .map(|(saved, _)| saved.to_owned());
        if let Some(saved) = &replaced {
            defaults.voices.remove(saved);
        }
        let was_default = replaced.is_some() && defaults.voice == replaced;
        match voice {
            None if was_default => defaults.voice = None,
            None => {}
            Some(voice) => {
                if pack.contains(&name) {
                    return Err(invalid(
                        "voice_name_taken",
                        "This model already has a voice with that name.",
                    ));
                }
                let voice = checked_voice(spec, pack, voice)?;
                if was_default {
                    defaults.voice = Some(name.clone());
                }
                defaults.voices.insert(name, voice);
            }
        }
    }
    if defaults.voices.len() > RequestDefaults::MAX_SAVED_VOICES {
        return Err(invalid(
            "too_many_voices",
            "A model keeps at most 32 saved voices. Remove one first.",
        ));
    }
    if let Some(voice) = &change.voice {
        defaults.voice = match voice {
            None => None,
            Some(voice) => Some(match defaults.saved_voice(voice) {
                Some((name, _)) => name.to_owned(),
                None => checked_voice(spec, pack, voice)?,
            }),
        };
    }
    Ok(())
}

fn apply(
    spec: &mut ModelSpec,
    pack: &[String],
    change: &RequestDefaultsChange,
) -> Result<(), ApiError> {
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
    apply_voices(spec, &mut defaults, pack, change)?;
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
        if speaks(&worker.spec) {
            view.insert("voice".into(), serde_json::json!(saved.voice));
            view.insert("voices".into(), serde_json::json!(saved.voices));
        }
        view.into()
    }

    pub async fn set_request_defaults(
        self: &Arc<Self>,
        id: &str,
        change: RequestDefaultsChange,
    ) -> Result<serde_json::Value, ApiError> {
        if change.thinking.is_none()
            && change.language.is_none()
            && change.voice.is_none()
            && change.voices.is_none()
        {
            return Err(invalid(
                "request_defaults_body",
                "Send thinking, language, voice or voices.",
            ));
        }
        let pack = if change.voice.is_some() || change.voices.is_some() {
            crate::voice::listed_voices(self, id).await
        } else {
            Vec::new()
        };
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
        apply(spec, &pack, &change)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model(adapter: Provider, operation: Operation) -> ModelSpec {
        let crate::config::Registration(mut spec) = serde_json::from_value(json!({
            "id": "voice", "model_file": "/models/voice",
            "execution_profile": {"schema_version": 1, "adapter": "llama-cpp",
                "implementation_id": "llama-cpp", "command": "/opt/engine",
                "args": ["--host", "127.0.0.1", "--port", "{port}", "--model", "{model}"],
                "options": {"context_tokens": 4096, "parallel_slots": 1}},
            "resident_bytes": 1, "max_inflight": 1, "operations": ["chat/completions"],
        }))
        .unwrap();
        spec.execution_profile.adapter = adapter;
        spec.operations = vec![operation];
        spec
    }

    fn change(value: serde_json::Value) -> RequestDefaultsChange {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn saved_voices_keep_the_default_in_step() {
        let pack = ["af_heart", "am_adam"].map(str::to_owned);
        let mut spec = model(Provider::Kokoros, Operation::Speech);
        let mut set = |value| apply(&mut spec, &pack, &change(value)).map(|()| spec.clone());
        let voice = |spec: &ModelSpec| spec.request_defaults.clone().unwrap_or_default();

        let saved = set(json!({"voices": {"Kitchen": "af_heart.4+am_adam.6"}, "voice": "kitchen"}))
            .unwrap();
        assert_eq!(voice(&saved).voice.as_deref(), Some("Kitchen"));
        let renamed = set(json!({"voices": {"KITCHEN": "am_adam"}})).unwrap();
        assert_eq!(voice(&renamed).voice.as_deref(), Some("KITCHEN"));
        assert_eq!(
            voice(&renamed).saved_voice(" kitchen "),
            Some(("KITCHEN", "am_adam"))
        );
        for (value, code) in [
            (json!({"voice": "af_missing"}), "voice_unknown"),
            (json!({"voice": "alloy+af_heart"}), "voice_unknown"),
            (json!({"voice": "../x"}), "invalid_voice"),
            (
                json!({"voices": {"Default": "af_heart"}}),
                "invalid_voice_name",
            ),
            (json!({"voices": {"a/b": "af_heart"}}), "invalid_voice_name"),
            (
                json!({"voices": {"am_adam": "af_heart"}}),
                "voice_name_taken",
            ),
        ] {
            assert_eq!(set(value.clone()).unwrap_err().code, code, "{value}");
        }
        assert!(set(json!({"voice": "alloy"})).is_ok());
        set(json!({"voice": "KITCHEN"})).unwrap();
        let cleared = set(json!({"voices": {"kitchen": null}})).unwrap();
        assert!(cleared.request_defaults.is_none());
    }

    #[test]
    fn a_described_voice_is_plain_text_and_other_models_take_none() {
        let mut moss = model(Provider::OpenMoss, Operation::Speech);
        apply(
            &mut moss,
            &[],
            &change(json!({"voices": {"Narrator": " A calm older narrator "}})),
        )
        .unwrap();
        assert_eq!(
            moss.request_defaults.unwrap().saved_voice("narrator"),
            Some(("Narrator", "A calm older narrator"))
        );
        let mut chat = model(Provider::LlamaCpp, Operation::Chat);
        assert_eq!(
            apply(&mut chat, &[], &change(json!({"voice": "af_heart"})))
                .unwrap_err()
                .code,
            "voice_default_unsupported"
        );
    }
}
