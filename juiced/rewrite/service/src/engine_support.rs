//! Recognises a GGUF engine refusing a model it does not know: an architecture, tensor type,
//! metadata key, tensor, tokenizer or command-line flag added after the engine was built.
//! Engines update at runtime, so support is learned from their own load errors rather than a
//! compiled list, and each failure is kept per engine build until that build is replaced.
//! Only an unknown architecture speaks for every model of that architecture; the other
//! refusals belong to one model's files and launch arguments, and lapse when those change.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

pub const FILE: &str = "engine-support.json";
const FILE_BYTES: u64 = 1024 * 1024;
const MAXIMUM_ENTRIES: usize = 256;
const MAXIMUM_DETAIL: usize = 128;
const MAXIMUM_LINE: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Architecture,
    TensorType,
    MissingKey,
    MissingTensor,
    Tokenizer,
    Argument,
}

impl Kind {
    /// llama.cpp checks tensor types per tensor while reading any GGUF, and keys, tensors and
    /// the pre-tokenizer come from one file's conversion, so another model of the same
    /// architecture may load; an unknown architecture refuses all of them.
    pub fn architecture_wide(self) -> bool {
        self == Kind::Architecture
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnosis {
    pub kind: Kind,
    pub detail: String,
    pub line: String,
}

fn bounded(text: &str, limit: usize) -> String {
    let text = text.trim();
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn between<'a>(line: &'a str, prefix: &str, close: char) -> Option<&'a str> {
    let rest = &line[line.find(prefix)? + prefix.len()..];
    rest.find(close).map(|end| &rest[..end])
}

fn word_after<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = line[line.find(prefix)? + prefix.len()..].trim_start();
    rest.split_whitespace().next()
}

/// The engine's own reason, from its log lines, for refusing a model it does not support.
/// Messages are the ones llama.cpp (b13032 to master), ik_llama.cpp and mistral.rs print.
pub fn classify<S: AsRef<str>>(lines: &[S]) -> Option<Diagnosis> {
    let found = |kind: Kind, detail: &str, line: &str| {
        Some(Diagnosis {
            kind,
            detail: bounded(detail, MAXIMUM_DETAIL),
            line: bounded(line, MAXIMUM_LINE),
        })
    };
    let mut fallback = None;
    for line in lines.iter().map(AsRef::as_ref) {
        if let Some(name) = between(line, "unknown model architecture: '", '\'') {
            return found(Kind::Architecture, name, line);
        }
        if let Some(name) = between(line, "Unknown GGUF architecture `", '`') {
            return found(Kind::Architecture, name, line);
        }
        if let Some(rest) = line
            .split_once("has invalid ggml type ")
            .map(|(_, rest)| rest)
        {
            let tensor = between(line, "tensor '", '\'').unwrap_or_default();
            let id = rest
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .unwrap_or_default();
            let detail = if tensor.is_empty() {
                format!("type {id}")
            } else {
                format!("type {id} in {tensor}")
            };
            return found(Kind::TensorType, &detail, line);
        }
        if line.contains("info->type < GGML_TYPE_COUNT") {
            return found(Kind::TensorType, "an unknown type", line);
        }
        if fallback.is_some() {
            continue;
        }
        fallback = if let Some(name) = between(line, "unknown pre-tokenizer type: '", '\'') {
            found(Kind::Tokenizer, name, line)
        } else if let Some(key) = word_after(line, "key not found in model:") {
            found(Kind::MissingKey, key, line)
        } else if let Some(name) = between(line, "missing tensor '", '\'') {
            found(Kind::MissingTensor, name, line)
        } else if line.contains("' not found")
            && let Some(name) = between(line, "tensor '", '\'')
        {
            found(Kind::MissingTensor, name, line)
        } else if let Some(flag) = word_after(line, "error: invalid argument:")
            .or_else(|| word_after(line, "error: unknown argument:"))
        {
            found(Kind::Argument, flag, line)
        } else {
            None
        };
    }
    fallback
}

/// One engine build's recorded refusal of an architecture, or of one model's launch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub engine: String,
    pub backend: Option<String>,
    pub package: String,
    pub version: Option<String>,
    pub architecture: Option<String>,
    pub kind: Kind,
    pub detail: String,
    pub line: String,
    pub model: String,
    /// The model's files and launch arguments when it failed, for a refusal of that model
    /// alone; it no longer applies once they change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<String>,
    pub failed_at_unix_ms: u64,
}

