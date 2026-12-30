//! KTransformers launch contract. KTransformers is an SGLang fork that keeps most experts of
//! a mixture-of-experts checkpoint in RAM and computes them on the CPU, while the attention,
//! the KV cache and as many experts as fit stay on the GPU. It starts like SGLang (see
//! `sglang`), with the checkpoint directory given a second time as `--kt-weight-path`, which
//! the launch plan appends.

use crate::runtime_arguments::Error;
use crate::sglang::Arity;
use serde_json::{Value, json};

/// Reading a few hundred gigabytes of experts into RAM outlasts SGLang's own first start.
pub const STARTUP: std::time::Duration = std::time::Duration::from_secs(45 * 60);
/// CPU experts serve one step at a time, so more requests only slow each other down.
pub const PARALLEL: u32 = 2;
pub const METHODS: &[&str] = &["BF16", "FP8", "FP8_PERCHANNEL", "GPTQ_INT4", "RAWINT4"];

/// Checkpoint classes the fork can split without running code from the checkpoint. Kimi K2
/// and Qwen4 need `--trust-remote-code`, and DeepSeek V4 needs packages newer than the fork's.
pub const ARCHITECTURES: &[&str] = &[
    QWEN3_MOE,
    "Qwen3NextForCausalLM",
    "Qwen3_5MoeForConditionalGeneration",
    "Glm4MoeForCausalLM",
    GLM5_NEXT,
    "MiniMaxM2ForCausalLM",
    "DeepseekV3ForCausalLM",
];
const QWEN3_MOE: &str = "Qwen3MoeForCausalLM";
const GLM5_NEXT: &str = "Glm5NextForConditionalGeneration";

/// SGLang flags this older fork's parser lacks.
const MISSING: &[&str] = &[
    "--disable-decode-cuda-graph",
    "--disable-prefill-cuda-graph",
    "--stream-response-default-include-usage",
    "--language-model-only",
    "--cuda-graph-max-bs-decode",
    "--default-chat-template-kwargs",
];

const GIB: u64 = 1024 * 1024 * 1024;

/// A checkpoint's experts, read from its `config.json`.
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
pub struct Experts {
    pub method: &'static str,
    pub per_layer: u64,
    pub layers: u64,
    /// The weights of one expert.
    pub bytes: u64,
}

/// The experts of a checkpoint KTransformers can run, or `None`.
pub fn experts(config: &Value, architecture: &str) -> Option<Experts> {
    if !ARCHITECTURES.contains(&architecture) || config["model_type"] == "kimi_k2" {
        return None;
    }
    let text = config
        .get("text_config")
        .filter(|text| text.is_object())
        .unwrap_or(config);
    let field = |names: &[&str]| names.iter().find_map(|name| text[*name].as_u64());
    let method = method(config, text)?;
    let hidden = field(&["hidden_size"])?;
    let intermediate = field(&["moe_intermediate_size", "intermediate_size"])?;
    let parameters = hidden.checked_mul(intermediate)?.checked_mul(3)?;
    let layers = field(&["num_hidden_layers"])?;
    Some(Experts {
        method,
        per_layer: field(&["num_experts", "n_routed_experts", "num_local_experts"])
            .filter(|count| *count > 0)?,
        layers: layers
            .saturating_sub(field(&["first_k_dense_replace"]).unwrap_or(0))
            .max(1),
        bytes: match method {
            "BF16" => parameters.checked_mul(2)?,
            "GPTQ_INT4" => parameters / 2,
            _ => parameters,
        },
    })
}

