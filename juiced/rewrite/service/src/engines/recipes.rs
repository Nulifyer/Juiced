//! What Juiced knows about specific models: `model_recipes.json`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "_comment")]
    _comment: String,
    schema_version: u32,
    families: BTreeMap<String, Vec<String>>,
    recipes: Vec<Recipe>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe {
    #[cfg_attr(not(test), expect(dead_code))]
    id: String,
    #[serde(rename = "match")]
    matches: Matches,
    load: Option<Launch>,
    #[serde(default)]
    speed: Vec<Speed>,
    sampling: Option<Sampling>,
    thinking: Option<Thinking>,
    speech: Option<Speech>,
    image: Option<Map<String, Value>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Matches {
    repo: Vec<String>,
    basename: Vec<String>,
    architecture: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceKind {
    /// Measured by this project.
    Measured,
    /// The publisher's own advice, on the model card.
    Publisher,
    /// Someone else's setup, not tried here.
    Community,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub kind: EvidenceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The engine build it was measured on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    pub launch: Vec<String>,
    pub reason: String,
    pub evidence: Evidence,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speed {
    pub backends: Vec<String>,
    pub launch: Vec<String>,
    pub reason: String,
    pub evidence: Evidence,
}

/// Sampler values by whether the model thinks before it answers.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sampling {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_thinking: Option<Map<String, Value>>,
    pub reason: String,
    pub evidence: Evidence,
}

/// The level a chat request thinks at when neither it nor the operator chose one.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Thinking {
    pub level: String,
    pub reason: String,
    pub evidence: Evidence,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Speech {
    pub max_seconds: u32,
    pub languages: Vec<String>,
    #[serde(skip_serializing)]
    pub evidence: Evidence,
}

fn file() -> &'static File {
    static FILE: OnceLock<File> = OnceLock::new();
    FILE.get_or_init(|| {
        let file: File = serde_json::from_str(include_str!("../model_recipes.json"))
            .expect("the compiled recipes are valid");
        assert_eq!(file.schema_version, 2, "the compiled recipes are version 2");
        file
    })
}

/// Sampler and template arguments for every model of a GGUF architecture.
pub fn family(architecture: Option<&str>) -> &'static [String] {
    architecture
        .and_then(|name| file().families.get(name))
        .map_or(&[], Vec::as_slice)
}

/// The names a GGUF file gives itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Names<'a> {
    pub basename: Option<&'a str>,
    pub architecture: Option<&'a str>,
}

fn named(list: &[String], wanted: Option<&str>) -> bool {
    wanted
        .map(str::trim)
        .is_some_and(|wanted| list.iter().any(|name| name.eq_ignore_ascii_case(wanted)))
}

fn find<T>(names: Names<'_>, content: impl Fn(&'static Recipe) -> Option<T>) -> Option<T> {
    let recipes = &file().recipes;
    recipes
        .iter()
        .filter(|recipe| named(&recipe.matches.basename, names.basename))
        .find_map(&content)
        .or_else(|| {
            recipes
                .iter()
                .filter(|recipe| named(&recipe.matches.architecture, names.architecture))
                .find_map(&content)
        })
}

pub fn load(names: Names<'_>) -> Option<&'static Launch> {
    find(names, |recipe| recipe.load.as_ref())
}

/// Every measured speed block for the model, whatever it was measured on.
pub fn speeds(names: Names<'_>) -> &'static [Speed] {
    find(names, |recipe| {
        (!recipe.speed.is_empty()).then_some(recipe.speed.as_slice())
    })
    .unwrap_or_default()
}

pub fn speed(names: Names<'_>, backend: Option<&str>) -> Option<&'static Speed> {
    let backend = backend?;
    speeds(names)
        .iter()
        .find(|speed| speed.backends.iter().any(|name| name == backend))
}

pub fn sampling(names: Names<'_>) -> Option<&'static Sampling> {
    find(names, |recipe| recipe.sampling.as_ref())
}

pub fn thinking(names: Names<'_>) -> Option<&'static Thinking> {
    find(names, |recipe| recipe.thinking.as_ref())
}

pub fn speech(names: Names<'_>) -> Option<&'static Speech> {
    find(names, |recipe| recipe.speech.as_ref())
}

/// Image defaults for a model downloaded from `repo`. A file name can't tell a turbo model from
/// its base, so only the exact repository counts.
pub fn image(repo: &str) -> Option<&'static Map<String, Value>> {
    file()
        .recipes
        .iter()
        .filter(|recipe| named(&recipe.matches.repo, Some(repo)))
        .find_map(|recipe| recipe.image.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_recipe_matches_something_and_says_where_it_comes_from() {
        let mut ids = std::collections::BTreeSet::new();
        for recipe in &file().recipes {
            let id = &recipe.id;
            assert!(ids.insert(id), "{id} is listed twice");
            let keys = &recipe.matches;
            assert!(
                keys.repo.len() + keys.basename.len() + keys.architecture.len() > 0,
                "{id} matches nothing"
            );
            for speed in &recipe.speed {
                assert!(!speed.backends.is_empty(), "{id} names no backend");
                assert_eq!(speed.evidence.kind, EvidenceKind::Measured, "{id}");
                assert!(speed.evidence.host.is_some(), "{id} names no host");
            }
            if let Some(thinking) = &recipe.thinking {
                assert_eq!(thinking.evidence.kind, EvidenceKind::Measured, "{id}");
            }
            if let Some(image) = &recipe.image {
                assert!(!keys.repo.is_empty(), "{id}: images match by repository");
                crate::media::apply_image_defaults(&[], image).expect(id);
            }
            for set in recipe
                .sampling
                .iter()
                .flat_map(|sampling| [&sampling.thinking, &sampling.no_thinking])
                .flatten()
            {
                for (field, value) in set {
                    assert!(
                        crate::model_discovery::SAMPLER_FIELDS.contains(&field.as_str())
                            && value.is_number(),
                        "{id}: {field}"
                    );
                }
            }
        }
    }

    #[test]
    fn families_match_the_defaults_adopted_models_keep() {
        let adopted: BTreeMap<String, Value> =
            serde_json::from_str(include_str!("../../resources/architecture_defaults.json"))
                .unwrap();
        let adopted: BTreeMap<_, _> = adopted
            .into_iter()
            .filter(|(name, _)| !name.starts_with('_'))
            .map(|(name, entry)| {
                let words = entry["llamacpp_args"].as_str().unwrap();
                (name, words.replace('\'', ""))
            })
            .collect();
        let families: BTreeMap<_, _> = file()
            .families
            .iter()
            .map(|(name, arguments)| (name.clone(), arguments.join(" ")))
            .collect();
        assert_eq!(families, adopted);
    }

    #[test]
    fn speed_applies_only_on_the_backend_it_was_measured_on() {
        let qwen = Names {
            basename: Some("qwen4-35b-a3b"),
            architecture: Some("qwen4exp"),
        };
        assert!(speed(qwen, Some("rocm")).is_some());
        for backend in [Some("cuda"), Some("vulkan"), Some("cpu"), None] {
            assert!(speed(qwen, backend).is_none(), "{backend:?}");
        }
        assert!(load(qwen).is_some());
        assert_eq!(speeds(qwen).len(), 1);
        assert!(sampling(qwen).unwrap().no_thinking.is_some());
        assert!(speeds(Names::default()).is_empty());
    }

    #[test]
    fn image_defaults_need_the_exact_repository() {
        assert_eq!(image("StabilityAI/sd-turbo").unwrap()["steps"], 4);
        assert!(image("someone/sd-turbo-merge").is_none());
    }
}
