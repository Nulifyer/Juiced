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

/// GPU memory mistral.rs keeps free plus what it reserves for one prompt chunk.
const WORKSPACE_BYTES: u64 = 2 << 30;

/// Leaves out Juiced's own `--kv-cache` when the model and that cache do not fit in the free GPU
/// memory. mistral.rs refuses to start with a fixed cache it cannot hold, and without one it
/// keeps the layers that do not fit in system memory. A size the operator chose stays.
pub fn refit(spec: &mut crate::config::ModelSpec, model_bytes: u64, free_bytes: u64) {
    const FLAG: &str = "--kv-cache";
    let Some(origin) = spec.launch_origin.as_mut() else {
        return;
    };
    let args = &mut spec.execution_profile.args;
    let position = |arguments: &[String]| {
        arguments
            .iter()
            .position(|argument| argument == FLAG)
            .filter(|position| position + 1 < arguments.len())
    };
    let (Some(saved), Some(first)) = (position(args), position(&origin.arguments)) else {
        return;
    };
    if args[saved + 1] != origin.arguments[first + 1] {
        return;
    }
    let Some(mebibytes) = args[saved + 1]
        .strip_suffix("MiB")
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return;
    };
    let needed = model_bytes
        .saturating_add(mebibytes.saturating_mul(1 << 20))
        .saturating_add(WORKSPACE_BYTES);
    if needed > free_bytes {
        args.drain(saved..saved + 2);
        origin.arguments.drain(first..first + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_larger_than_the_free_gpu_memory_starts_without_juiced_s_kv_cache_size() {
        const GIB: u64 = 1 << 30;
        let spec = |kv_cache: &str| {
            let mut registration = json!({
                "id": "large", "model_file": "/models/large.gguf", "resident_bytes": 1,
                "max_inflight": 1, "operations": ["chat/completions"],
                "execution_profile": {"schema_version": 1, "command": "/opt/mistralrs",
                    "args": []},
            });
            super::registration(&mut registration, Some(8192), GIB, "cuda");
            let crate::config::Registration(mut spec) =
                serde_json::from_value(registration).unwrap();
            spec.launch_origin = crate::config::LaunchOrigin::of(&spec.execution_profile);
            let position = spec
                .execution_profile
                .args
                .iter()
                .position(|argument| argument == "--kv-cache")
                .unwrap();
            spec.execution_profile.args[position + 1] = kv_cache.into();
            spec
        };
        let has = |spec: &crate::config::ModelSpec| {
            spec.execution_profile
                .args
                .iter()
                .any(|argument| argument == "--kv-cache")
        };
        let mut large = spec("1024MiB");
        refit(&mut large, 12 * GIB, 14 * GIB);
        assert!(!has(&large));
        assert!(
            large
                .execution_profile
                .args
                .iter()
                .any(|argument| argument == "--max-model-len")
        );
        let mut small = spec("1024MiB");
        refit(&mut small, 11 * GIB, 14 * GIB);
        assert!(has(&small));
        let mut chosen = spec("2048MiB");
        refit(&mut chosen, 12 * GIB, 14 * GIB);
        assert!(has(&chosen), "the operator's size stays");
    }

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
        assert!(crate::config::Provider::MistralRs.holds_companion_sets());
        template
            .unwrap()
            .verify_members([("mmproj.gguf", crate::artifacts::ArtifactRole::Projector)])
            .unwrap();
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
}
