//! Engine-neutral launch settings for engines whose launch arguments hold their configuration.
//! Each engine lists the settings it supports and the flag each one writes; the console renders
//! the same groups (context, KV cache, prompt caching, batching, sampling) for every engine.

use crate::config::Provider;
use crate::runtime_arguments::Error;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Count {
        min: u64,
        max: u64,
    },
    Bytes {
        min: u64,
        max: u64,
    },
    /// A byte size the engine reads with a unit, written in whole MiB such as `4096MiB`.
    Mebibytes {
        min: u64,
        max: u64,
    },
    Choice(&'static [&'static str]),
    /// `true` writes the flag, `false` writes `off` (or nothing), `null` leaves the engine default.
    Switch {
        off: Option<&'static str>,
    },
    /// A feature the engine runs by default; `false` writes the flag that turns it off and
    /// `true` or `null` leaves the default.
    Disable,
    /// A field inside the engine's JSON generation-config override.
    Generation {
        field: &'static str,
        min: f64,
        max: f64,
        whole: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub key: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub flag: &'static str,
    pub kind: Kind,
    pub advanced: bool,
}

pub const GROUPS: [(&str, &str); 8] = [
    ("context", "Context and requests"),
    ("input", "Input"),
    ("kv_cache", "KV cache"),
    ("prompt_cache", "Prompt caching"),
    ("batching", "Batching"),
    ("execution", "Execution"),
    ("decoding", "Decoding"),
    ("sampling", "Sampling defaults"),
];

const GIB: u64 = 1 << 30;
const VLLM_GENERATION: &str = "--override-generation-config";

const fn temperature(flag: &'static str) -> Setting {
    Setting {
        key: "temperature",
        group: "sampling",
        label: "Temperature",
        help: "Higher values give more varied replies.",
        flag,
        kind: Kind::Generation {
            field: "temperature",
            min: 0.0,
            max: 100.0,
            whole: false,
        },
        advanced: false,
    }
}

const fn top_p(flag: &'static str) -> Setting {
    Setting {
        key: "top_p",
        group: "sampling",
        label: "Top P",
        help: "Keeps the most likely tokens that add up to this probability.",
        flag,
        kind: Kind::Generation {
            field: "top_p",
            min: 0.0,
            max: 1.0,
            whole: false,
        },
        advanced: true,
    }
}

const fn min_p(flag: &'static str) -> Setting {
    Setting {
        key: "min_p",
        group: "sampling",
        label: "Min P",
        help: "Drops tokens less likely than this share of the best token.",
        flag,
        kind: Kind::Generation {
            field: "min_p",
            min: 0.0,
            max: 1.0,
            whole: false,
        },
        advanced: true,
    }
}

const fn repetition_penalty(flag: &'static str) -> Setting {
    Setting {
        key: "repeat_penalty",
        group: "sampling",
        label: "Repetition penalty",
        help: "1 leaves repetition unchanged. Higher values discourage repeats.",
        flag,
        kind: Kind::Generation {
            field: "repetition_penalty",
            min: 0.0,
            max: 100.0,
            whole: false,
        },
        advanced: true,
    }
}

const VLLM: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use.",
        flag: "--max-model-len",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Requests the engine batches together. More requests share the same KV cache.",
        flag: "--max-num-seqs",
        kind: Kind::Count { min: 1, max: 4096 },
        advanced: false,
    },
    Setting {
        key: "kv_cache_bytes",
        group: "kv_cache",
        label: "KV cache size",
        help: "Memory reserved for the KV cache. It bounds how many tokens all running requests hold at once.",
        flag: "--kv-cache-memory-bytes",
        kind: Kind::Bytes {
            min: 64 << 20,
            max: 1024 * GIB,
        },
        advanced: false,
    },
    Setting {
        key: "kv_cache_type",
        group: "kv_cache",
        label: "KV cache precision",
        help: "FP8 halves KV cache memory and may lower quality. Auto follows the model.",
        flag: "--kv-cache-dtype",
        kind: Kind::Choice(&["auto", "fp8", "fp8_e4m3", "fp8_e5m2", "bfloat16", "float16"]),
        advanced: true,
    },
    Setting {
        key: "prefix_caching",
        group: "prompt_cache",
        label: "Prefix caching",
        help: "Reuses the KV cache of a shared prompt start, such as a system prompt or earlier turns.",
        flag: "--enable-prefix-caching",
        kind: Kind::Switch {
            off: Some("--no-enable-prefix-caching"),
        },
        advanced: true,
    },
    Setting {
        key: "batch_size",
        group: "batching",
        label: "Batch tokens",
        help: "Tokens the engine schedules per step across requests. Lower it to reduce peak memory.",
        flag: "--max-num-batched-tokens",
        kind: Kind::Count {
            min: 1,
            max: 16_777_216,
        },
        advanced: true,
    },
    Setting {
        key: "chunked_prefill",
        group: "batching",
        label: "Chunked prefill",
        help: "Splits long prompts into steps so replies keep streaming while a prompt is read.",
        flag: "--enable-chunked-prefill",
        kind: Kind::Switch {
            off: Some("--no-enable-chunked-prefill"),
        },
        advanced: true,
    },
    Setting {
        key: "eager",
        group: "execution",
        label: "Eager mode",
        help: "Skips graph capture. Starts faster and uses less memory, but generates slower.",
        flag: "--enforce-eager",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    temperature(VLLM_GENERATION),
    top_p(VLLM_GENERATION),
    Setting {
        key: "top_k",
        group: "sampling",
        label: "Top K",
        help: "Picks from this many candidate tokens. 0 turns the limit off.",
        flag: VLLM_GENERATION,
        kind: Kind::Generation {
            field: "top_k",
            min: 0.0,
            max: 2_147_483_647.0,
            whole: true,
        },
        advanced: true,
    },
    min_p(VLLM_GENERATION),
    repetition_penalty(VLLM_GENERATION),
];

