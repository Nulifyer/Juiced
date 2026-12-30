//! SGLang launch contract. SGLang runs from an engine environment's own interpreter as
//! `python -I -B -m sglang.launch_server --model-path <checkpoint directory>`, the same
//! Transformers checkpoints vLLM reads.
//!
//! The KV pool is sized in tokens with `--max-total-tokens`; SGLang allocates the smaller of
//! that and what its static memory fraction leaves, so Juiced's budget bounds the pool.
//! Requests pass through the same preparation as vLLM's (see `vllm::prepare_request`).

use crate::runtime_arguments::Error;
use serde_json::{Value, json};

pub const MODULE: &str = "sglang.launch_server";
pub(crate) const PREFIX: [&str; 6] = ["-I", "-B", "-m", MODULE, "--model-path", "{model}"];
const MODEL_POSITION: usize = 5;
/// The first start compiles FlashInfer kernels and captures CUDA graphs; later starts reuse
/// the kernel cache.
pub const STARTUP: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// Requests one worker runs at once; they share the KV pool.
pub const PARALLEL: u32 = 4;

fn invalid(engine: &str) -> Error {
    Error::new(
        "invalid_runtime_arguments",
        format!(
            "The {engine} worker accepts only its reviewed launch_server flags with valid values."
        ),
    )
}

pub(crate) enum Arity {
    Flag,
    Value(fn(&str) -> bool),
}

impl Arity {
    pub(crate) fn values(&self) -> u8 {
        match self {
            Self::Flag => 0,
            Self::Value(_) => 1,
        }
    }
}

fn positive(value: &str) -> bool {
    value.parse::<u64>().is_ok_and(|value| value > 0)
}

fn fraction(value: &str) -> bool {
    value
        .parse::<f64>()
        .is_ok_and(|value| value > 0.0 && value < 1.0)
}

