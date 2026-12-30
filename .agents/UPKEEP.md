Also review each pinned package that `cargo update --dry-run` and `bun outdated` (in `juiced/rewrite/ui`) report, and what `cargo audit` and `bun audit` flag.

| Item | Path | Version | Checked | Check for new | Note |
| --- | --- | --- | --- | --- | --- |
| Python engine pins | juiced/rewrite/service/src/engines/catalog/llm.rs | vLLM 0.34.0, SGLang 1.0.0, ExLlamaV3 1.7.0 | 2026-12-29 | juiced-engines.yml lists newer ones under Not updated | behind: vLLM 0.36.0 and SGLang 1.0.1 do not resolve for CUDA 13.0; ExLlamaV3 1.7.6 locks but is not tried on a GPU |
| Strata and vLLM ROCm pins | juiced/rewrite/service/src/engines/catalog/llm.rs | Strata 0.1.97 (mirror tag strata-v0.2.45), vLLM ROCm 0.34.1.dev0 | 2026-12-30 | juiced-engines.yml lists newer Strata builds; AMD's vllm tarball index | Strata waits for a person to test it on an NVIDIA card |
| Recipe speed settings | juiced/rewrite/service/src/model_recipes.json | measured on b12870 (Inkling, ROCm), b13032 (Qwen4), b13741 (Glimmer; Inkling, Vulkan), an unrecorded build (Qwen3-Coder-Next) | 2026-12-29 | compare each `build` with the llama.cpp pin; remeasure on mage when a release changes drafting or the backend | Inkling on ROCm is the oldest |
| Recipe values from model cards | juiced/rewrite/service/src/model_recipes.json | Qwen3.5, 3.6, 3.8 and Qwen4 cards; Cohere Transcribe 2 Nano card | 2026-12-29 | the `source` links | all Qwen cards give the same values without thinking |
| Held Rust packages | juiced/rewrite/service/Cargo.toml | reqwest 0.12, sha1 and sha2 0.10 | 2026-12-30 | `cargo update --dry-run --verbose` | newer majors need code changes; `quick-xml` is flagged only through the optional `cpu-profile` feature |
