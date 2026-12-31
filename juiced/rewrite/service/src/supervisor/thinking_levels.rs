//! The thinking levels each engine reported for a chat template, kept so that a model still lists
//! them while it is unloaded. An engine update keeps the old answer until the next load.

use crate::{
    config::{ModelSpec, Provider},
    model_discovery::{LaunchFacts, digest},
    storage::DirectoryLease,
};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

const FILE: &str = "thinking-levels.json";
const FILE_BYTES: u64 = 1024 * 1024;
const ENTRIES: usize = 2048;

#[derive(Default)]
pub(super) struct ThinkingLevels(Mutex<HashMap<String, Vec<String>>>);

/// What decides the levels: the engine, the file's template and any template the launch puts in
/// its place. Models that share these share an answer.
pub(super) fn key(spec: &ModelSpec, launch: &LaunchFacts, template: Option<&str>) -> String {
    let provider: Provider = spec.execution_profile.adapter;
    let replaced = launch.template_source.as_ref().map(|source| {
        let file = std::fs::metadata(source)
            .ok()
            .filter(std::fs::Metadata::is_file);
        let modified = file.as_ref().and_then(|file| file.modified().ok());
        format!("{source}\0{:?}\0{modified:?}", file.map(|file| file.len()))
    });
    digest(
        format!(
            "{provider:?}\0{}\0{}\0{}",
            launch.jinja,
            template.unwrap_or_default(),
            replaced.unwrap_or_default()
        )
        .as_bytes(),
    )
}

impl ThinkingLevels {
    pub(super) fn load(root: Option<&DirectoryLease>) -> Self {
        let levels = root
            .and_then(|root| root.read_bytes(FILE, FILE_BYTES).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .filter(|file| file["schema_version"] == 1)
            .and_then(|mut file| serde_json::from_value(file["templates"].take()).ok())
            .unwrap_or_default();
        Self(Mutex::new(levels))
    }

    pub(super) fn get(&self, key: &str) -> Option<Vec<String>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    pub(super) fn store(&self, root: Option<&DirectoryLease>, key: &str, levels: &[String]) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.get(key).is_some_and(|known| known == levels) {
            return;
        }
        if known.len() >= ENTRIES {
            known.clear();
        }
        known.insert(key.to_owned(), levels.to_vec());
        if let Some(root) = root {
            let templates: Map<String, Value> = known
                .iter()
                .map(|(key, levels)| (key.clone(), json!(levels)))
                .collect();
            let _ = root.write_json(FILE, &json!({"schema_version": 1, "templates": templates}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ModelSpec {
        let crate::config::Registration(spec) = serde_json::from_value(json!({
            "id": "table", "model_file": "/models/a.gguf",
            "execution_profile": {"schema_version": 1, "adapter": "llama-cpp",
                "implementation_id": "llama-cpp", "command": "/opt/llama/llama-server",
                "args": ["--host", "127.0.0.1", "--port", "{port}", "--model", "{model}"],
                "options": {"context_tokens": 4096, "gpu_layers": 99, "parallel_slots": 1}},
            "resident_bytes": 1, "max_inflight": 1, "operations": ["chat/completions"],
        }))
        .unwrap();
        spec
    }

    #[test]
    fn only_what_changes_the_template_changes_the_key() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("chat.jinja");
        std::fs::write(&file, "a").unwrap();
        let of = |args: &[&str], template: &str| {
            let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            key(&spec(), &LaunchFacts::read(&args), Some(template))
        };
        let plain = of(&[], "one");
        assert_eq!(plain, of(&["--ctx-size", "8192"], "one"));
        assert_ne!(plain, of(&[], "two"));
        assert_ne!(plain, of(&["--chat-template", "chatml"], "one"));
        let path = file.to_str().unwrap();
        let before = of(&["--chat-template-file", path], "one");
        std::fs::write(&file, "ab").unwrap();
        assert_ne!(before, of(&["--chat-template-file", path], "one"));
    }

    #[test]
    fn an_answer_is_replaced_by_a_newer_one() {
        let known = ThinkingLevels::default();
        assert_eq!(known.get("a"), None);
        known.store(None, "a", &["low".into()]);
        known.store(None, "a", &[]);
        assert_eq!(known.get("a"), Some(Vec::new()));
    }
}
