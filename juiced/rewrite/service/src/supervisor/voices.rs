use super::*;
use serde_json::{Value, json};

const MAX_VOICE_MODELS: usize = 64;

/// The codes multilingual whisper checkpoints use.
const WHISPER_LANGUAGES: &str = "af am ar as az ba be bg bn bo br bs ca cs cy da de el en es et eu fa fi fo fr gl gu ha haw he hi hr ht hu hy id is it ja jw ka kk km kn ko la lb ln lo lt lv mg mi mk ml mn mr ms mt my ne nl nn no oc pa pl ps pt ro ru sa sd si sk sl sn so sq sr su sv sw ta te tg th tk tl tr tt uk ur uz vi yi yo yue zh";

fn known_languages(adapter: crate::config::Provider, path: &std::path::Path) -> Vec<String> {
    match adapter {
        crate::config::Provider::WhisperCpp
            if crate::engines::models::multilingual_whisper(path) =>
        {
            WHISPER_LANGUAGES.split(' ').map(str::to_owned).collect()
        }
        crate::config::Provider::LlamaCpp => discovery::recipe_languages(path),
        _ => Vec::new(),
    }
}

impl Manager {
    /// The voice a speech request runs with: a saved voice's meaning, the client's own words, or
    /// the model's default. `None` leaves the choice to an engine without a voice list.
    pub(crate) async fn request_voice(
        &self,
        model: &str,
        requested: Option<&str>,
    ) -> Option<String> {
        let named = requested
            .map(str::trim)
            .filter(|voice| !voice.is_empty() && !voice.eq_ignore_ascii_case("default"));
        let Ok((worker, _)) = self.resolve_model(model) else {
            return named.map(str::to_owned);
        };
        let saved = self.request_defaults(&worker.spec.id);
        if let Some(voice) = named.or(saved.voice.as_deref()) {
            let voice = saved.saved_voice(voice).map_or(voice, |(_, voice)| voice);
            return Some(voice.to_owned());
        }
        if worker.spec.execution_profile.adapter != crate::config::Provider::Kokoros {
            return None;
        }
        Some(crate::voice::default_voice(
            &crate::voice::listed_voices(self, &worker.spec.id).await,
        ))
    }

    /// Languages a transcription model is known to take; English when nothing says more.
    pub(crate) async fn transcription_languages(&self, id: &str) -> Vec<String> {
        let mut languages = match self.worker(id) {
            Ok(worker) => {
                let (adapter, path) = (
                    worker.spec.execution_profile.adapter,
                    worker.spec.model_file.clone(),
                );
                tokio::task::spawn_blocking(move || known_languages(adapter, &path))
                    .await
                    .unwrap_or_default()
            }
            Err(_) => Vec::new(),
        };
        if languages.is_empty() {
            languages.push("en".to_owned());
        }
        if let Some(language) = self.request_defaults(id).language
            && !languages.contains(&language)
        {
            languages.push(language);
        }
        languages
    }

    /// Voices come from each speech model's retained voice-pack companion, so listing them
    /// never starts a worker.
    pub async fn voices(&self, model: Option<&str>) -> Result<Vec<Value>, ApiError> {
        let workers = match model {
            Some(id) => {
                let worker = self.worker(id)?;
                if !worker.spec.operations.contains(&Operation::Speech) {
                    return Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "voices_unavailable",
                        "This model is not a text-to-speech model.",
                    ));
                }
                vec![worker]
            }
            None => self
                .worker_snapshot()
                .into_iter()
                .filter(|worker| worker.spec.operations.contains(&Operation::Speech))
                .take(MAX_VOICE_MODELS)
                .collect(),
        };
        if workers.is_empty() {
            return Ok(Vec::new());
        }
        let store = self.artifacts().ok();
        struct Request {
            id: String,
            pack: bool,
            defaults: crate::config::RequestDefaults,
            artifact: Option<String>,
            set: Option<String>,
            in_place: Option<PathBuf>,
        }
        let requests: Vec<Request> = workers
            .iter()
            .map(|worker| Request {
                id: worker.spec.id.clone(),
                pack: worker.spec.execution_profile.adapter == crate::config::Provider::Kokoros,
                defaults: self.request_defaults(&worker.spec.id),
                artifact: worker.spec.artifact.clone(),
                set: worker.spec.artifact_set.clone(),
                in_place: worker
                    .spec
                    .companions
                    .iter()
                    .find(|companion| companion.role == crate::artifacts::ArtifactRole::Voice)
                    .map(|companion| companion.path.clone()),
            })
            .collect();
        tokio::task::spawn_blocking(move || {
            requests
                .into_iter()
                .map(|request| {
                    let listed = if !request.pack {
                        Ok(Vec::new())
                    } else if let Some(path) = &request.in_place {
                        crate::engines::models::voices(path).map_err(|error| match error {
                            crate::engines::models::FormatError::Invalid(code) => code,
                            crate::engines::models::FormatError::Unavailable => {
                                "voice_pack_missing"
                            }
                            _ => "invalid_voice_pack",
                        })
                    } else {
                        request
                            .artifact
                            .ok_or("voice_pack_unmanaged")
                            .and_then(|artifact| {
                                let store = store.as_ref().ok_or("voice_pack_unmanaged")?;
                                store
                                    .hold_binding_with(&artifact, request.set.as_deref(), true)
                                    .map_err(|error| error.code())
                            })
                            .and_then(|lease| {
                                let (_, _, path) = lease
                                    .companions()
                                    .into_iter()
                                    .find(|(_, role, _)| {
                                        *role == crate::artifacts::ArtifactRole::Voice
                                    })
                                    .ok_or("voice_pack_missing")?;
                                crate::engines::models::voices(path).map_err(|error| match error {
                                    crate::engines::models::FormatError::Invalid(code) => code,
                                    _ => "invalid_voice_pack",
                                })
                            })
                    };
                    let (voices, error) = match listed {
                        Ok(voices) => (voices, None),
                        Err(code) => (Vec::new(), Some(code)),
                    };
                    let default = request
                        .defaults
                        .voice
                        .or_else(|| request.pack.then(|| crate::voice::default_voice(&voices)));
                    json!({
                        "model": request.id, "voices": voices, "error": error,
                        "default": default, "saved": request.defaults.voices,
                    })
                })
                .collect()
        })
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "voice_listing_interrupted",
                "The voice listing was interrupted.",
            )
        })
    }
}
