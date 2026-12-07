//! mistral.rs launch contract.
//!
//! `mistralrs serve` loads one GGUF file and listens only after the model is loaded, so
//! `/health` doubles as load readiness. It serves the model under the name [`MODEL`] and
//! rejects any other `model` value, so requests are forwarded under that name.

use serde_json::{Value, json};

pub const SERVE: &str = "serve";
pub const MODEL: &str = "default";

/// Flags Juiced accepts after the manager-owned bindings. Agent, tool, MCP, sandbox, logging
/// and Hugging Face download flags are left out: Juiced runs the model, and other products
/// own tools.
pub fn flag_arity(flag: &str) -> Option<u8> {
    match flag {
        "--no-ui"
        | "--cpu"
        | "--no-kv-cache"
        | "--disable-access-log"
        | "--disable-metrics"
        | "--disable-request-id-header" => Some(0),
        "--max-model-len"
        | "--max-seqs"
        | "--max-num-batched-tokens"
        | "--max-prefill-chunk-tokens"
        | "--max-decode-steps-before-prefill"
        | "--prefix-cache-n"
        | "--paged-attn"
        | "--pa-cache-type"
        | "--pa-block-size"
        | "--kv-cache"
        | "--gpu-memory-utilization"
        | "--token-source"
        | "--dtype"
        | "--seed"
        | "-n"
        | "--device-layers"
        | "--isq"
        | "--max-edge"
        | "--max-num-images"
        | "--max-image-length"
        | "--encoder-cache-memory-mb" => Some(1),
        _ => None,
    }
}