const CACHE_RAM: Setting = Setting {
    key: "cache_ram_mib",
    group: "prompt_cache",
    label: "Prompt cache memory",
    help: "MiB of memory that keeps recent prompts' KV cache, so a returning conversation skips re-reading its start. 0 turns it off. Empty uses Juiced's default.",
    flag: "--cache-ram",
    kind: Kind::Count {
        min: 0,
        max: 1_048_576,
    },
    advanced: true,
};

const CTX_CHECKPOINTS: Setting = Setting {
    key: "ctx_checkpoints",
    group: "prompt_cache",
    label: "Context checkpoints",
    help: "Snapshots kept per request for sliding-window and hybrid models, so an edited conversation resumes without a full re-read. Each uses memory.",
    flag: "--ctx-checkpoints",
    kind: Kind::Count { min: 0, max: 256 },
    advanced: true,
};

/// Off leaves the attached vision projector out of the launch and its memory out of the
/// reservation; Juiced writes llama.cpp's own `--no-mmproj`.
const VISION: Setting = Setting {
    key: "vision",
    group: "input",
    label: "Image input",
    help: "Off runs the model as text only: its vision projector stays on disk and out of memory. Only models with a projector use it.",
    flag: crate::companions::TEXT_ONLY,
    kind: Kind::Disable,
    advanced: false,
};

const LLAMA: &[Setting] = &[
    VISION,
    CACHE_RAM,
    Setting {
        key: "cache_reuse",
        group: "prompt_cache",
        label: "Cache reuse chunk",
        help: "Reuses cached prompt pieces at least this many tokens long even when earlier text changed, by shifting the cache. 0 turns it off.",
        flag: "--cache-reuse",
        kind: Kind::Count { min: 0, max: 65536 },
        advanced: true,
    },
    CTX_CHECKPOINTS,
];

/// ik_llama.cpp has no `--cache-reuse`; its own CPU and MoE paths add settings.
const IK_LLAMA: &[Setting] = &[
    VISION,
    CACHE_RAM,
    CTX_CHECKPOINTS,
    Setting {
        key: "run_time_repack",
        group: "execution",
        label: "Repack weights at load",
        help: "Rearranges weights at load into layouts the CPU multiplies faster. The model then loads into RAM instead of being mapped from disk.",
        flag: "--run-time-repack",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    Setting {
        key: "mla",
        group: "kv_cache",
        label: "MLA mode",
        help: "Multi-head latent attention for DeepSeek models: 1, 2 or 3 trade KV cache size against speed. 0 turns it off. Other models ignore it.",
        flag: "--mla-use",
        kind: Kind::Count { min: 0, max: 3 },
        advanced: true,
    },
    Setting {
        key: "attention_max_batch",
        group: "batching",
        label: "Attention batch limit",
        help: "MiB the attention step may use at once. Lower values cap the compute buffer for long contexts at some speed.",
        flag: "--attention-max-batch",
        kind: Kind::Count { min: 0, max: 65536 },
        advanced: true,
    },
];

const THREADS: Setting = Setting {
    key: "threads",
    group: "execution",
    label: "Threads",
    help: "CPU threads the engine uses. Empty lets the engine choose.",
    flag: "--threads",
    kind: Kind::Count { min: 1, max: 1024 },
    advanced: true,
};

const WHISPER: &[Setting] = &[
    THREADS,
    Setting {
        key: "flash_attention",
        group: "execution",
        label: "Flash attention",
        help: "Faster attention where the backend supports it.",
        flag: "--flash-attn",
        kind: Kind::Switch {
            off: Some("--no-flash-attn"),
        },
        advanced: true,
    },
    Setting {
        key: "beam_size",
        group: "decoding",
        label: "Beam size",
        help: "Transcripts the engine compares at each step. Larger can be more accurate and is slower.",
        flag: "--beam-size",
        kind: Kind::Count { min: 1, max: 16 },
        advanced: true,
    },
    Setting {
        key: "best_of",
        group: "decoding",
        label: "Best of",
        help: "Candidates sampled when the engine falls back from greedy decoding.",
        flag: "--best-of",
        kind: Kind::Count { min: 1, max: 16 },
        advanced: true,
    },
];

const PARAKEET: &[Setting] = &[
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Transcriptions the engine runs at once.",
        flag: "--concurrency",
        kind: Kind::Count { min: 1, max: 64 },
        advanced: true,
    },
    THREADS,
];