fn number(value: &str) -> bool {
    value
        .parse::<f64>()
        .is_ok_and(|value| value.is_finite() && value >= 0.0)
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn json_object(value: &str) -> bool {
    value.len() <= 16 * 1024 && serde_json::from_str::<Value>(value).is_ok_and(|v| v.is_object())
}

fn literal(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

/// The reviewed `launch_server` flags. Flags that name files, networks, credentials, remote
/// code or other listeners (`--download-dir`, `--chat-template`, `--api-key`,
/// `--trust-remote-code`, `--lora-paths`, `--dist-init-addr`, ...) are absent on purpose.
pub(crate) fn arity(flag: &str) -> Option<Arity> {
    Some(match flag {
        "--disable-radix-cache"
        | "--enable-mixed-chunk"
        | "--disable-overlap-schedule"
        | "--disable-cuda-graph"
        | "--disable-decode-cuda-graph"
        | "--disable-prefill-cuda-graph"
        | "--enable-torch-compile"
        | "--enable-hierarchical-cache"
        | "--enable-cache-report"
        | "--disable-chunked-prefix-cache"
        | "--stream-response-default-include-usage"
        | "--skip-server-warmup"
        | "--disable-flashinfer-autotune"
        | "--enable-multimodal"
        | "--language-model-only" => Arity::Flag,
        "--context-length"
        | "--max-running-requests"
        | "--max-queued-requests"
        | "--max-total-tokens"
        | "--max-prefill-tokens"
        | "--page-size"
        | "--tp-size"
        | "--dp-size"
        | "--pp-size"
        | "--cuda-graph-max-bs-decode"
        | "--torch-compile-max-bs"
        | "--num-continuous-decode-steps"
        | "--stream-interval"
        | "--speculative-num-steps"
        | "--speculative-eagle-topk"
        | "--speculative-num-draft-tokens"
        | "--hicache-size" => Arity::Value(positive),
        "--chunked-prefill-size" => Arity::Value(|value| value == "-1" || positive(value)),
        "--random-seed" => Arity::Value(|value| value.parse::<u64>().is_ok()),
        "--mem-fraction-static" => Arity::Value(fraction),
        "--schedule-conservativeness" | "--hicache-ratio" | "--swa-full-tokens-ratio" => {
            Arity::Value(number)
        }
        "--dtype" => Arity::Value(|value| {
            matches!(
                value,
                "auto" | "half" | "float16" | "bfloat16" | "float" | "float32"
            )
        }),
        "--kv-cache-dtype" => Arity::Value(|value| KV_CACHE_TYPES.contains(&value)),
        "--quantization"
        | "--tool-call-parser"
        | "--reasoning-parser"
        | "--tokenizer-mode"
        | "--schedule-policy"
        | "--attention-backend"
        | "--grammar-backend"
        | "--speculative-algorithm"
        | "--radix-eviction-policy"
        | "--hicache-write-policy" => Arity::Value(token),
        "--default-chat-template-kwargs"
        | "--preferred-sampling-params"
        | "--json-model-override-args" => Arity::Value(json_object),
        "--served-model-name" => Arity::Value(literal),
        _ => return None,
    })
}

pub const KV_CACHE_TYPES: &[&str] = &["auto", "bfloat16", "fp8_e4m3", "fp8_e5m2"];

/// How many values a reviewed flag takes, for templates the test worker serves.
pub(crate) fn flag_arity(flag: &str) -> Option<u8> {
    arity(flag).map(|arity| arity.values())
}

/// Validates an SGLang template and returns it with the model, port and host binding
/// positions (`[model, port, host, cache]`).
pub fn validate(arguments: &[String]) -> Result<(Vec<String>, [Option<usize>; 4]), Error> {
    validate_with(arguments, arity, "SGLang")
}

/// `validate` for an engine that starts the same way with its own `arity` table.
pub(crate) fn validate_with(
    arguments: &[String],
    arity: fn(&str) -> Option<Arity>,
    engine: &str,
) -> Result<(Vec<String>, [Option<usize>; 4]), Error> {
    if arguments.len() < PREFIX.len()
        || arguments
            .iter()
            .zip(PREFIX)
            .any(|(argument, expected)| argument != expected)
    {
        return Err(Error::new(
            "missing_runtime_binding",
            format!(
                "The {engine} worker needs `-I -B -m sglang.launch_server --model-path {{model}}`."
            ),
        ));
    }
    let mut result: Vec<String> = PREFIX.iter().map(|value| (*value).to_owned()).collect();
    let mut bindings = [Some(MODEL_POSITION), None, None, None];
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
                format!("A {engine} worker argument was supplied more than once."),
            ));
        }
        let value = || {
            inline
                .or_else(|| arguments.get(position + 1).map(String::as_str))
                .ok_or_else(|| invalid(engine))
        };
        let step = if inline.is_some() { 1 } else { 2 };
        match flag {
            "--port" | "--host" => {
                let (index, expected) = if flag == "--port" {
                    (1, "{port}")
                } else {
                    (2, "127.0.0.1")
                };
                if value()? != expected {
                    return Err(Error::new(
                        "invalid_runtime_binding",
                        "Worker model, port, host and cache arguments must use their exact manager-owned bindings.",
                    ));
                }
                bindings[index] = Some(result.len() + 1);
                result.extend([flag.to_owned(), expected.to_owned()]);
                position += step;
            }
            _ => match arity(flag) {
                Some(Arity::Flag) if inline.is_none() => {
                    result.push(flag.to_owned());
                    position += 1;
                }
                Some(Arity::Value(valid)) => {
                    let value = value()?;
                    if !valid(value) {
                        return Err(invalid(engine));
                    }
                    result.extend([flag.to_owned(), value.to_owned()]);
                    position += step;
                }
                Some(Arity::Flag) => return Err(invalid(engine)),
                None => {
                    return Err(Error::new(
                        "unsupported_runtime_argument",
                        "The selected adapter does not define this worker argument or positional form.",
                    ));
                }
            },
        }
    }
    if bindings[1].is_none() {
        return Err(Error::new(
            "missing_runtime_binding",
            "The selected worker needs one model binding, one port binding and its required loopback host.",
        ));
    }
    if bindings[2].is_none() {
        bindings[2] = Some(result.len() + 1);
        result.extend(["--host".into(), "127.0.0.1".into()]);
    }
    Ok((result, bindings))
}

/// Bytes per cached token element at a `--kv-cache-dtype`.
fn element_bytes(kind: &str) -> u64 {
    if kind.starts_with("fp8") { 1 } else { 2 }
}

/// The KV pool bytes of `tokens` at `kind` precision.
pub fn pool_bytes(checkpoint: &crate::vllm::Checkpoint, tokens: u64, kind: &str) -> Option<u64> {
    Some(checkpoint.kv_bytes_per_token()?.saturating_mul(tokens) / 2 * element_bytes(kind))
}