/// Rewrites a GGUF registration for `mistralrs serve`. A projector companion keeps its
/// binding. On CUDA, paged attention would otherwise reserve most of the GPU for KV cache,
/// so the cache gets the bytes the memory estimate charged for it.
pub fn registration(registration: &mut Value, context: Option<u64>, kv_bytes: u64, backend: &str) {
    let profile = &mut registration["execution_profile"];
    let previous: Vec<String> = profile["args"]
        .as_array()
        .map(|args| {
            args.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let mut args: Vec<String> = [
        SERVE,
        "--quantized-file",
        "{model}",
        "--host",
        "127.0.0.1",
        "--port",
        "{port}",
        "--no-ui",
        "--token-source",
        "none",
        "--max-seqs",
        "1",
    ]
    .map(str::to_owned)
    .into();
    if let Some(context) = context {
        args.extend(["--max-model-len".into(), context.to_string()]);
    }
    if backend == "cuda" {
        let mebibytes = (kv_bytes >> 20).max(64);
        args.extend(["--kv-cache".into(), format!("{mebibytes}MiB")]);
    }
    let mut position = 0;
    while position + 1 < previous.len() {
        if matches!(previous[position].as_str(), "--mmproj" | "-mm") {
            args.extend(["--mmproj".into(), previous[position + 1].clone()]);
            position += 2;
        } else {
            position += 1;
        }
    }
    profile["adapter"] = json!(crate::config::Provider::MistralRs);
    profile["implementation_id"] = json!(crate::config::Provider::MistralRs.implementation_id());
    profile["args"] = json!(args);
    profile["options"] = json!({});
}

const MODEL_FIELD: &[u8] = b"\"model\":\"";

/// Replaces the value of every `"model":"..."` field in a streamed JSON or SSE reply, because
/// mistral.rs reports the model file's directory there. Quotes inside generated text arrive
/// escaped, so the unescaped field pattern only matches the JSON structure itself.
pub struct ModelRename {
    id: Vec<u8>,
    pending: Vec<u8>,
}

impl ModelRename {
    pub fn new(id: &str) -> Self {
        let quoted = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
        Self {
            id: quoted.as_bytes()[1..quoted.len() - 1].to_vec(),
            pending: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut input = std::mem::take(&mut self.pending);
        input.extend_from_slice(bytes);
        let mut output = Vec::with_capacity(input.len());
        let mut position = 0;
        while let Some(found) = find(&input[position..], MODEL_FIELD) {
            let start = position + found;
            let value = start + MODEL_FIELD.len();
            let Some(end) = closing_quote(&input[value..]) else {
                output.extend_from_slice(&input[position..start]);
                self.pending = input[start..].to_vec();
                return output;
            };
            output.extend_from_slice(&input[position..value]);
            output.extend_from_slice(&self.id);
            position = value + end;
        }
        let rest = &input[position..];
        let keep = (1..MODEL_FIELD.len().min(rest.len() + 1))
            .rev()
            .find(|length| rest.ends_with(&MODEL_FIELD[..*length]))
            .unwrap_or(0);
        output.extend_from_slice(&rest[..rest.len() - keep]);
        self.pending = rest[rest.len() - keep..].to_vec();
        output
    }

    /// Bytes still held back when the reply ends.
    pub fn finish(self) -> Vec<u8> {
        self.pending
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The offset of the quote that closes a JSON string, skipping escaped characters.
fn closing_quote(text: &[u8]) -> Option<usize> {
    let mut position = 0;
    while position < text.len() {
        match text[position] {
            b'\\' => position += 2,
            b'"' => return Some(position),
            _ => position += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gguf_registration_becomes_a_mistralrs_launch_and_keeps_its_projector() {
        let mut registration = json!({"execution_profile": {
            "adapter": "llama-cpp", "implementation_id": "llama-cpp",
            "args": ["--host", "127.0.0.1", "--port", "{port}", "--model", "{model}",
                "--slots", "--jinja", "--mmproj", "{member:mmproj.gguf}"],
            "options": {"context_tokens": 8192, "gpu_layers": 999},
        }});
        super::registration(&mut registration, Some(8192), 1 << 30, "cuda");
        let profile = &registration["execution_profile"];
        assert_eq!(profile["adapter"], "mistralrs");
        assert_eq!(profile["implementation_id"], "mistral-rs");
        assert_eq!(profile["options"], json!({}));
        let args: Vec<&str> = profile["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| arg.as_str().unwrap())
            .collect();
        assert_eq!(args[..3], ["serve", "--quantized-file", "{model}"]);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--kv-cache", "1024MiB"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--mmproj", "{member:mmproj.gguf}"])
        );
        assert!(!args.contains(&"--jinja"));
        let template = crate::runtime_arguments::validate(
            crate::config::Provider::MistralRs,
            &profile["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap().to_owned())
                .collect::<Vec<_>>(),
        );
        assert!(template.is_ok(), "{template:?}");
    }

    #[test]
    fn the_cpu_build_leaves_kv_cache_sizing_to_the_engine() {
        let mut registration = json!({"execution_profile": {"args": []}});
        super::registration(&mut registration, Some(4096), 1 << 30, "cpu");
        let args = registration["execution_profile"]["args"]
            .as_array()
            .unwrap();
        assert!(!args.iter().any(|arg| arg == "--kv-cache"));
        assert!(args.iter().any(|arg| arg == "4096"));
    }

    #[test]
    fn agent_and_tool_flags_are_not_accepted() {
        for flag in [
            "--agent",
            "--enable-shell",
            "--mcp-port",
            "--tool-dispatch-url",
            "-l",
        ] {
            assert_eq!(flag_arity(flag), None, "{flag}");
        }
    }

    #[test]
    fn replies_name_the_juiced_model_even_when_split_across_chunks() {
        let reply = br#"data: {"id":"3","model":"/srv/models/x\"y","choices":[{"delta":{"content":"say \"model\":\"no\""}}]}

data: {"model":"/srv/models/x\"y"}

"#;
        let expected = String::from_utf8_lossy(reply)
            .replace(r#""model":"/srv/models/x\"y""#, r#""model":"user.qwen""#);
        for split in [1, 2, 5, 9, 13, 40, reply.len()] {
            let mut rename = ModelRename::new("user.qwen");
            let mut output = Vec::new();
            for chunk in reply.chunks(split) {
                output.extend(rename.push(chunk));
            }
            output.extend(rename.finish());
            assert_eq!(
                String::from_utf8(output).unwrap(),
                expected,
                "chunks of {split}"
            );
        }
    }
}