/// The `--kt-method` that reads the checkpoint's own expert weights, so nothing is converted.
fn method(config: &Value, text: &Value) -> Option<&'static str> {
    let either = |name: &str| {
        config
            .get(name)
            .filter(|value| !value.is_null())
            .or_else(|| text.get(name))
    };
    let Some(quantization) = either("quantization_config").filter(|value| value.is_object()) else {
        let dtype = either("dtype").or_else(|| either("torch_dtype"))?;
        return (dtype == "bfloat16").then_some("BF16");
    };
    match quantization["quant_method"].as_str()? {
        "fp8" => Some("FP8"),
        "gptq" if quantization["bits"] == 4 => Some("GPTQ_INT4"),
        "compressed-tensors" => {
            let groups = quantization["config_groups"].as_object()?;
            (!groups.is_empty()
                && groups.values().all(|group| {
                    let weights = &group["weights"];
                    weights["num_bits"] == 8
                        && weights["type"] == "float"
                        && weights["strategy"] == "channel"
                }))
            .then_some("FP8_PERCHANNEL")
        }
        _ => None,
    }
}

fn count(value: &str) -> bool {
    value.parse::<u32>().is_ok()
}

/// The fork's own reviewed flags. `--kt-weight-path` and the adapter paths are absent on
/// purpose: Juiced binds the first and does not offer the rest.
fn extra(flag: &str) -> Option<Arity> {
    Some(match flag {
        "--kt-enable-dynamic-expert-update"
        | "--disable-shared-experts-fusion"
        | "--enable-p2p-check" => Arity::Flag,
        "--kt-num-gpu-experts"
        | "--kt-gpu-prefill-token-threshold"
        | "--kt-max-deferred-experts-per-token" => Arity::Value(count),
        "--kt-cpuinfer" | "--kt-threadpool-count" => {
            Arity::Value(|value| count(value) && value.parse() != Ok(0u32))
        }
        "--kt-method" => Arity::Value(|value| METHODS.contains(&value)),
        "--kt-expert-placement-strategy" => {
            Arity::Value(|value| matches!(value, "uniform" | "front-loading" | "random"))
        }
        "--fp8-gemm-backend" => Arity::Value(|value| {
            matches!(value, "auto" | "triton" | "cutlass" | "flashinfer_trtllm")
        }),
        _ => return None,
    })
}

fn arity(flag: &str) -> Option<Arity> {
    extra(flag).or_else(|| {
        (!MISSING.contains(&flag))
            .then(|| crate::sglang::arity(flag))
            .flatten()
    })
}

pub(crate) fn flag_arity(flag: &str) -> Option<u8> {
    arity(flag).map(|arity| arity.values())
}

/// Validates a KTransformers template; see `sglang::validate`.
pub fn validate(arguments: &[String]) -> Result<(Vec<String>, [Option<usize>; 4]), Error> {
    crate::sglang::validate_with(arguments, arity, "KTransformers")
}

/// Appends the directory KTransformers reads the CPU experts from: the checkpoint itself.
pub fn bind_weights(arguments: &mut Vec<String>) {
    if let Some(directory) = arguments
        .iter()
        .position(|argument| argument == "--model-path")
        .and_then(|position| arguments.get(position + 1))
        .cloned()
    {
        arguments.extend(["--kt-weight-path".to_owned(), directory]);
    }
}

/// GPU memory a model can have once Juiced unloads its own models. What a desktop or another
/// program holds stays taken.
pub fn usable_vram(total: u64, free: Option<u64>, juiced: u64) -> u64 {
    free.map_or(total, |free| free.saturating_add(juiced).min(total))
}

/// How a checkpoint is split between one GPU and the CPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Split {
    pub gpu_experts: u64,
    /// Prompts at least this long read their experts through the GPU, one layer at a time.
    pub prefill_threshold: u64,
    pub memory_fraction: f64,
}

/// The share of the GPU kept outside SGLang's static memory for activations.
const WORKSPACE_BYTES: u64 = 2 * GIB;
/// What CUDA itself takes when the engine starts, before it measures what is free.
const CUDA_BYTES: u64 = 3 * GIB / 4;
const PREFILL_THRESHOLD: u64 = 2048;

