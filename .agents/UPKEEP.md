Also review each pinned package that `cargo update --dry-run` and `bun outdated` (in `juiced/rewrite/ui`) report, and what `cargo audit` and `bun audit` flag.

| Item | Path | Version | Checked | Check for new | Note |
| --- | --- | --- | --- | --- | --- |
| Python engine pins | juiced/rewrite/service/src/engines/catalog/llm.rs | vLLM 0.34.0, SGLang 1.0.0, ExLlamaV3 1.7.0 | 2026-12-29 | juiced-engines.yml lists newer ones under Not updated | behind: vLLM 0.36.0 and SGLang 1.0.1 do not resolve for CUDA 13.0; ExLlamaV3 1.7.6 locks but is not tried on a GPU |
| Strata and vLLM ROCm pins | juiced/rewrite/service/src/engines/catalog/llm.rs | Strata v0.2.25, vLLM ROCm 0.34.1.dev0 | 2026-12-29 | Niko1221/Strata releases; AMD's vllm tarball index | behind: Strata v0.2.45; juiced-engines.yml does not move these two |
| ik_llama.cpp catalog pin | juiced/rewrite/service/src/engines/catalog/llm.rs | ikawrakow GHCR images | 2026-12-28 | Nulifyer/engine-builds releases | juiced-engines.yml follows the images; our mirror has ik_llama.cpp-b5576 per GPU target, the move is in work/engine-refresh.md |
