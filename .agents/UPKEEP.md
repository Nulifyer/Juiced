Also review each pinned package that `cargo update --dry-run` and `bun outdated` (in `juiced/rewrite/ui`) report, and what `cargo audit` and `bun audit` flag.

| Item | Path | Version | Checked | Check for new | Note |
| --- | --- | --- | --- | --- | --- |
| Python engine, Strata, FUTO and hybrid pins | juiced/rewrite/service/src/engines/catalog/llm.rs | vLLM 0.34.0, SGLang 1.0.0, ExLlamaV3 1.7.0, Strata v0.2.25, FUTO 2026.11.12, hybrid v0.3.2 | 2026-12-29 | PyPI and each GitHub repository | not covered by juiced-engines.yml, which moves every engine-builds pin; newer versions were not checked |
| ik_llama.cpp catalog pin | juiced/rewrite/service/src/engines/catalog/llm.rs | ikawrakow GHCR images | 2026-12-28 | Nulifyer/engine-builds releases | behind: ik_llama.cpp-b5576 in our mirror; the move is in work/engine-refresh.md |