pub fn split(checkpoint: &crate::vllm::Checkpoint, kv_bytes: u64, gpu_bytes: u64) -> Option<Split> {
    let experts = checkpoint.experts.as_ref()?;
    let gpu_bytes = gpu_bytes.saturating_sub(CUDA_BYTES);
    let layer = experts.bytes.saturating_mul(experts.per_layer);
    let on_cpu = layer.saturating_mul(experts.layers);
    let always_on_gpu = checkpoint
        .weights_bytes
        .saturating_sub(on_cpu)
        .saturating_add(kv_bytes);
    // Reading a long prompt through the GPU needs room for one whole layer of experts.
    let layerwise = always_on_gpu
        .saturating_add(layer)
        .saturating_add(WORKSPACE_BYTES)
        <= gpu_bytes;
    let outside = WORKSPACE_BYTES + if layerwise { layer } else { 0 };
    let memory_fraction =
        (gpu_bytes.saturating_sub(outside) as f64 / gpu_bytes.max(1) as f64).clamp(0.3, 0.9);
    // The launch argument has two decimals, so the experts are counted from the rounded value.
    let memory_fraction = (memory_fraction * 100.0).floor() / 100.0;
    let fixed = (gpu_bytes as f64 * memory_fraction) as u64;
    // Loading GPTQ weights reorders them, and this model class's loader never lets go of the
    // originals, so each expert on the GPU takes its room twice.
    let copies = if experts.method == "GPTQ_INT4" && checkpoint.architecture == QWEN3_MOE {
        2
    } else {
        1
    };
    let per_layer = experts
        .bytes
        .saturating_mul(experts.layers)
        .saturating_mul(copies)
        .max(1);
    let gpu_experts = if checkpoint.architecture == GLM5_NEXT {
        0
    } else {
        (fixed.saturating_sub(always_on_gpu) / per_layer).min(experts.per_layer)
    };
    Some(Split {
        gpu_experts,
        prefill_threshold: if layerwise { PREFILL_THRESHOLD } else { 0 },
        memory_fraction,
    })
}

/// Splits the model again for the GPU memory free at this launch. A value the operator changed
/// since the registration stays.
pub fn refit(spec: &mut crate::config::ModelSpec, free: u64) {
    let profile = &mut spec.execution_profile;
    let Some(origin) = spec.launch_origin.as_mut() else {
        return;
    };
    let Some(checkpoint) = crate::vllm::checkpoint(&spec.model_file) else {
        return;
    };
    let kv_bytes =
        crate::sglang::registered_pool_bytes(&spec.model_file, &profile.args).unwrap_or(GIB);
    let Some(split) = split(&checkpoint, kv_bytes, free) else {
        return;
    };
    for (flag, value) in [
        ("--kt-num-gpu-experts", split.gpu_experts.to_string()),
        (
            "--kt-gpu-prefill-token-threshold",
            split.prefill_threshold.to_string(),
        ),
        (
            "--mem-fraction-static",
            format!("{:.2}", split.memory_fraction),
        ),
    ] {
        let position = |arguments: &[String]| {
            arguments
                .iter()
                .position(|argument| argument == flag)
                .map(|position| position + 1)
                .filter(|position| *position < arguments.len())
        };
        if let (Some(saved), Some(first)) = (position(&profile.args), position(&origin.arguments))
            && profile.args[saved] == origin.arguments[first]
        {
            profile.args[saved] = value.clone();
            origin.arguments[first] = value;
        }
    }
}

/// NUMA nodes with their own CPUs; KTransformers runs one thread pool on each.
pub fn numa_nodes() -> u64 {
    std::fs::read_dir("/sys/devices/system/node")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("node"))
                .is_some_and(|number| number.parse::<u32>().is_ok())
                && std::fs::read_to_string(entry.path().join("cpulist"))
                    .is_ok_and(|list| !list.trim().is_empty())
        })
        .count()
        .max(1) as u64
}

pub struct Host {
    pub gpu_bytes: Option<u64>,
    pub cores: Option<u64>,
    pub numa_nodes: u64,
}

