use super::*;

const DEFAULTS_FILE: &str = "wyoming-defaults.json";
const DEFAULTS_BYTES: u64 = 4096;

pub(super) fn load_defaults(
    root: Option<&crate::storage::DirectoryLease>,
) -> crate::wyoming::Defaults {
    root.and_then(|root| root.read_bytes(DEFAULTS_FILE, DEFAULTS_BYTES).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Manager {
    pub(crate) async fn wyoming_default(
        &self,
        voice: crate::wyoming::Voice,
        enabled: &[String],
    ) -> Option<String> {
        let registered: std::collections::BTreeSet<String> = self
            .catalog()
            .await
            .into_iter()
            .map(|model| model.id)
            .collect();
        let mut defaults = self
            .wyoming_defaults
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let before = defaults.clone();
        let chosen = defaults.choose(voice, enabled, |model| registered.contains(model));
        if *defaults != before
            && let Some(root) = &self.config_root
            && let Err(error) = root.write_json(DEFAULTS_FILE, &*defaults)
        {
            self.logs().service(
                crate::logs::Level::Warning,
                &format!("Wyoming's default model could not be saved: {error}"),
            );
        }
        chosen
    }

    pub async fn wyoming_settings(&self) -> (crate::wyoming::Settings, u64) {
        let config = self.config.lock().await;
        if config.wyoming.is_default() {
            let enabled = std::env::var("JUICED_WYOMING_ENABLED").ok();
            let uri = std::env::var("JUICED_WYOMING_URI").ok();
            match crate::wyoming::Settings::from_environment(enabled.as_deref(), uri.as_deref()) {
                Some(Ok(settings)) => return (settings, config.generation),
                Some(Err(message)) => self.logs().service(
                    crate::logs::Level::Error,
                    &format!("JUICED_WYOMING_URI is ignored: {message}"),
                ),
                None => {}
            }
        }
        (config.wyoming.clone(), config.generation)
    }

    pub async fn configure_wyoming(
        self: &Arc<Self>,
        settings: crate::wyoming::Settings,
        expected_generation: u64,
    ) -> Result<u64, ApiError> {
        let config = self.config.clone().lock_owned().await;
        if config.generation != expected_generation {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "revision_conflict",
                "Configuration changed. Refresh before changing Wyoming settings.",
            ));
        }
        let mut next = config.clone();
        next.wyoming = settings;
        next.generation = next.generation.checked_add(1).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "revision_exhausted",
                "Configuration generation cannot advance.",
            )
        })?;
        let generation = next.generation;
        let outcome = self
            .publish_configuration(config, next, publication::Effect::ConfigOnly)
            .await?;
        if outcome.warning {
            self.verify_storage().await?;
            return Err(ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "configuration_durability",
                "Wyoming settings committed but directory durability is unconfirmed.",
            ));
        }
        Ok(generation)
    }
}