const DS4: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use.",
        flag: "--ctx",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "batch_size",
        group: "batching",
        label: "Prefill chunk",
        help: "Prompt tokens read per step. Lower it to reduce peak memory.",
        flag: "--prefill-chunk",
        kind: Kind::Count {
            min: 1,
            max: 1_048_576,
        },
        advanced: true,
    },
    THREADS,
];

const EXLLAMAV3: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use.",
        flag: "--max-seq-len",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Requests the engine generates at once. They share the KV cache.",
        flag: "--max-batch-size",
        kind: Kind::Count { min: 1, max: 1024 },
        advanced: false,
    },
    Setting {
        key: "kv_cache_tokens",
        group: "kv_cache",
        label: "KV cache size",
        help: "Tokens the cache holds across all requests, in steps of 256. It must hold at least one full context.",
        flag: "--cache-size",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "kv_cache_type",
        group: "kv_cache",
        label: "KV cache precision",
        help: "Q8 halves cache memory with little quality loss; Q6 and Q4 save more.",
        flag: "--cache-mode",
        kind: Kind::Choice(&["FP16", "Q8", "Q6", "Q4"]),
        advanced: true,
    },
    Setting {
        key: "batch_size",
        group: "batching",
        label: "Prefill chunk",
        help: "Prompt tokens read per step. Lower it to reduce peak memory.",
        flag: "--chunk-size",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: true,
    },
];

const SGLANG_SAMPLING: &str = "--preferred-sampling-params";

const SGLANG: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use.",
        flag: "--context-length",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Requests the engine batches together. They share the KV cache.",
        flag: "--max-running-requests",
        kind: Kind::Count { min: 1, max: 4096 },
        advanced: false,
    },
    Setting {
        key: "kv_cache_tokens",
        group: "kv_cache",
        label: "KV cache size",
        help: "Tokens the KV cache holds across all requests and cached prefixes. It must hold at least one full context.",
        flag: "--max-total-tokens",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "kv_cache_type",
        group: "kv_cache",
        label: "KV cache precision",
        help: "FP8 halves KV cache memory and may lower quality. Auto follows the model.",
        flag: "--kv-cache-dtype",
        kind: Kind::Choice(crate::sglang::KV_CACHE_TYPES),
        advanced: true,
    },
    Setting {
        key: "prefix_caching",
        group: "prompt_cache",
        label: "Prefix caching",
        help: "Keeps finished requests' KV cache in a radix tree, so a shared system prompt or earlier turns are not read again.",
        flag: "--disable-radix-cache",
        kind: Kind::Disable,
        advanced: true,
    },
    Setting {
        key: "hierarchical_cache",
        group: "prompt_cache",
        label: "Host memory cache",
        help: "Moves prefixes evicted from GPU memory to host memory instead of dropping them, so longer histories stay cached.",
        flag: "--enable-hierarchical-cache",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    Setting {
        key: "hierarchical_cache_gib",
        group: "prompt_cache",
        label: "Host memory cache size",
        help: "GiB of host memory for the host memory cache. Empty uses twice the GPU KV cache.",
        flag: "--hicache-size",
        kind: Kind::Count { min: 1, max: 4096 },
        advanced: true,
    },
    Setting {
        key: "batch_size",
        group: "batching",
        label: "Prefill chunk",
        help: "Prompt tokens read per step, so replies keep streaming while a long prompt is read. Lower it to reduce peak memory.",
        flag: "--chunked-prefill-size",
        kind: Kind::Count {
            min: 1,
            max: 16_777_216,
        },
        advanced: true,
    },
    Setting {
        key: "mixed_chunk",
        group: "batching",
        label: "Mix prefill with decoding",
        help: "Generates for running requests in the same step that reads a new prompt.",
        flag: "--enable-mixed-chunk",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    Setting {
        key: "eager",
        group: "execution",
        label: "Eager mode",
        help: "Skips CUDA graph capture. Starts faster and uses less memory, but generates slower.",
        flag: "--disable-cuda-graph",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    Setting {
        key: "torch_compile",
        group: "execution",
        label: "Torch compile",
        help: "Compiles the model with torch.compile for faster small batches. The first start takes longer.",
        flag: "--enable-torch-compile",
        kind: Kind::Switch { off: None },
        advanced: true,
    },
    temperature(SGLANG_SAMPLING),
    top_p(SGLANG_SAMPLING),
    Setting {
        key: "top_k",
        group: "sampling",
        label: "Top K",
        help: "Picks from this many candidate tokens. -1 turns the limit off.",
        flag: SGLANG_SAMPLING,
        kind: Kind::Generation {
            field: "top_k",
            min: -1.0,
            max: 2_147_483_647.0,
            whole: true,
        },
        advanced: true,
    },
    min_p(SGLANG_SAMPLING),
    repetition_penalty(SGLANG_SAMPLING),
];

const MISTRALRS: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use.",
        flag: "--max-model-len",
        kind: Kind::Count {
            min: 256,
            max: 16_777_216,
        },
        advanced: false,
    },
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Requests the engine runs at once. They share the KV cache.",
        flag: "--max-seqs",
        kind: Kind::Count { min: 1, max: 1024 },
        advanced: false,
    },
    Setting {
        key: "paged_attention",
        group: "kv_cache",
        label: "Paged attention",
        help: "Stores the KV cache in blocks so requests share memory. CUDA builds only; Auto turns it on there.",
        flag: "--paged-attn",
        kind: Kind::Choice(&["auto", "on", "off"]),
        advanced: true,
    },
    Setting {
        key: "kv_cache_bytes",
        group: "kv_cache",
        label: "KV cache size",
        help: "Memory reserved for the paged KV cache across all requests. Needs paged attention; without it the cache grows as needed.",
        flag: "--kv-cache",
        kind: Kind::Mebibytes {
            min: 64 << 20,
            max: 1024 * GIB,
        },
        advanced: false,
    },
    Setting {
        key: "kv_cache_type",
        group: "kv_cache",
        label: "KV cache precision",
        help: "FP8 halves paged KV cache memory and may lower quality.",
        flag: "--pa-cache-type",
        kind: Kind::Choice(&["auto", "f8e4m3"]),
        advanced: true,
    },
    Setting {
        key: "prefix_cache_count",
        group: "prompt_cache",
        label: "Cached prefixes",
        help: "Earlier prompts whose KV cache is kept for reuse, such as a shared system prompt. 0 turns prefix caching off.",
        flag: "--prefix-cache-n",
        kind: Kind::Count { min: 0, max: 1024 },
        advanced: true,
    },
    Setting {
        key: "batch_size",
        group: "batching",
        label: "Batch tokens",
        help: "Tokens scheduled per step with paged attention. Lower it to reduce peak memory.",
        flag: "--max-num-batched-tokens",
        kind: Kind::Count {
            min: 1,
            max: 16_777_216,
        },
        advanced: true,
    },
    Setting {
        key: "prefill_chunk",
        group: "batching",
        label: "Prefill chunk",
        help: "Prompt tokens read per step while other requests are generating.",
        flag: "--max-prefill-chunk-tokens",
        kind: Kind::Count {
            min: 1,
            max: 1_048_576,
        },
        advanced: true,
    },
];