/// Rewrites a checkpoint registration for KTransformers.
pub fn registration(
    registration: &mut Value,
    checkpoint: &crate::vllm::Checkpoint,
    context: u64,
    host: &Host,
    family: &[String],
) {
    crate::sglang::registration(registration, context, PARALLEL, family);
    let provider = crate::config::Provider::KTransformers;
    let kv_bytes = crate::sglang::pool_bytes(checkpoint, context, "auto").unwrap_or(GIB);
    let split = host
        .gpu_bytes
        .and_then(|gpu| split(checkpoint, kv_bytes, gpu))
        .unwrap_or(Split {
            gpu_experts: 0,
            prefill_threshold: 0,
            memory_fraction: 0.8,
        });
    // The last cores run the GPU's own work; a pool on every core makes both slower.
    let threads = host
        .cores
        .map_or(4, |cores| (cores * 9 / 10).max(host.numa_nodes));
    let method = checkpoint
        .experts
        .as_ref()
        .map_or(METHODS[0], |experts| experts.method);
    let profile = &mut registration["execution_profile"];
    profile["adapter"] = json!(provider);
    profile["implementation_id"] = json!(provider.implementation_id());
    if let Some(args) = profile["args"].as_array_mut() {
        args.extend(
            [
                "--kt-method".to_owned(),
                method.to_owned(),
                "--kt-cpuinfer".into(),
                threads.to_string(),
                "--kt-threadpool-count".into(),
                host.numa_nodes.to_string(),
                "--kt-num-gpu-experts".into(),
                split.gpu_experts.to_string(),
                "--kt-gpu-prefill-token-threshold".into(),
                split.prefill_threshold.to_string(),
                "--mem-fraction-static".into(),
                format!("{:.2}", split.memory_fraction),
                "--chunked-prefill-size".into(),
                "4096".into(),
                "--disable-shared-experts-fusion".into(),
            ]
            .map(Value::from),
        );
        if checkpoint.architecture != GLM5_NEXT {
            args.extend(["--attention-backend", "triton"].map(Value::from));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gptq() -> crate::vllm::Checkpoint {
        crate::vllm::Checkpoint {
            architecture: "Qwen3MoeForCausalLM".into(),
            layers: Some(48),
            kv_heads: Some(4),
            head_dimension: Some(128),
            weights_bytes: 17 * GIB,
            experts: experts(
                &json!({"num_hidden_layers": 48, "hidden_size": 2048, "num_experts": 128,
                    "moe_intermediate_size": 768, "torch_dtype": "bfloat16",
                    "quantization_config": {"quant_method": "gptq", "bits": 4}}),
                "Qwen3MoeForCausalLM",
            ),
            ..Default::default()
        }
    }

    #[test]
    fn the_method_follows_the_weights_as_published() {
        let read = |architecture: &str, extra: Value| {
            let mut config = json!({"num_hidden_layers": 4, "hidden_size": 64,
                "moe_intermediate_size": 32, "num_experts": 8});
            for (key, value) in extra.as_object().unwrap() {
                config[key] = value.clone();
            }
            experts(&config, architecture).map(|experts| (experts.method, experts.bytes))
        };
        let moe = "Qwen3MoeForCausalLM";
        assert_eq!(
            read(moe, json!({"dtype": "bfloat16"})),
            Some(("BF16", 12288))
        );
        assert_eq!(
            read(moe, json!({"quantization_config": {"quant_method": "fp8"}})),
            Some(("FP8", 6144))
        );
        let channel = |bits: u32| {
            json!({"quantization_config": {"quant_method": "compressed-tensors",
                "config_groups": {"group_0": {"weights":
                    {"num_bits": bits, "type": "float", "strategy": "channel"}}}}})
        };
        assert_eq!(
            read("Glm4MoeForCausalLM", channel(8)),
            Some(("FP8_PERCHANNEL", 6144))
        );
        for (architecture, extra) in [
            ("Glm4MoeForCausalLM", channel(4)),
            (moe, json!({"dtype": "float16"})),
            (
                moe,
                json!({"quantization_config": {"quant_method": "gptq", "bits": 8}}),
            ),
            (
                "Qwen4MoeForConditionalGeneration",
                json!({"dtype": "bfloat16"}),
            ),
            (
                "DeepseekV3ForCausalLM",
                json!({"model_type": "kimi_k2", "dtype": "bfloat16"}),
            ),
            ("LlamaForCausalLM", json!({"dtype": "bfloat16"})),
        ] {
            assert_eq!(read(architecture, extra.clone()), None, "{extra}");
        }
    }

    #[test]
    fn a_vision_wrapper_keeps_its_experts_in_the_text_config() {
        let found = experts(
            &json!({"quantization_config": {"quant_method": "fp8"}, "text_config": {
                "num_hidden_layers": 40, "hidden_size": 2048, "num_experts": 256,
                "moe_intermediate_size": 512}}),
            "Qwen3_5MoeForConditionalGeneration",
        )
        .unwrap();
        assert_eq!((found.per_layer, found.layers), (256, 40));
    }

    #[test]
    fn a_desktop_on_the_gpu_leaves_fewer_experts_there() {
        let (total, free) = (16 * GIB, 13 * GIB);
        assert_eq!(usable_vram(total, None, 0), total);
        assert_eq!(usable_vram(total, Some(3 * GIB), 10 * GIB), free);
        assert_eq!(usable_vram(total, Some(free), 5 * GIB), total);
        let experts = |gpu| split(&gptq(), GIB, gpu).unwrap().gpu_experts;
        assert!(experts(usable_vram(total, Some(free), 0)) < experts(total));
    }

    #[test]
    fn a_launch_splits_again_but_keeps_what_the_operator_set() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config.json");
        std::fs::write(
            &config,
            r#"{"architectures":["Qwen3MoeForCausalLM"],"num_hidden_layers":48,
               "num_attention_heads":32,"num_key_value_heads":4,"head_dim":128,
               "hidden_size":2048,"num_experts":128,"moe_intermediate_size":768,
               "torch_dtype":"bfloat16","quantization_config":{"quant_method":"gptq","bits":4}}"#,
        )
        .unwrap();
        std::fs::File::create(directory.path().join("model.safetensors"))
            .unwrap()
            .set_len(17 * GIB)
            .unwrap();
        let crate::config::Registration(mut spec) = serde_json::from_value(json!({
            "id": "moe", "model_file": config, "resident_bytes": 1, "max_inflight": 1,
            "operations": ["chat/completions"],
            "execution_profile": {"schema_version": 1, "adapter": "ktransformers",
                "implementation_id": "ktransformers", "command": "/opt/python/bin/python3",
                "args": ["-I", "-B", "-m", "sglang.launch_server", "--model-path", "{model}",
                    "--port", "{port}", "--served-model-name", "moe", "--max-total-tokens", "8192",
                    "--kt-num-gpu-experts", "100", "--mem-fraction-static", "0.86"]}
        }))
        .unwrap();
        let saved = |spec: &crate::config::ModelSpec, back: usize| {
            let args = &spec.execution_profile.args;
            args[args.len() - back].clone()
        };
        let experts = |spec: &crate::config::ModelSpec| saved(spec, 3).parse::<u64>().unwrap();
        spec.launch_origin = Some(crate::config::LaunchOrigin {
            arguments: spec.execution_profile.args.clone(),
        });
        refit(&mut spec, 14 * GIB);
        let less = experts(&spec);
        assert!((1..100).contains(&less), "{less}");
        assert_eq!(
            spec.launch_origin.as_ref().unwrap().arguments,
            spec.execution_profile.args
        );
        refit(&mut spec, 12 * GIB);
        assert!(experts(&spec) < less);
        let position = spec.execution_profile.args.len() - 3;
        spec.execution_profile.args[position] = "7".into();
        let fraction = saved(&spec, 1);
        refit(&mut spec, 16 * GIB);
        assert_eq!(experts(&spec), 7);
        assert_ne!(saved(&spec, 1), fraction);
    }

    #[test]
    fn a_larger_gpu_holds_more_experts() {
        let checkpoint = gptq();
        let kv = GIB;
        let small = split(&checkpoint, kv, 8 * GIB).unwrap();
        let large = split(&checkpoint, kv, 16 * GIB).unwrap();
        assert!(small.gpu_experts < large.gpu_experts, "{small:?} {large:?}");
        assert!(large.gpu_experts < 128);
        let mut once = checkpoint.clone();
        once.architecture = "Glm4MoeForCausalLM".into();
        let single = split(&once, kv, 16 * GIB).unwrap();
        assert!(single.gpu_experts >= 2 * large.gpu_experts, "{single:?}");
        assert_eq!(split(&checkpoint, kv, 48 * GIB).unwrap().gpu_experts, 128);
        assert_eq!(large.prefill_threshold, PREFILL_THRESHOLD);
        let experts = checkpoint.experts.as_ref().unwrap();
        let used = checkpoint.weights_bytes
            - experts.bytes * experts.layers * (experts.per_layer - 2 * large.gpu_experts)
            + kv;
        assert!((used as f64) < large.memory_fraction * (16 * GIB) as f64);
        // A GPU that cannot even hold the rest of the model keeps every expert on the CPU.
        let tiny = split(&checkpoint, 20 * GIB, 8 * GIB).unwrap();
        assert_eq!((tiny.gpu_experts, tiny.prefill_threshold), (0, 0));
    }

    #[test]
    fn a_registration_binds_the_checkpoint_twice_only_at_launch() {
        let mut registration = json!({"id": "moe", "execution_profile": {"args": []}});
        super::registration(
            &mut registration,
            &gptq(),
            8192,
            &Host {
                gpu_bytes: Some(16 * GIB),
                cores: Some(8),
                numa_nodes: 1,
            },
            &["--reasoning-parser".into(), "qwen3".into()],
        );
        let profile = &registration["execution_profile"];
        assert_eq!(profile["adapter"], "ktransformers");
        assert_eq!(registration["max_inflight"], PARALLEL);
        let args: Vec<String> = serde_json::from_value(profile["args"].clone()).unwrap();
        let (mut validated, bindings) = validate(&args).unwrap();
        let has = |flag: &str, value: &str| validated.windows(2).any(|pair| pair == [flag, value]);
        assert!(has("--kt-method", "GPTQ_INT4"));
        assert!(has("--kt-cpuinfer", "7"));
        assert!(!validated.contains(&"--kt-weight-path".to_owned()));
        validated[bindings[0].unwrap()] = "/models/moe".into();
        bind_weights(&mut validated);
        assert_eq!(
            &validated[validated.len() - 2..],
            ["--kt-weight-path", "/models/moe"]
        );
    }

    #[test]
    fn paths_remote_code_and_flags_of_a_newer_sglang_are_refused() {
        let base: Vec<String> = crate::sglang::PREFIX
            .iter()
            .chain(&["--port", "{port}"])
            .map(|value| (*value).to_owned())
            .collect();
        assert!(validate(&base).is_ok());
        for extra in [
            &["--trust-remote-code"][..],
            &["--kt-weight-path", "/etc"],
            &["--kt-expert-lora-path", "/etc"],
            &["--kt-method", "AMXINT4"],
            &["--kt-cpuinfer", "0"],
            &["--kt-num-gpu-experts", "-1"],
            &["--language-model-only"],
        ] {
            let mut args = base.clone();
            args.extend(extra.iter().map(|value| (*value).to_owned()));
            assert!(validate(&args).is_err(), "{extra:?}");
        }
    }
}
