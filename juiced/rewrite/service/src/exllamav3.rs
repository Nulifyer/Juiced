//! ExLlamaV3 launch contract. TabbyAPI serves the model: its source tree sits on the
//! environment's module path and starts as `python -B -s -m main`.
//!
//! TabbyAPI joins `--model-name` onto its model directory, so an absolute checkpoint path
//! names the directory itself. It loads the model before it listens, so `/health` doubles as
//! load readiness. Authentication is off because Juiced owns access to the worker.

use crate::runtime_arguments::Error;
use serde_json::{Value, json};

const PREFIX: [&str; 4] = ["-B", "-s", "-m", "main"];
/// TabbyAPI rounds its cache to whole 256-token pages and never below the context.
pub const CACHE_PAGE: u64 = 256;
pub const STARTUP: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// CUDA context, PyTorch allocator slack and the TabbyAPI process.
pub const RUNTIME_OVERHEAD_BYTES: u64 = 1024 * 1024 * 1024;
/// Requests one worker generates at once; they share the cache.
pub const PARALLEL: u32 = 4;

/// Whether ExLlamaV3 rather than vLLM serves a checkpoint.
pub fn serves(checkpoint: &crate::vllm::Checkpoint) -> bool {
    checkpoint.quantization.as_deref() == Some("exl3")
}

/// Bits per cached element for a `--cache-mode` value.
fn cache_bits(mode: &str) -> Option<u64> {
    match mode {
        "FP16" => Some(16),
        "Q8" => Some(8),
        "Q6" => Some(6),
        "Q4" => Some(4),
        _ => {
            let (key, value) = mode.split_once(',')?;
            Some((key.trim().parse::<u64>().ok()? + value.trim().parse::<u64>().ok()?).div_ceil(2))
        }
    }
}

/// The bytes a `--cache-size` of `tokens` takes at `mode` precision.
pub fn cache_bytes(checkpoint: &crate::vllm::Checkpoint, tokens: u64, mode: &str) -> Option<u64> {
    let fp16 = checkpoint.kv_bytes_per_token()?.saturating_mul(tokens);
    Some(fp16 / 16 * cache_bits(mode)?)
}

/// The cache bytes of a registered EXL3 checkpoint's launch arguments.
pub fn registered_cache_bytes(model_file: &std::path::Path, args: &[String]) -> Option<u64> {
    let checkpoint = crate::vllm::checkpoint(model_file)?;
    let value = |flag: &str| {
        args.iter()
            .position(|argument| argument == flag)
            .and_then(|position| args.get(position + 1))
    };
    let tokens = value("--cache-size")?.parse().ok()?;
    cache_bytes(
        &checkpoint,
        tokens,
        value("--cache-mode").map_or("FP16", String::as_str),
    )
}

pub fn memory(checkpoint: &crate::vllm::Checkpoint, context: u64) -> crate::vllm::Memory {
    let kv_bytes =
        cache_bytes(checkpoint, cache_tokens(context), "FP16").unwrap_or(512 * 1024 * 1024);
    crate::vllm::Memory {
        resident_bytes: checkpoint
            .weights_bytes
            .saturating_add(kv_bytes)
            .saturating_add(RUNTIME_OVERHEAD_BYTES),
        kv_bytes,
    }
}

fn invalid() -> Error {
    Error::new(
        "invalid_runtime_arguments",
        "The ExLlamaV3 worker accepts only its reviewed TabbyAPI flags with valid values.",
    )
}

fn positive(value: &str) -> bool {
    value.parse::<u64>().is_ok_and(|value| value > 0)
}

fn boolean(value: &str) -> bool {
    matches!(value, "true" | "false")
}