const STRATA: &[Setting] = &[
    Setting {
        key: "context_tokens",
        group: "context",
        label: "Context",
        help: "The longest prompt plus reply one request may use. The engine reserves its KV cache for the whole context at start.",
        flag: "--max-context",
        kind: Kind::Count {
            min: 256,
            max: 262_144,
        },
        advanced: false,
    },
    Setting {
        key: "parallel_slots",
        group: "context",
        label: "Parallel requests",
        help: "Requests decoded together, each in a slot with its own KV cache in VRAM. Empty decodes one request at a time.",
        flag: "--batch",
        kind: Kind::Count { min: 2, max: 8 },
        advanced: false,
    },
    Setting {
        key: "kv_cache_type",
        group: "kv_cache",
        label: "KV cache precision",
        help: "Lower precision leaves more VRAM for experts and may lower quality. Empty keeps FP32.",
        flag: "--kv",
        kind: Kind::Choice(&["fp32", "fp16", "fp8", "fp4"]),
        advanced: true,
    },
    Setting {
        key: "prefix_cache_count",
        group: "prompt_cache",
        label: "Prompt checkpoints",
        help: "Conversation checkpoints kept between requests, about 118 MB of RAM each, so a follow-up turn is not read from the start. 0 turns them off.",
        flag: "--prompt-cache",
        kind: Kind::Count { min: 0, max: 64 },
        advanced: true,
    },
    Setting {
        key: "conversation_cache_mib",
        group: "prompt_cache",
        label: "Parked conversations",
        help: "MiB of RAM for conversations another request displaced, so switching back does not read them again. Empty sizes it from free RAM; 0 turns it off.",
        flag: "--conversation-cache-mib",
        kind: Kind::Count {
            min: 0,
            max: 65_536,
        },
        advanced: true,
    },
    Setting {
        key: "mtp_drafts",
        group: "decoding",
        label: "MTP drafts",
        help: "Tokens the model's MTP layer drafts per step for verification. Empty starts without the MTP layer.",
        flag: "--mtp",
        kind: Kind::Count { min: 1, max: 8 },
        advanced: true,
    },
];