/// The pool bytes of a registered checkpoint's launch arguments.
pub fn registered_pool_bytes(model_file: &std::path::Path, args: &[String]) -> Option<u64> {
    let checkpoint = crate::vllm::checkpoint(model_file)?;
    let value = |flag: &str| {
        args.iter()
            .position(|argument| argument == flag)
            .and_then(|position| args.get(position + 1))
    };
    let tokens = value("--max-total-tokens")?.parse().ok()?;
    pool_bytes(
        &checkpoint,
        tokens,
        value("--kv-cache-dtype").map_or("auto", String::as_str),
    )
}

/// Model classes that read `rope_theta` from the root of the config in SGLang 1.0.0 or in the
/// KTransformers fork. Transformers 5 keeps it only in `rope_parameters`, so they fall back to
/// 10000 without an error and the model answers slightly wrong.
const ROOT_ROPE_THETA: &[&str] = &[
    "Qwen3MoeForCausalLM",
    "Qwen3NextForCausalLM",
    "MiniMaxM2ForCausalLM",
];

/// Gives those classes the checkpoint's own `rope_theta` at launch.
pub fn bind_rope_theta(arguments: &mut Vec<String>) {
    const FLAG: &str = "--json-model-override-args";
    let position = |flag: &str| {
        arguments
            .iter()
            .position(|argument| argument == flag)
            .map(|position| position + 1)
            .filter(|position| *position < arguments.len())
    };
    let Some(config) = position("--model-path")
        .map(|position| std::path::Path::new(&arguments[position]).join("config.json"))
        .and_then(|path| crate::vllm::read_config(&path))
    else {
        return;
    };
    if !config["architectures"][0]
        .as_str()
        .is_some_and(|name| ROOT_ROPE_THETA.contains(&name))
    {
        return;
    }
    let Some(theta) = [
        &config["rope_theta"],
        &config["rope_parameters"]["rope_theta"],
    ]
    .into_iter()
    .find(|value| value.is_number()) else {
        return;
    };
    let Some(existing) = position(FLAG) else {
        arguments.extend([FLAG.to_owned(), json!({ "rope_theta": theta }).to_string()]);
        return;
    };
    if let Ok(Value::Object(mut overrides)) = serde_json::from_str(&arguments[existing]) {
        overrides
            .entry("rope_theta")
            .or_insert_with(|| theta.clone());
        arguments[existing] = Value::Object(overrides).to_string();
    }
}

/// SGLang's names for the reasoning parsers vLLM's family table picks.
fn reasoning_parser(name: &str) -> Option<&'static str> {
    Some(match name {
        "qwen3" => "qwen3",
        "deepseek_r1" => "deepseek-r1",
        "openai_gptoss" => "gpt-oss",
        "glm45" => "glm45",
        "minimax_m2_append_think" => "minimax-append-think",
        "gemma4" => "gemma4",
        _ => return None,
    })
}

/// SGLang's names for the tool-call parsers vLLM's family table picks.
fn tool_parser(name: &str) -> Option<&'static str> {
    Some(match name {
        "openai" => "gpt-oss",
        "glm45" => "glm",
        "glm47" => "glm47",
        "minimax_m2" => "minimax-m2",
        "gemma4" => "gemma4",
        "qwen3_coder" => "qwen3_coder",
        "hermes" => "hermes",
        "llama4_pythonic" => "pythonic",
        "llama3_json" => "llama3",
        _ => return None,
    })
}

/// Reasoning and tool-call parsers for a checkpoint family, translated from vLLM's table.
pub fn family_arguments(architecture: &str, hint: Option<&str>) -> Vec<String> {
    let family = crate::vllm::family_arguments(architecture, hint);
    let after = |flag: &str, translate: fn(&str) -> Option<&'static str>| {
        family
            .iter()
            .position(|argument| argument == flag)
            .and_then(|position| family.get(position + 1))
            .and_then(|name| translate(name))
    };
    let mut arguments = Vec::new();
    if let Some(name) = after("--reasoning-parser", reasoning_parser) {
        arguments.extend(["--reasoning-parser".to_owned(), name.to_owned()]);
    }
    if let Some(name) = after("--tool-call-parser", tool_parser) {
        arguments.extend(["--tool-call-parser".to_owned(), name.to_owned()]);
    }
    arguments
}