fn number(value: &str) -> bool {
    value
        .parse::<f64>()
        .is_ok_and(|value| value.is_finite() && value > 0.0)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// `FP16`, `Q4`/`Q6`/`Q8`, or separate key and value bits such as `8,4`.
fn cache_mode(value: &str) -> bool {
    matches!(value, "FP16" | "Q4" | "Q6" | "Q8")
        || value.split_once(',').is_some_and(|(key, value)| {
            [key.trim(), value.trim()]
                .iter()
                .all(|bits| matches!(*bits, "2" | "3" | "4" | "5" | "6" | "7" | "8"))
        })
}

fn validator(flag: &str) -> Option<fn(&str) -> bool> {
    Some(match flag {
        "--max-seq-len" | "--cache-size" | "--max-batch-size" | "--chunk-size" => positive,
        "--cache-mode" => cache_mode,
        "--rope-scale" | "--rope-alpha" => number,
        "--prompt-template" | "--tool-format" => token,
        "--use-generation-config"
        | "--reasoning"
        | "--vision"
        | "--gpu-split-auto"
        | "--tensor-parallel"
        | "--recurrent-state-fp32" => boolean,
        _ => return None,
    })
}

/// How many values a reviewed TabbyAPI flag takes: every flag takes one.
pub(crate) fn flag_arity(flag: &str) -> Option<u8> {
    (validator(flag).is_some() || flag == "--disable-auth").then_some(1)
}

/// Validates a TabbyAPI template and returns it with the model, port and host binding
/// positions (`[model, port, host, cache]`).
pub fn validate(arguments: &[String]) -> Result<(Vec<String>, [Option<usize>; 4]), Error> {
    if arguments.len() < PREFIX.len()
        || arguments
            .iter()
            .zip(PREFIX)
            .any(|(argument, expected)| argument != expected)
    {
        return Err(Error::new(
            "missing_runtime_binding",
            "The ExLlamaV3 worker needs `-B -s -m main`.",
        ));
    }
    let mut result: Vec<String> = PREFIX.iter().map(|value| (*value).to_owned()).collect();
    let mut bindings = [None; 4];
    let mut seen = std::collections::BTreeSet::new();
    let mut position = PREFIX.len();
    while let Some(argument) = arguments.get(position) {
        let (flag, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        if !seen.insert(flag.to_owned()) {
            return Err(Error::new(
                "duplicate_runtime_binding",
                "An ExLlamaV3 worker argument was supplied more than once.",
            ));
        }
        let value = inline
            .or_else(|| arguments.get(position + 1).map(String::as_str))
            .ok_or_else(invalid)?;
        position += if inline.is_some() { 1 } else { 2 };
        let owned = match flag {
            "--model-name" => Some((0, "{model}")),
            "--port" => Some((1, "{port}")),
            "--host" => Some((2, "127.0.0.1")),
            "--disable-auth" => Some((usize::MAX, "true")),
            _ => None,
        };
        if let Some((index, expected)) = owned {
            if value != expected {
                return Err(Error::new(
                    "invalid_runtime_binding",
                    "Worker model, port, host and cache arguments must use their exact manager-owned bindings.",
                ));
            }
            if index != usize::MAX {
                bindings[index] = Some(result.len() + 1);
            }
            result.extend([flag.to_owned(), expected.to_owned()]);
            continue;
        }
        let valid = validator(flag).ok_or_else(|| {
            Error::new(
                "unsupported_runtime_argument",
                "The selected adapter does not define this worker argument or positional form.",
            )
        })?;
        if !valid(value) {
            return Err(invalid());
        }
        result.extend([flag.to_owned(), value.to_owned()]);
    }
    let value = |flag: &str| {
        result
            .iter()
            .position(|argument| argument == flag)
            .and_then(|position| result[position + 1].parse::<u64>().ok())
    };
    if let Some(cache) = value("--cache-size")
        && (cache % CACHE_PAGE != 0
            || value("--max-seq-len").is_some_and(|context| cache < context))
    {
        return Err(Error::new(
            "invalid_runtime_arguments",
            "The ExLlamaV3 cache must be a multiple of 256 tokens and hold at least one full context.",
        ));
    }
    if bindings[0].is_none() || bindings[1].is_none() || !seen.contains("--disable-auth") {
        return Err(Error::new(
            "missing_runtime_binding",
            "The ExLlamaV3 worker needs its model and port bindings and `--disable-auth true`.",
        ));
    }
    if bindings[2].is_none() {
        bindings[2] = Some(result.len() + 1);
        result.extend(["--host".into(), "127.0.0.1".into()]);
    }
    Ok((result, bindings))
}

/// The cache TabbyAPI allocates for `context` tokens.
pub fn cache_tokens(context: u64) -> u64 {
    context.div_ceil(CACHE_PAGE).max(1) * CACHE_PAGE
}

/// Rewrites a checkpoint registration for TabbyAPI. The cache holds one full context; the
/// parallel requests Juiced admits share it.
pub fn registration(registration: &mut Value, context: u64, parallel: u32) {
    let args: Vec<String> = [
        "-B",
        "-s",
        "-m",
        "main",
        "--host",
        "127.0.0.1",
        "--port",
        "{port}",
        "--disable-auth",
        "true",
        "--model-name",
        "{model}",
        "--max-seq-len",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain([
        context.to_string(),
        "--cache-size".into(),
        cache_tokens(context).to_string(),
        "--max-batch-size".into(),
        parallel.to_string(),
    ])
    .collect();
    let profile = &mut registration["execution_profile"];
    profile["adapter"] = json!(crate::config::Provider::ExLlamaV3);
    profile["implementation_id"] = json!(crate::config::Provider::ExLlamaV3.implementation_id());
    profile["args"] = json!(args);
    profile["options"] = json!({});
    registration["max_inflight"] = json!(parallel);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &Value) -> Vec<String> {
        values
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_checkpoint_registration_becomes_a_tabbyapi_launch() {
        let mut registration = json!({"execution_profile": {
            "adapter": "vllm", "args": ["-I", "-B", "-m", "vllm.entrypoints.cli.main", "serve", "{model}"],
        }});
        super::registration(&mut registration, 40000, 4);
        let profile = &registration["execution_profile"];
        assert_eq!(profile["adapter"], "exllamav3");
        assert_eq!(registration["max_inflight"], 4);
        let args = strings(&profile["args"]);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--cache-size", "40192"])
        );
        let (validated, bindings) = validate(&args).unwrap();
        assert_eq!(validated[bindings[0].unwrap()], "{model}");
        assert_eq!(validated[bindings[1].unwrap()], "{port}");
        assert_eq!(validated[bindings[2].unwrap()], "127.0.0.1");
    }

    #[test]
    fn the_cache_reservation_follows_its_size_and_precision() {
        let checkpoint = crate::vllm::Checkpoint {
            architecture: "Qwen3ForCausalLM".into(),
            context_tokens: Some(40960),
            layers: Some(28),
            kv_heads: Some(8),
            head_dimension: Some(128),
            quantization: Some("exl3".into()),
            dtype: None,
            weights_bytes: 500 << 20,
            weight_files: 1,
            experts: None,
        };
        assert!(serves(&checkpoint));
        let fp16 = cache_bytes(&checkpoint, 4096, "FP16").unwrap();
        assert_eq!(fp16, 2 * 2 * 28 * 8 * 128 * 4096);
        assert_eq!(cache_bytes(&checkpoint, 4096, "Q4"), Some(fp16 / 4));
        assert_eq!(cache_bytes(&checkpoint, 4096, "8,4"), Some(fp16 / 16 * 6));
        let memory = memory(&checkpoint, 4000);
        assert_eq!(memory.kv_bytes, fp16);
        assert_eq!(
            memory.resident_bytes,
            (500 << 20) + fp16 + RUNTIME_OVERHEAD_BYTES
        );
    }

    #[test]
    fn auth_bindings_and_unreviewed_flags_are_refused() {
        let base = [
            "-B",
            "-s",
            "-m",
            "main",
            "--port",
            "{port}",
            "--model-name",
            "{model}",
        ];
        let with = |extra: &[&str]| -> Vec<String> {
            base.iter()
                .chain(extra)
                .map(|value| (*value).to_owned())
                .collect()
        };
        assert!(validate(&with(&["--disable-auth", "true"])).is_ok());
        assert_eq!(
            validate(&with(&[])).unwrap_err().code,
            "missing_runtime_binding"
        );
        assert_eq!(
            validate(&with(&["--disable-auth", "false"]))
                .unwrap_err()
                .code,
            "invalid_runtime_binding"
        );
        for extra in [
            ["--model-dir", "/srv"],
            ["--api-servers", "OAI"],
            ["--disk-cache-dir", "/tmp"],
        ] {
            let mut arguments = with(&["--disable-auth", "true"]);
            arguments.extend(extra.map(str::to_owned));
            assert_eq!(
                validate(&arguments).unwrap_err().code,
                "unsupported_runtime_argument",
                "{extra:?}"
            );
        }
        let mut arguments = with(&["--disable-auth", "true", "--cache-mode", "8,4"]);
        assert!(validate(&arguments).is_ok());
        for cache in [["--cache-size", "1000"], ["--cache-size", "256"]] {
            let mut sized = with(&["--disable-auth", "true", "--max-seq-len", "512"]);
            sized.extend(cache.map(str::to_owned));
            assert_eq!(
                validate(&sized).unwrap_err().code,
                "invalid_runtime_arguments"
            );
        }
        arguments.extend(["--chunk-size".into(), "0".into()]);
        assert_eq!(
            validate(&arguments).unwrap_err().code,
            "invalid_runtime_arguments"
        );
    }
}
