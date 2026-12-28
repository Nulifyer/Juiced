Also review each pinned package that `cargo update --dry-run` and `bun outdated` (in `juiced/rewrite/ui`) report, and what `cargo audit` and `bun audit` flag.

| Item | Path | Version | Checked | Check for new | Note |
| --- | --- | --- | --- | --- | --- |
| llama.cpp catalog pin | juiced/rewrite/service/src/engines/catalog/llm.rs | b13729 | 2026-12-28 | index.json in Nulifyer/engine-builds | current; Cohere Transcribe 2 needs b13172 or newer |
| ik_llama.cpp catalog pin | juiced/rewrite/service/src/engines/catalog/llm.rs | ikawrakow GHCR images | 2026-12-28 | Nulifyer/engine-builds releases | behind: ik_llama.cpp-b5576 in our mirror; the move is in work/engine-refresh.md |