/// SGLang's settings with the CPU and GPU split first.
static KTRANSFORMERS: std::sync::LazyLock<Vec<Setting>> = std::sync::LazyLock::new(|| {
    [
        Setting {
            key: "gpu_experts",
            group: "execution",
            label: "Experts on the GPU",
            help: "Experts of each layer kept in GPU memory; the CPU computes the rest. Lower it when the GPU runs out of memory.",
            flag: "--kt-num-gpu-experts",
            kind: Kind::Count { min: 0, max: 4096 },
            advanced: false,
        },
        Setting {
            key: "cpu_threads",
            group: "execution",
            label: "CPU threads",
            help: "Threads that compute experts. Use a little fewer than the physical cores.",
            flag: "--kt-cpuinfer",
            kind: Kind::Count { min: 1, max: 1024 },
            advanced: false,
        },
        Setting {
            key: "gpu_prefill_threshold",
            group: "batching",
            label: "Read long prompts on the GPU",
            help: "Prompts of at least this many tokens pass their experts through the GPU, one layer at a time. 0 turns it off and frees GPU memory.",
            flag: "--kt-gpu-prefill-token-threshold",
            kind: Kind::Count {
                min: 0,
                max: 16_777_216,
            },
            advanced: true,
        },
    ]
    .into_iter()
    .chain(SGLANG.iter().copied())
    .collect()
});

/// The settings an engine adapter manages through its launch arguments.
pub fn settings(provider: Provider) -> &'static [Setting] {
    match provider {
        Provider::Vllm => VLLM,
        Provider::LlamaCpp => LLAMA,
        Provider::IkLlamaCpp => IK_LLAMA,
        Provider::WhisperCpp => WHISPER,
        Provider::Parakeet => PARAKEET,
        Provider::Ds4 => DS4,
        Provider::MistralRs => MISTRALRS,
        Provider::ExLlamaV3 => EXLLAMAV3,
        Provider::Sglang => SGLANG,
        Provider::KTransformers => &KTRANSFORMERS,
        Provider::Strata => STRATA,
        _ => &[],
    }
}

/// Other spellings the engine accepts for a setting's flag.
fn aliases(flag: &str) -> &'static [&'static str] {
    match flag {
        "--cache-ram" => &["-cram"],
        "--no-mmproj" => &["--no-mmproj-auto"],
        "--ctx-checkpoints" => &["-ctxcp", "--swa-checkpoints", "-ctx-ckpt"],
        "--run-time-repack" => &["-rtr"],
        "--mla-use" => &["-mla"],
        "--attention-max-batch" => &["-amb"],
        "--threads" => &["-t"],
        "--flash-attn" => &["-fa"],
        "--no-flash-attn" => &["-nfa"],
        "--beam-size" => &["-bs"],
        "--best-of" => &["-bo"],
        "--ctx" => &["-c"],
        _ => &[],
    }
}

fn names(name: &str, flag: &str) -> bool {
    name == flag || aliases(flag).contains(&name)
}

/// Whether `flag` belongs to one of the engine's settings rather than its extra arguments.
pub fn manages(provider: Provider, flag: &str) -> bool {
    settings(provider)
        .iter()
        .any(|setting| manages_setting(setting, flag))
}

/// Whether `flag` is one of the spellings `setting` writes.
pub fn manages_setting(setting: &Setting, flag: &str) -> bool {
    let flag = split(flag).0;
    names(flag, setting.flag)
        || matches!(setting.kind, Kind::Switch { off: Some(off) } if names(flag, off))
}

/// The field schema the console renders, in group order.
pub fn schema(provider: Provider) -> Value {
    let settings = settings(provider);
    let groups: Vec<Value> = GROUPS
        .iter()
        .filter(|(id, _)| settings.iter().any(|setting| setting.group == *id))
        .map(|(id, label)| json!({"id": id, "label": label}))
        .collect();
    let fields: Vec<Value> = settings
        .iter()
        .map(|setting| {
            let mut field = json!({"key": setting.key, "group": setting.group,
                "label": setting.label, "help": setting.help, "advanced": setting.advanced,
                "tier": if setting.advanced { "advanced" } else { "common" }, "effect": "reload"});
            match setting.kind {
                Kind::Count { min, max } => {
                    field["kind"] = json!("count");
                    field["min"] = json!(min);
                    field["max"] = json!(max);
                }
                Kind::Bytes { min, max } | Kind::Mebibytes { min, max } => {
                    field["kind"] = json!("bytes");
                    field["min"] = json!(min);
                    field["max"] = json!(max);
                }
                Kind::Choice(choices) => {
                    field["kind"] = json!("choice");
                    field["choices"] = json!(choices);
                }
                Kind::Switch { .. } | Kind::Disable => field["kind"] = json!("switch"),
                Kind::Generation {
                    min, max, whole, ..
                } => {
                    field["kind"] = json!(if whole { "count" } else { "decimal" });
                    field["min"] = json!(min);
                    field["max"] = json!(max);
                }
            }
            field
        })
        .collect();
    json!({"groups": groups, "fields": fields})
}