/// Rewrites a checkpoint registration for SGLang. The pool holds one full context; the
/// parallel requests Juiced admits share it.
pub fn registration(registration: &mut Value, context: u64, parallel: u32, family: &[String]) {
    let id = registration["id"].as_str().unwrap_or_default().to_owned();
    let mut args: Vec<String> = PREFIX.map(str::to_owned).into();
    args.extend([
        "--port".into(),
        "{port}".into(),
        "--served-model-name".into(),
        id,
        "--context-length".into(),
        context.to_string(),
        "--max-total-tokens".into(),
        context.to_string(),
        "--max-running-requests".into(),
        parallel.to_string(),
    ]);
    args.extend(family.iter().cloned());
    let profile = &mut registration["execution_profile"];
    profile["adapter"] = json!(crate::config::Provider::Sglang);
    profile["implementation_id"] = json!(crate::config::Provider::Sglang.implementation_id());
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

    fn args(extra: &[&str]) -> Vec<String> {
        PREFIX
            .iter()
            .chain(extra)
            .map(|value| (*value).to_owned())
            .collect()
    }

    #[test]
    fn a_checkpoint_registration_becomes_an_sglang_launch() {
        let mut registration = json!({"id": "user.qwen", "execution_profile": {
            "adapter": "vllm", "args": ["-I", "-B", "-m", "vllm.entrypoints.cli.main", "serve", "{model}"],
        }});
        let family = family_arguments("Qwen3ForCausalLM", Some("Qwen3-0.6B"));
        assert_eq!(
            family,
            [
                "--reasoning-parser",
                "qwen3",
                "--tool-call-parser",
                "hermes"
            ]
        );
        super::registration(&mut registration, 8192, 4, &family);
        let profile = &registration["execution_profile"];
        assert_eq!(profile["adapter"], "sglang");
        assert_eq!(registration["max_inflight"], 4);
        let args = strings(&profile["args"]);
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--max-total-tokens", "8192"])
        );
        let (validated, bindings) = validate(&args).unwrap();
        assert_eq!(validated[bindings[0].unwrap()], "{model}");
        assert_eq!(validated[bindings[1].unwrap()], "{port}");
        assert_eq!(validated[bindings[2].unwrap()], "127.0.0.1");
    }

    /// `ReasoningParser.DetectorMap` and `FunctionCallParser.ToolCallParserEnum` of SGLang 1.0.0.
    const REASONING_1_0: &str = "apertus2509 beam deepseek-r1 deepseek-v3 deepseek-v4 deepseek-v41 dots glm45 ling3 hunyuan gpt-oss k2_horizon kimi kimi_k2 kimi_k3 mimo muse poolside_v1 qwen3 qwen3-thinking ernie55 minimax minimax-append-think minimax-m3 nanbeige step3 step3p5 mistral nemotron_3 granite_thinking_parser interns1 gemma4 gigachat35 inkling iquest_q1 flint cohere_command4 response_template xing4_0";
    const TOOLS_1_0: &str = "apertus2509 beam cohere_command4 deepseekv3 deepseekv31 deepseekv32 deepseekv4 deepseekv41 dots ernie55 glm glm47 flint gpt-oss granite_toolcall_parser k2_horizon kimi_k2 kimi_k3 lfm2 ling3 llama3 mimo minicpm5 mistral muse poolside_v1 pythonic qwen qwen3_coder spark25 step3 step3p5 xing4_0 minimax-m2 minimax-m3 nanbeige trinity interns1 hermes hunyuan gigachat3 gigachat35 gemma4 inkling iquest_q1 response_template";

    #[test]
    fn every_translated_parser_exists_in_sglang() {
        for name in [
            "qwen3",
            "deepseek_r1",
            "openai_gptoss",
            "glm45",
            "minimax_m2_append_think",
            "gemma4",
        ] {
            let translated = reasoning_parser(name).unwrap();
            assert!(
                REASONING_1_0.split(' ').any(|known| known == translated),
                "{name}"
            );
        }
        for name in [
            "openai",
            "glm45",
            "glm47",
            "minimax_m2",
            "gemma4",
            "qwen3_coder",
            "hermes",
            "llama4_pythonic",
            "llama3_json",
        ] {
            let translated = tool_parser(name).unwrap();
            assert!(
                TOOLS_1_0.split(' ').any(|known| known == translated),
                "{name}"
            );
        }
    }

    #[test]
    fn families_translate_to_sglang_parser_names() {
        for (architecture, hint, expected) in [
            (
                "Glm4MoeForCausalLM",
                "GLM-4.5-Air",
                &["--reasoning-parser", "glm45", "--tool-call-parser", "glm"][..],
            ),
            (
                "GptOssForCausalLM",
                "gpt-oss-20b",
                &[
                    "--reasoning-parser",
                    "gpt-oss",
                    "--tool-call-parser",
                    "gpt-oss",
                ],
            ),
            (
                "LlamaForCausalLM",
                "Llama-3.1-8B-Instruct",
                &["--tool-call-parser", "llama3"],
            ),
            ("SeedOssForCausalLM", "Seed-OSS-36B", &[]),
        ] {
            assert_eq!(
                family_arguments(architecture, Some(hint)),
                expected,
                "{hint}"
            );
        }
    }

    #[test]
    fn template_rejects_unreviewed_paths_and_bad_values() {
        for extra in [
            &["--port", "{port}", "--trust-remote-code"][..],
            &["--port", "{port}", "--download-dir", "/tmp"],
            &["--port", "{port}", "--chat-template", "/etc/passwd"],
            &["--port", "{port}", "--api-key", "x"],
            &["--port", "{port}", "--mem-fraction-static", "1.5"],
            &["--port", "{port}", "--kv-cache-dtype", "int3"],
            &["--port", "{port}", "--host", "0.0.0.0"],
            &["--port", "8000"],
            &["--port", "{port}", "--port", "{port}"],
            &["--context-length", "4096"],
        ] {
            assert!(validate(&args(extra)).is_err(), "{extra:?}");
        }
        let (resolved, _) = validate(&args(&[
            "--port={port}",
            "--preferred-sampling-params",
            "{\"temperature\":0.6}",
            "--chunked-prefill-size",
            "-1",
            "--enable-mixed-chunk",
        ]))
        .unwrap();
        assert_eq!(&resolved[resolved.len() - 2..], ["--host", "127.0.0.1"]);
    }

    #[test]
    fn the_pool_follows_its_precision() {
        let checkpoint = crate::vllm::Checkpoint {
            layers: Some(28),
            kv_heads: Some(8),
            head_dimension: Some(128),
            ..Default::default()
        };
        assert_eq!(pool_bytes(&checkpoint, 1000, "auto"), Some(114_688_000));
        assert_eq!(pool_bytes(&checkpoint, 1000, "fp8_e4m3"), Some(57_344_000));
    }

    #[test]
    fn the_rope_base_of_a_checkpoint_reaches_classes_that_would_miss_it() {
        let directory = tempfile::tempdir().unwrap();
        let bound = |config: &str, extra: &[&str]| {
            std::fs::write(directory.path().join("config.json"), config).unwrap();
            let mut arguments = vec![
                "--model-path".to_owned(),
                directory.path().to_str().unwrap().to_owned(),
            ];
            arguments.extend(extra.iter().map(|value| (*value).to_owned()));
            super::bind_rope_theta(&mut arguments);
            arguments
                .iter()
                .position(|argument| argument == "--json-model-override-args")
                .map(|position| serde_json::from_str::<Value>(&arguments[position + 1]).unwrap())
        };
        let root = r#"{"architectures":["Qwen3MoeForCausalLM"],"rope_theta":1000000.0}"#;
        let nested = r#"{"architectures":["Qwen3NextForCausalLM"],
            "rope_parameters":{"rope_theta":10000000,"rope_type":"default"}}"#;
        assert_eq!(bound(root, &[]), Some(json!({"rope_theta": 1000000.0})));
        assert_eq!(bound(nested, &[]), Some(json!({"rope_theta": 10000000})));
        assert_eq!(
            bound(root, &["--json-model-override-args", r#"{"a":1}"#]),
            Some(json!({"a": 1, "rope_theta": 1000000.0}))
        );
        assert_eq!(
            bound(root, &["--json-model-override-args", r#"{"rope_theta":5}"#]),
            Some(json!({"rope_theta": 5}))
        );
        let other = r#"{"architectures":["LlamaForCausalLM"],"rope_theta":500000.0}"#;
        assert_eq!(bound(other, &[]), None);
        assert_eq!(
            bound(r#"{"architectures":["Qwen3MoeForCausalLM"]}"#, &[]),
            None
        );
    }
}
