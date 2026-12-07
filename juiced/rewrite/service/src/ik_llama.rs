//! ik_llama.cpp: a llama.cpp fork whose `llama-server` keeps llama.cpp's HTTP API and most
//! of its flags, drops some of the newer ones and adds its own CPU, MoE and MLA options.

/// Flags llama.cpp accepts that ik_llama.cpp's argument parser does not.
const UNSUPPORTED: &[&str] = &[
    "--backend-sampling",
    "--cache-idle-slots",
    "--cache-prompt",
    "--cache-reuse",
    "--checkpoint-min-step",
    "--cors-headers",
    "--cors-methods",
    "--cors-origins",
    "--cpu-mask-batch",
    "--cpu-range-batch",
    "--cpu-strict",
    "--cpu-strict-batch",
    "--fit-ctx",
    "--fit-target",
    "--kv-offload",
    "--kv-unified",
    "--kv-unified-per-slot",
    "--lazy-mode",
    "--load-mode",
    "--log-colors",
    "--log-jsonl",
    "--log-prefix",
    "--log-timestamps",
    "--log-verbose",
    "--log-verbosity",
    "--mtmd-batch-max-tokens",
    "--n-cpu-ffn",
    "--no-cache-idle-slots",
    "--no-cache-prompt",
    "--no-host",
    "--no-jinja",
    "--no-kv-unified",
    "--no-log-jsonl",
    "--no-log-prefix",
    "--no-log-timestamps",
    "--no-mmproj",
    "--no-mmproj-auto",
    "--no-op-offload",
    "--no-perf",
    "--no-reasoning-preserve",
    "--no-repack",
    "--no-skip-chat-parsing",
    "--no-ui",
    "--no-webui",
    "--offline",
    "--op-offload",
    "--perf",
    "--poll",
    "--poll-batch",
    "--prefill-assistant",
    "--prio",
    "--prio-batch",
    "--props",
    "--reasoning-preserve",
    "--repack",
    "--rerank",
    "--reranking",
    "--sampler-seq",
    "--slots",
    "--spec-draft-n-max",
    "--spec-draft-n-min",
    "--spec-ngram-map-k-min-hits",
    "--spec-ngram-map-k-size-m",
    "--spec-ngram-map-k-size-n",
    "--spec-ngram-map-k4v-min-hits",
    "--spec-ngram-map-k4v-size-m",
    "--spec-ngram-map-k4v-size-n",
    "--spec-ngram-mod-n-match",
    "--spec-ngram-mod-n-max",
    "--spec-ngram-mod-n-min",
    "--spec-ngram-simple-min-hits",
    "--spec-ngram-simple-size-m",
    "--spec-ngram-simple-size-n",
    "--sse-ping-interval",
    "--swa-checkpoints",
    "--swa-full",
    "--tags",
    "--temperature",
    "--top-nsigma",
    "--typical-p",
    "--warmup",
    "-C",
    "-Cb",
    "-Cr",
    "-Crb",
    "-bs",
    "-cms",
    "-ctxcp",
    "-fit",
    "-fitc",
    "-fitt",
    "-kvo",
    "-kvu",
    "-lm",
    "-lv",
    "-lzm",
    "-ncffn",
    "-no-kvu",
    "-nr",
];

const SWITCHES: &[&str] = &[
    "-rtr",
    "--run-time-repack",
    "-no-fmoe",
    "--no-fused-moe",
    "-no-fug",
    "--no-fused-up-gate",
    "-no-mmad",
    "--no-fused-mul-multiadd",
    "-gr",
    "--graph-reuse",
    "-no-gr",
    "--no-graph-reuse",
    "-mqkv",
    "--merge-qkv",
    "-muge",
    "--merge-up-gate-experts",
    "-khad",
    "--k-cache-hadamard",
    "-vhad",
    "--v-cache-hadamard",
    "-smf16",
    "--split-mode-f16",
    "-smf32",
    "--split-mode-f32",
    "-smgs",
    "--split-mode-graph-scheduling",
    "-sas",
    "--scheduler-async",
    "-thp",
    "--transparent-huge-pages",
    "-dexp",
    "--defer-experts",
    "-prexp",
    "--prefetch-experts",
    "--fit",
    "-no-fa",
    "--no-flash-attn",
];

/// `--context-shift` takes `auto|on|off` here, where llama.cpp has a switch.
const VALUES: &[&str] = &[
    "-mla",
    "--mla-use",
    "-amb",
    "--attention-max-batch",
    "-ser",
    "--smart-expert-reduction",
    "-grt",
    "--graph-reduce-type",
    "-mea",
    "--max-extra-alloc",
    "-prexp-t",
    "--prefetch-experts-threads",
    "--fit-margin",
    "-wgt",
    "--worst-graph-tokens",
    "--moe-cache-policy",
    "--moe-cache-cpu-share",
    "-cram-n-min",
    "--cache-ram-n-min",
    "-crs",
    "--cache-ram-similarity",
    "-ctx-ckpt",
    "-ctx-ckpt-i",
    "--ctx-checkpoints-interval",
    "-ctx-ckpt-t",
    "--ctx-checkpoints-tolerance",
    "--context-shift",
];

/// Moves a llama.cpp GGUF registration onto ik_llama.cpp. Its server lists slots without
/// `--slots`, which it does not accept.
pub fn registration(registration: &mut serde_json::Value) {
    let profile = &mut registration["execution_profile"];
    profile["adapter"] = serde_json::json!(crate::config::Provider::IkLlamaCpp);
    profile["implementation_id"] =
        serde_json::json!(crate::config::Provider::IkLlamaCpp.implementation_id());
    if let Some(args) = profile["args"].as_array_mut() {
        args.retain(|argument| argument != "--slots");
    }
}

/// llama.cpp's defaults for a model family or recipe that this server also reads. Drafting
/// with an MTP head is named differently here, so it is left to the operator.
pub fn accepts_default(entry: &crate::engines::memory::DefaultEntry) -> bool {
    arity(&entry.flag).is_some() && entry.flag != "--spec-type"
}

pub fn arity(flag: &str) -> Option<u8> {
    if UNSUPPORTED.contains(&flag) {
        None
    } else if SWITCHES.contains(&flag) {
        Some(0)
    } else if VALUES.contains(&flag) {
        Some(1)
    } else {
        crate::runtime_arguments::llama_arity(flag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_own_flags_are_accepted_and_llama_flags_it_lacks_are_not() {
        assert_eq!(arity("-rtr"), Some(0));
        assert_eq!(arity("-mla"), Some(1));
        assert_eq!(arity("--context-shift"), Some(1));
        assert_eq!(arity("--fit"), Some(0));
        assert_eq!(arity("-ngl"), Some(1));
        assert_eq!(arity("--cache-ram"), Some(1));
        for flag in [
            "--slots",
            "--no-webui",
            "--cache-reuse",
            "--swa-full",
            "-fit",
        ] {
            assert_eq!(arity(flag), None, "{flag}");
        }
    }
}