impl Failure {
    fn architecture_wide(&self) -> bool {
        self.kind.architecture_wide() && self.architecture.is_some()
    }

    fn same_case(&self, other: &Failure) -> bool {
        self.package == other.package
            && match (self.architecture_wide(), other.architecture_wide()) {
                (true, true) => self.architecture == other.architecture,
                (false, false) => self.model == other.model,
                _ => false,
            }
    }

    /// Whether this refusal speaks for a model of `architecture` launched as `launch`.
    fn applies(&self, architecture: Option<&str>, model: &str, launch: &str) -> bool {
        if self.architecture_wide() {
            return match architecture {
                Some(wanted) => self.architecture.as_deref() == Some(wanted),
                None => self.model == model,
            };
        }
        self.model == model && self.launch.as_deref().is_none_or(|known| known == launch)
    }

    /// What the operator reads: the build, what it could not read, and that a newer one may.
    pub fn message(&self, display: &str) -> String {
        format!("{} A newer build may.", self.reason(display))
    }

    pub fn reason(&self, display: &str) -> String {
        let build = match &self.version {
            Some(version) => format!(
                "This {display} build (version {})",
                version
                    .strip_prefix(&format!("{}-", self.engine))
                    .unwrap_or(version)
            ),
            None => format!("This {display} build"),
        };
        let subject = self.architecture.as_deref().unwrap_or("this model");
        let what = match self.kind {
            Kind::Architecture => format!("can't run {}", self.detail),
            Kind::TensorType => format!("can't read a tensor type in {subject} ({})", self.detail),
            Kind::MissingKey => format!(
                "can't run {subject}: it expects metadata the file lacks ({})",
                self.detail
            ),
            Kind::MissingTensor => format!(
                "can't run {subject}: it expects a tensor the file lacks ({})",
                self.detail
            ),
            Kind::Tokenizer => format!("can't run {subject}: unknown tokenizer {}", self.detail),
            Kind::Argument => format!(
                "doesn't accept {}, which this model's launch needs",
                self.detail
            ),
        };
        format!("{build} {what}.")
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    schema_version: u32,
    failures: Vec<Failure>,
}

type Memo = HashMap<PathBuf, (u64, Option<SystemTime>, Option<String>)>;

/// Recorded failures, saved beside the configuration so a restart keeps the warning.
#[derive(Default)]
pub struct Support {
    failures: Mutex<Vec<Failure>>,
    architectures: Mutex<Memo>,
}

impl Support {
    pub fn load(root: Option<&crate::storage::DirectoryLease>) -> Self {
        let failures = root
            .and_then(|root| root.read_bytes(FILE, FILE_BYTES).ok())
            .and_then(|bytes| serde_json::from_slice::<Stored>(&bytes).ok())
            .filter(|stored| stored.schema_version == 1)
            .map(|stored| stored.failures)
            .unwrap_or_default();
        Self {
            failures: Mutex::new(failures),
            architectures: Mutex::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Failure>> {
        self.failures
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn save(failures: &[Failure], root: Option<&crate::storage::DirectoryLease>) {
        if let Some(root) = root {
            let _ = root.write_json(
                FILE,
                &Stored {
                    schema_version: 1,
                    failures: failures.to_vec(),
                },
            );
        }
    }

    /// Keeps `failure`, replacing an earlier one of the same build and architecture, or of
    /// the same build and model.
    pub fn record(&self, failure: Failure, root: Option<&crate::storage::DirectoryLease>) {
        let mut failures = self.lock();
        failures.retain(|known| !known.same_case(&failure));
        failures.push(failure);
        let excess = failures.len().saturating_sub(MAXIMUM_ENTRIES);
        failures.drain(..excess);
        Self::save(&failures, root);
    }

    /// The failure recorded for this build and architecture, or for this model as it is
    /// launched now (`launch`).
    pub fn lookup(
        &self,
        package: &str,
        architecture: Option<&str>,
        model: &str,
        launch: &str,
    ) -> Option<Failure> {
        self.lock()
            .iter()
            .rev()
            .find(|failure| {
                failure.package == package && failure.applies(architecture, model, launch)
            })
            .cloned()
    }

    pub fn has_package(&self, package: &str) -> bool {
        self.lock().iter().any(|failure| failure.package == package)
    }

    /// Drops a refusal the build has since been seen to overcome.
    pub fn forget(&self, failure: &Failure, root: Option<&crate::storage::DirectoryLease>) {
        let mut failures = self.lock();
        let before = failures.len();
        failures.retain(|known| !known.same_case(failure));
        if failures.len() != before {
            Self::save(&failures, root);
        }
    }

    /// Forgets every failure of one engine backend, once a newer build of it installs.
    pub fn forget_backend(
        &self,
        engine: &str,
        backend: &str,
        root: Option<&crate::storage::DirectoryLease>,
    ) {
        let mut failures = self.lock();
        let before = failures.len();
        failures.retain(|failure| {
            !(failure.engine == engine && failure.backend.as_deref() == Some(backend))
        });
        if failures.len() != before {
            Self::save(&failures, root);
        }
    }

    pub fn failures(&self) -> Vec<Failure> {
        self.lock().clone()
    }

    /// The GGUF `general.architecture` of `path`, remembered while the file is unchanged.
    pub fn architecture(&self, path: &Path) -> Option<String> {
        let metadata = std::fs::metadata(path).ok()?;
        let stamp = (metadata.len(), metadata.modified().ok());
        if let Some((bytes, modified, architecture)) = self
            .architectures
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(path)
            && (*bytes, *modified) == stamp
        {
            return architecture.clone();
        }
        let architecture = gguf_architecture(path);
        let mut memo = self
            .architectures
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if memo.len() >= MAXIMUM_ENTRIES {
            memo.clear();
        }
        memo.insert(path.to_owned(), (stamp.0, stamp.1, architecture.clone()));
        architecture
    }
}

/// Reads `general.architecture` from the first metadata entries of a GGUF file, where
/// converters write it, without reading the tokenizer or tensor table.
pub fn gguf_architecture(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?.take(64 * 1024);
    let mut header = [0u8; 24];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"GGUF"
        || !matches!(u32::from_le_bytes(header[4..8].try_into().ok()?), 2 | 3)
    {
        return None;
    }
    let entries = u64::from_le_bytes(header[16..24].try_into().ok()?);
    let read_u64 = |file: &mut dyn Read| -> Option<u64> {
        let mut bytes = [0u8; 8];
        file.read_exact(&mut bytes).ok()?;
        Some(u64::from_le_bytes(bytes))
    };
    let text = |file: &mut dyn Read, length: u64| -> Option<String> {
        if length > 4096 {
            return None;
        }
        let mut bytes = vec![0u8; length as usize];
        file.read_exact(&mut bytes).ok()?;
        String::from_utf8(bytes).ok()
    };
    for _ in 0..entries.min(16) {
        let length = read_u64(&mut file)?;
        let key = text(&mut file, length)?;
        let mut kind = [0u8; 4];
        file.read_exact(&mut kind).ok()?;
        let kind = u32::from_le_bytes(kind);
        let scalar = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => {
                let length = read_u64(&mut file)?;
                let value = text(&mut file, length)?;
                if key == "general.architecture" {
                    let valid = !value.is_empty()
                        && value.len() <= 128
                        && value.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
                        });
                    return valid.then_some(value);
                }
                continue;
            }
            _ => return None,
        };
        std::io::copy(&mut (&mut file).take(scalar), &mut std::io::sink()).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llama_cpp_refusals_are_classified_from_their_exact_messages() {
        let cases = [
            (
                "llama_model_load: error loading model: error loading model architecture: unknown model architecture: 'qwen9moe'",
                Kind::Architecture,
                "qwen9moe",
            ),
            (
                "gguf_init_from_file_impl: tensor 'blk.0.ffn_down.weight' has invalid ggml type 47. should be in [0, 42)",
                Kind::TensorType,
                "type 47 in blk.0.ffn_down.weight",
            ),
            (
                "llama_model_load: error loading model: error loading model hyperparameters: key not found in model: qwen9.rope.dimension_sections",
                Kind::MissingKey,
                "qwen9.rope.dimension_sections",
            ),
            (
                "llama_model_load: error loading model: missing tensor 'blk.0.attn_gate.weight'",
                Kind::MissingTensor,
                "blk.0.attn_gate.weight",
            ),
            (
                "llama_model_load: error loading model: error loading model vocabulary: unknown pre-tokenizer type: 'qwen9'",
                Kind::Tokenizer,
                "qwen9",
            ),
            ("error: invalid argument: --ple", Kind::Argument, "--ple"),
        ];
        for (line, kind, detail) in cases {
            let diagnosis = classify(&["main: loading model", line]).expect(line);
            assert_eq!((diagnosis.kind, diagnosis.detail.as_str()), (kind, detail));
            assert_eq!(diagnosis.line, line);
        }
    }

    #[test]
    fn ik_llama_and_mistral_rs_refusals_are_classified() {
        let ik = [
            ("error: unknown argument: --ple", Kind::Argument, "--ple"),
            (
                "llama_model_load: error loading model: unknown model architecture: 'qwen4exp'",
                Kind::Architecture,
                "qwen4exp",
            ),
            (
                "ggml.c:33805: GGML_ASSERT(0 <= info->type && info->type < GGML_TYPE_COUNT) failed",
                Kind::TensorType,
                "an unknown type",
            ),
            (
                "llama_model_load: error loading model: create_tensor: tensor 'per_layer_token_embd.weight' not found",
                Kind::MissingTensor,
                "per_layer_token_embd.weight",
            ),
        ];
        for (line, kind, detail) in ik {
            let diagnosis = classify(&[line]).expect(line);
            assert_eq!((diagnosis.kind, diagnosis.detail.as_str()), (kind, detail));
        }
        let mistral = classify(&[
            "Error: Unknown GGUF architecture `qwen9moe`",
            "Caused by: unknown variant",
        ])
        .unwrap();
        assert_eq!(
            (mistral.kind, mistral.detail.as_str()),
            (Kind::Architecture, "qwen9moe")
        );
    }

    #[test]
    fn an_architecture_or_tensor_type_wins_over_a_secondary_error_and_others_are_not_support() {
        let diagnosis = classify(&[
            "error loading model hyperparameters: key not found in model: x.y",
            "unknown model architecture: 'zeta'",
        ])
        .unwrap();
        assert_eq!(diagnosis.kind, Kind::Architecture);
        for unrelated in [
            "ggml_vulkan: Device memory allocation of size 8589934592 failed.",
            "llama_model_load: error loading model: llama_model_loader: failed to load model from /m.gguf",
            "srv  load_model: failed to load model, '/m.gguf'",
            "cudaMalloc failed: out of memory",
        ] {
            assert_eq!(classify(&[unrelated]), None, "{unrelated}");
        }
    }

    fn failure(package: &str, architecture: Option<&str>, model: &str) -> Failure {
        Failure {
            engine: "llama.cpp".into(),
            backend: Some("vulkan".into()),
            package: package.into(),
            version: Some("b13046".into()),
            architecture: architecture.map(str::to_owned),
            kind: Kind::Architecture,
            detail: architecture.unwrap_or("x").into(),
            line: String::new(),
            model: model.into(),
            launch: Some("launch-1".into()),
            failed_at_unix_ms: 1,
        }
    }

    #[test]
    fn a_failure_is_kept_per_build_and_architecture_and_forgotten_when_the_backend_updates() {
        let support = Support::default();
        support.record(failure("pkg-a", Some("qwen9"), "one"), None);
        assert_eq!(
            support
                .lookup("pkg-a", Some("qwen9"), "another", "launch-2")
                .unwrap()
                .model,
            "one",
            "another model of the same architecture on the same build is warned"
        );
        assert!(
            support
                .lookup("pkg-b", Some("qwen9"), "one", "launch-1")
                .is_none()
        );
        assert!(
            support
                .lookup("pkg-a", Some("llama"), "one", "launch-1")
                .is_none()
        );
        support.record(failure("pkg-a", None, "loose"), None);
        assert!(support.lookup("pkg-a", None, "loose", "launch-1").is_some());
        assert!(support.lookup("pkg-a", None, "other", "launch-1").is_none());
        support.record(failure("pkg-a", Some("gemma9"), "three"), None);
        support.forget(&failure("pkg-a", Some("gemma9"), "loaded-anyway"), None);
        assert!(
            support
                .lookup("pkg-a", Some("gemma9"), "three", "launch-1")
                .is_none(),
            "a build that ran the architecture after all no longer refuses it"
        );
        support.forget_backend("llama.cpp", "rocm", None);
        assert_eq!(support.failures().len(), 2);
        support.forget_backend("llama.cpp", "vulkan", None);
        assert!(support.failures().is_empty());
    }

    #[test]
    fn a_refusal_of_one_models_files_or_flags_stays_with_that_model_as_launched() {
        let support = Support::default();
        for (kind, model) in [
            (Kind::TensorType, "bonsai"),
            (Kind::MissingKey, "keyless"),
            (Kind::MissingTensor, "tableless"),
            (Kind::Tokenizer, "new-vocab"),
            (Kind::Argument, "flagged"),
        ] {
            let mut refused = failure("pkg-a", Some("qwen3"), model);
            refused.kind = kind;
            refused.detail = "detail".into();
            support.record(refused, None);
            assert!(
                support
                    .lookup("pkg-a", Some("qwen3"), "plain-qwen3", "launch-1")
                    .is_none(),
                "{kind:?} on {model} must not refuse another qwen3 model"
            );
            assert_eq!(
                support
                    .lookup("pkg-a", Some("qwen3"), model, "launch-1")
                    .map(|known| known.kind),
                Some(kind)
            );
            assert!(
                support
                    .lookup("pkg-a", Some("qwen3"), model, "launch-2")
                    .is_none(),
                "{kind:?} lapses once {model}'s files or arguments change"
            );
        }
        assert_eq!(support.failures().len(), 5);
        let mut again = failure("pkg-a", Some("qwen3"), "flagged");
        again.kind = Kind::Argument;
        again.launch = Some("launch-2".into());
        support.record(again, None);
        assert_eq!(support.failures().len(), 5, "a model keeps one refusal");
        support.record(failure("pkg-a", Some("qwen3"), "flagged"), None);
        assert_eq!(
            support.failures().len(),
            6,
            "an architecture refusal does not replace a model's own"
        );
        let mut saved = failure("pkg-a", Some("qwen3"), "older");
        saved.kind = Kind::MissingKey;
        saved.launch = None;
        support.record(saved, None);
        assert!(
            support
                .lookup("pkg-a", Some("llama"), "older", "anything")
                .is_some(),
            "a refusal saved before launches were recorded still applies to its model"
        );
    }

    #[test]
    fn messages_name_the_build_and_what_it_could_not_read() {
        let mut known = failure("pkg", Some("qwen9"), "m");
        assert_eq!(
            known.message("llama.cpp"),
            "This llama.cpp build (version b13046) can't run qwen9. A newer build may."
        );
        assert_eq!(
            known.reason("llama.cpp"),
            "This llama.cpp build (version b13046) can't run qwen9."
        );
        known.kind = Kind::Argument;
        known.detail = "--ple".into();
        assert_eq!(
            known.message("ik_llama.cpp"),
            "This ik_llama.cpp build (version b13046) doesn't accept --ple, which this model's launch needs. A newer build may."
        );
    }

    fn gguf(entries: &[(&str, u32, Vec<u8>)]) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(0u64.to_le_bytes());
        bytes.extend((entries.len() as u64).to_le_bytes());
        for (key, kind, value) in entries {
            bytes.extend((key.len() as u64).to_le_bytes());
            bytes.extend(key.as_bytes());
            bytes.extend(kind.to_le_bytes());
            bytes.extend(value);
        }
        bytes
    }

    fn string(value: &str) -> Vec<u8> {
        let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
        bytes.extend(value.as_bytes());
        bytes
    }

    #[test]
    fn the_architecture_is_read_from_the_first_entries_and_remembered() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("m.gguf");
        std::fs::write(
            &path,
            gguf(&[
                ("general.alignment", 4, 32u32.to_le_bytes().to_vec()),
                ("general.type", 8, string("model")),
                ("general.architecture", 8, string("qwen4exp")),
            ]),
        )
        .unwrap();
        let support = Support::default();
        assert_eq!(support.architecture(&path).as_deref(), Some("qwen4exp"));
        std::fs::write(&path, gguf(&[("general.architecture", 8, string("llama"))])).unwrap();
        assert_eq!(support.architecture(&path).as_deref(), Some("llama"));
        std::fs::write(&path, b"not a gguf").unwrap();
        assert_eq!(gguf_architecture(&path), None);
    }
}
