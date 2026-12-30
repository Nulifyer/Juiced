//! What each saved launch setting of the llama.cpp, image and asr4all engines is called, takes
//! and changes, so clients can offer them without a list of their own. The other engines
//! describe theirs in `engine_settings`.

use crate::config::Provider;
use serde_json::Value;
use std::sync::LazyLock;

static FIELDS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("launch_fields.json")).expect("launch fields")
});

pub fn fields(provider: Provider) -> Option<&'static Value> {
    let group = match provider {
        Provider::LlamaCpp | Provider::IkLlamaCpp => "llama",
        Provider::StableDiffusionCpp => "image",
        Provider::Asr4all => "asr",
        _ => return None,
    };
    FIELDS.get(group)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::LaunchOptions;
    use serde_json::{Map, json};

    fn each(provider: Provider) -> impl Iterator<Item = &'static Value> {
        fields(provider).unwrap().as_array().unwrap().iter()
    }

    /// Values the service must accept for a field, then values it must refuse.
    fn samples(field: &Value) -> (Vec<Value>, Vec<Value>) {
        let whole = field["kind"] != "decimal";
        let number = |value: f64| {
            if whole {
                json!(value as i64)
            } else {
                json!(value)
            }
        };
        match field["kind"].as_str().unwrap() {
            "count" | "signed" | "decimal" => {
                let (min, max) = (
                    field["min"].as_f64().unwrap(),
                    field["max"].as_f64().unwrap(),
                );
                (
                    vec![number(min), number(max)],
                    vec![number(min - 1.0), number(max + 1.0)],
                )
            }
            "choice" => (
                field["choices"].as_array().unwrap().clone(),
                vec![json!("no-such-choice")],
            ),
            "name" => (vec![json!("euler")], vec![json!("has space")]),
            "list" => (vec![json!("CUDA0,CUDA1")], vec![json!("CUDA0;x")]),
            kind => panic!("unknown kind {kind}"),
        }
    }

    fn agrees(provider: Provider, accepts: impl Fn(&str, &Value) -> bool) {
        for field in each(provider) {
            let key = field["key"].as_str().unwrap();
            let (good, bad) = samples(field);
            for value in good {
                assert!(accepts(key, &value), "{key} refuses {value}");
            }
            for value in bad {
                assert!(!accepts(key, &value), "{key} accepts {value}");
            }
            assert!(["common", "advanced"].contains(&field["tier"].as_str().unwrap()));
        }
    }

    #[test]
    fn every_field_takes_what_the_service_accepts() {
        agrees(Provider::LlamaCpp, |key, value| {
            serde_json::from_value::<LaunchOptions>(json!({key: value}))
                .is_ok_and(|options| options.validate().is_ok())
        });
        agrees(Provider::StableDiffusionCpp, |key, value| {
            let patch = Map::from_iter([(key.to_owned(), value.clone())]);
            crate::media::apply_image_defaults(&[], &patch).is_ok()
        });
        agrees(Provider::Asr4all, |key, value| {
            let patch = Map::from_iter([(key.to_owned(), value.clone())]);
            crate::profiles::apply_asr_options(&[], &patch).is_ok()
        });
    }

    #[test]
    fn every_saved_setting_has_a_field() {
        let keys = |provider| -> Vec<&str> {
            each(provider)
                .map(|field| field["key"].as_str().unwrap())
                .collect()
        };
        for (key, _) in crate::media::IMAGE_DEFAULTS {
            assert!(keys(Provider::StableDiffusionCpp).contains(key), "{key}");
        }
        for (key, _) in crate::profiles::ASR_OPTIONS {
            assert!(keys(Provider::Asr4all).contains(&key), "{key}");
        }
    }
}