fn split(argument: &str) -> (&str, Option<&str>) {
    argument
        .split_once('=')
        .map_or((argument, None), |(flag, value)| (flag, Some(value)))
}

/// The value of `flag` in `args`, and whether it appears at all.
fn find<'a>(args: &'a [String], flag: &str, arity: usize) -> Option<Option<&'a str>> {
    let mut position = 0;
    while position < args.len() {
        let (name, inline) = split(&args[position]);
        if names(name, flag) {
            return Some(inline.or_else(|| {
                (arity > 0)
                    .then(|| args.get(position + 1).map(String::as_str))
                    .flatten()
            }));
        }
        position += 1;
    }
    None
}

fn arity(setting: &Setting) -> usize {
    match setting.kind {
        Kind::Switch { .. } | Kind::Disable => 0,
        _ => 1,
    }
}

/// Removes every occurrence of `flag` and its value.
fn remove(args: Vec<String>, flag: &str, arity: usize) -> Vec<String> {
    let mut output = Vec::with_capacity(args.len());
    let mut position = 0;
    while position < args.len() {
        let (name, inline) = split(&args[position]);
        if names(name, flag) {
            position += if inline.is_some() { 1 } else { 1 + arity };
            continue;
        }
        output.push(args[position].clone());
        position += 1;
    }
    output
}

fn byte_count(text: &str) -> Option<u64> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let number: u64 = digits.parse().ok()?;
    let unit = match text[digits.len()..].to_ascii_lowercase().as_str() {
        "" | "b" => 1,
        "k" | "kb" => 1000,
        "ki" | "kib" => 1 << 10,
        "m" | "mb" => 1_000_000,
        "mi" | "mib" => 1 << 20,
        "g" | "gb" => 1_000_000_000,
        "gi" | "gib" => 1 << 30,
        "t" | "tb" => 1_000_000_000_000,
        "ti" | "tib" => 1 << 40,
        _ => return None,
    };
    number.checked_mul(unit)
}

fn generation(args: &[String], flag: &str) -> Map<String, Value> {
    find(args, flag, 1)
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// The current value of each setting, `null` where the engine default applies.
pub fn values(provider: Provider, args: &[String]) -> Value {
    let mut view = Map::new();
    for setting in settings(provider) {
        let value = match setting.kind {
            Kind::Count { .. } => find(args, setting.flag, 1)
                .flatten()
                .and_then(|text| text.parse::<u64>().ok())
                .map(Value::from),
            Kind::Bytes { .. } | Kind::Mebibytes { .. } => find(args, setting.flag, 1)
                .flatten()
                .and_then(byte_count)
                .map(Value::from),
            Kind::Choice(_) => find(args, setting.flag, 1)
                .flatten()
                .map(|text| Value::from(text.to_owned())),
            Kind::Switch { off } => {
                if find(args, setting.flag, 0).is_some() {
                    Some(Value::Bool(true))
                } else if off.is_some_and(|off| find(args, off, 0).is_some()) {
                    Some(Value::Bool(false))
                } else {
                    None
                }
            }
            Kind::Disable => find(args, setting.flag, 0).map(|_| Value::Bool(false)),
            Kind::Generation { field, .. } => generation(args, setting.flag).get(field).cloned(),
        };
        view.insert(setting.key.to_owned(), value.unwrap_or(Value::Null));
    }
    Value::Object(view)
}

fn invalid(message: String) -> Error {
    Error {
        code: "invalid_engine_settings",
        message,
    }
}

/// Applies a merge patch: a value sets the setting, `null` restores the engine default and
/// absent keys keep their arguments.
pub fn apply(
    provider: Provider,
    args: &[String],
    patch: &Map<String, Value>,
) -> Result<Vec<String>, Error> {
    let known = settings(provider);
    if known.is_empty() {
        return Err(Error {
            code: "engine_settings_unsupported",
            message: "This engine has no adjustable launch settings.".into(),
        });
    }
    let mut output = args.to_vec();
    let mut overrides: Option<(&'static str, Map<String, Value>)> = None;
    for (key, value) in patch {
        let setting = known
            .iter()
            .find(|setting| setting.key == key)
            .ok_or_else(|| invalid(format!("This engine has no setting named {key}.")))?;
        let range = |min: u64, max: u64| {
            invalid(format!(
                "{} must be a whole number from {min} to {max}, or empty for the default.",
                setting.label
            ))
        };
        let written: Option<Vec<String>> = match (setting.kind, value) {
            (Kind::Generation { field, .. }, Value::Null) => {
                let (_, fields) =
                    overrides.get_or_insert_with(|| (setting.flag, generation(args, setting.flag)));
                fields.remove(field);
                continue;
            }
            (
                Kind::Generation {
                    field,
                    min,
                    max,
                    whole,
                },
                value,
            ) => {
                let number = value
                    .as_f64()
                    .filter(|number| {
                        number.is_finite()
                            && (min..=max).contains(number)
                            && (!whole || number.fract() == 0.0)
                    })
                    .ok_or_else(|| {
                        invalid(format!(
                            "{} must be a number from {min} to {max}, or empty for the default.",
                            setting.label
                        ))
                    })?;
                let (_, fields) =
                    overrides.get_or_insert_with(|| (setting.flag, generation(args, setting.flag)));
                fields.insert(
                    field.to_owned(),
                    if whole {
                        json!(number as i64)
                    } else {
                        json!(number)
                    },
                );
                continue;
            }
            (_, Value::Null) => None,
            (Kind::Count { min, max } | Kind::Bytes { min, max }, value) => {
                let number = value
                    .as_u64()
                    .filter(|number| (min..=max).contains(number))
                    .ok_or_else(|| range(min, max))?;
                Some(vec![setting.flag.to_owned(), number.to_string()])
            }
            (Kind::Mebibytes { min, max }, value) => {
                let number = value
                    .as_u64()
                    .filter(|number| (min..=max).contains(number))
                    .ok_or_else(|| range(min, max))?;
                Some(vec![
                    setting.flag.to_owned(),
                    format!("{}MiB", number >> 20),
                ])
            }
            (Kind::Choice(choices), Value::String(text)) if choices.contains(&text.as_str()) => {
                Some(vec![setting.flag.to_owned(), text.clone()])
            }
            (Kind::Choice(choices), _) => {
                return Err(invalid(format!(
                    "{} must be one of {}.",
                    setting.label,
                    choices.join(", ")
                )));
            }
            (Kind::Switch { off }, Value::Bool(on)) => Some(match (on, off) {
                (true, _) => vec![setting.flag.to_owned()],
                (false, Some(off)) => vec![off.to_owned()],
                (false, None) => Vec::new(),
            }),
            (Kind::Disable, Value::Bool(on)) => Some(if *on {
                Vec::new()
            } else {
                vec![setting.flag.to_owned()]
            }),
            (Kind::Switch { .. } | Kind::Disable, _) => {
                return Err(invalid(format!(
                    "{} must be on, off or empty for the default.",
                    setting.label
                )));
            }
        };
        output = remove(output, setting.flag, arity(setting));
        if let Kind::Switch { off: Some(off) } = setting.kind {
            output = remove(output, off, 0);
        }
        output.extend(written.unwrap_or_default());
    }
    if let Some((flag, fields)) = overrides {
        output = remove(output, flag, 1);
        if !fields.is_empty() {
            output.push(flag.to_owned());
            output.push(Value::Object(fields).to_string());
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    fn patch(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    const BASE: &[&str] = &[
        "-I",
        "-B",
        "-m",
        "vllm.entrypoints.cli.main",
        "serve",
        "{model}",
        "--port",
        "{port}",
        "--max-model-len",
        "32768",
        "--kv-cache-memory-bytes",
        "4294967296",
        "--max-num-seqs",
        "4",
        "--enforce-eager",
    ];

    #[test]
    fn vllm_settings_read_from_the_launch_arguments() {
        let view = values(Provider::Vllm, &args(BASE));
        assert_eq!(view["context_tokens"], 32768);
        assert_eq!(view["kv_cache_bytes"], 4294967296u64);
        assert_eq!(view["parallel_slots"], 4);
        assert_eq!(view["eager"], true);
        assert_eq!(view["prefix_caching"], Value::Null);
        assert_eq!(view["temperature"], Value::Null);
        let vllm = schema(Provider::Vllm);
        assert_eq!(vllm["groups"][0]["id"], "context");
        assert!(
            vllm["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field["key"] == "kv_cache_type" && field["kind"] == "choice")
        );
        assert_eq!(schema(Provider::Kokoros)["fields"], json!([]));
    }

    #[test]
    fn a_patch_rewrites_flags_and_keeps_a_valid_vllm_template() {
        let next = apply(
            Provider::Vllm,
            &args(BASE),
            &patch(
                json!({"context_tokens": 65536, "kv_cache_type": "fp8", "prefix_caching": false,
                "eager": false, "temperature": 0.6, "top_k": 20, "parallel_slots": null}),
            ),
        )
        .unwrap();
        crate::vllm::validate(&next).unwrap();
        let view = values(Provider::Vllm, &next);
        assert_eq!(view["context_tokens"], 65536);
        assert_eq!(view["kv_cache_type"], "fp8");
        assert_eq!(view["prefix_caching"], false);
        assert_eq!(view["eager"], Value::Null);
        assert_eq!(view["parallel_slots"], Value::Null);
        assert_eq!(view["temperature"], 0.6);
        assert_eq!(view["top_k"], 20);
        let again = apply(
            Provider::Vllm,
            &next,
            &patch(json!({"temperature": null, "top_k": null, "prefix_caching": true})),
        )
        .unwrap();
        crate::vllm::validate(&again).unwrap();
        assert!(!again.iter().any(|arg| arg == VLLM_GENERATION));
        assert!(again.iter().any(|arg| arg == "--enable-prefix-caching"));
        assert!(!again.iter().any(|arg| arg == "--no-enable-prefix-caching"));
    }

    #[test]
    fn llama_prompt_cache_settings_replace_any_spelling_of_their_flag() {
        let base = args(&[
            "--port",
            "{port}",
            "-m",
            "{model}",
            "-cram",
            "2048",
            "--swa-full",
        ]);
        let view = values(Provider::LlamaCpp, &base);
        assert_eq!(view["cache_ram_mib"], 2048);
        assert_eq!(view["cache_reuse"], Value::Null);
        let next = apply(
            Provider::LlamaCpp,
            &base,
            &patch(json!({"cache_ram_mib": 0, "cache_reuse": 256})),
        )
        .unwrap();
        assert_eq!(
            next,
            args(&[
                "--port",
                "{port}",
                "-m",
                "{model}",
                "--swa-full",
                "--cache-ram",
                "0",
                "--cache-reuse",
                "256"
            ])
        );
        assert!(manages(Provider::LlamaCpp, "-ctxcp"));
        assert!(manages(Provider::LlamaCpp, "--cache-reuse=64"));
        assert!(!manages(Provider::LlamaCpp, "--swa-full"));
        assert!(manages(Provider::Vllm, "--no-enable-prefix-caching"));
    }

    #[test]
    fn speech_and_ds4_settings_use_their_engine_flags() {
        let whisper = args(&["--port", "{port}", "-m", "{model}", "-t", "4", "-nfa"]);
        let view = values(Provider::WhisperCpp, &whisper);
        assert_eq!(view["threads"], 4);
        assert_eq!(view["flash_attention"], false);
        let next = apply(
            Provider::WhisperCpp,
            &whisper,
            &patch(json!({"flash_attention": true, "beam_size": 5, "threads": null})),
        )
        .unwrap();
        assert_eq!(
            next,
            args(&[
                "--port",
                "{port}",
                "-m",
                "{model}",
                "--beam-size",
                "5",
                "--flash-attn"
            ])
        );
        let parakeet = apply(
            Provider::Parakeet,
            &args(&["--port", "{port}"]),
            &patch(json!({"parallel_slots": 2})),
        )
        .unwrap();
        assert_eq!(parakeet, args(&["--port", "{port}", "--concurrency", "2"]));
        assert_eq!(
            values(Provider::Ds4, &args(&["-c", "65536"]))["context_tokens"],
            65536
        );
        assert!(manages(Provider::WhisperCpp, "-nfa"));
    }

    #[test]
    fn out_of_range_unknown_and_unsupported_settings_are_refused() {
        let base = args(BASE);
        for bad in [
            json!({"context_tokens": 0}),
            json!({"kv_cache_type": "q4_0"}),
            json!({"prefix_caching": "yes"}),
            json!({"top_p": 1.5}),
            json!({"top_k": 2.5}),
            json!({"threads": 4}),
        ] {
            assert_eq!(
                apply(Provider::Vllm, &base, &patch(bad)).unwrap_err().code,
                "invalid_engine_settings"
            );
        }
        assert_eq!(
            apply(Provider::Kokoros, &base, &patch(json!({"threads": 4})))
                .unwrap_err()
                .code,
            "engine_settings_unsupported"
        );
        assert_eq!(byte_count("4GiB"), Some(4 << 30));
        assert_eq!(byte_count("4G"), Some(4_000_000_000));
        assert_eq!(byte_count("4x"), None);
    }

    #[test]
    fn mistralrs_settings_write_its_flags_and_byte_units() {
        let base = args(&[
            "serve",
            "--quantized-file",
            "{model}",
            "--host",
            "127.0.0.1",
            "--port",
            "{port}",
            "--max-model-len",
            "8192",
            "--kv-cache",
            "1GiB",
        ]);
        let view = values(Provider::MistralRs, &base);
        assert_eq!(view["context_tokens"], 8192);
        assert_eq!(view["kv_cache_bytes"], 1u64 << 30);
        assert_eq!(view["paged_attention"], Value::Null);
        let next = apply(
            Provider::MistralRs,
            &base,
            &patch(
                json!({"kv_cache_bytes": 1610612736u64, "paged_attention": "on",
                "prefix_cache_count": 0, "context_tokens": 16384}),
            ),
        )
        .unwrap();
        assert!(
            next.windows(2)
                .any(|pair| pair == ["--kv-cache", "1536MiB"])
        );
        assert!(next.windows(2).any(|pair| pair == ["--paged-attn", "on"]));
        assert!(
            next.windows(2)
                .any(|pair| pair == ["--prefix-cache-n", "0"])
        );
        assert!(crate::runtime_arguments::validate(Provider::MistralRs, &next).is_ok());
        assert!(
            apply(
                Provider::MistralRs,
                &base,
                &patch(json!({"kv_cache_type": "fp8"}))
            )
            .is_err()
        );
    }
}
