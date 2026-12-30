# Lemonade changes since the fork

Survey of `lemonade-sdk/lemonade` from `05d32f01` (2026-10-20, the last shared commit) to `c033556d` (2026-12-28), 298 commits, read on 2026-12-30. Source reading only; nothing was reproduced. Paths are under `juiced/rewrite/service/src/`. Items 1 to 5 were chosen on 2026-12-30 and are done; 6 to 9 were not chosen. ik_llama.cpp has no origin setting, so item 5 covers llama.cpp only.

1. Streamed `/v1/messages` never reports input tokens: `message_delta` sends only `output_tokens` (`protocols.rs`; upstream PR #4613). Small.
2. Anthropic streams send no `ping`, so a long prompt or tool call is silent and clients can time out (upstream #4457, #4334). Small.
3. Earlier thinking is dropped from Anthropic and Ollama requests, although the Qwen3.5 recipes set `preserve_thinking` (upstream #4334). Small to medium; longer prompts.
4. Ollama `/api/generate` ignores `system` and `images` and never applies the chat template (upstream #4306, #4163). Medium; changes output for existing callers.
5. llama-server answers any web page on its loopback port, without a key and with CORS `*` (upstream issue #4600). Pass `--cors-origins localhost`, or a key per launch. Direct installs and host networking only.
6. `measured_memory_bytes` is always null; upstream reads process, GTT, VRAM and NPU use (#4458, #4539). Medium, display only.
7. The largest-context advice may be too high for Inkling, whose compute buffer grows with context (upstream issue #4269). Small to medium.
8. FastFlowLM 1.0.18 refuses a context above the model's maximum (upstream PR #4615); Juiced passes any value through (`flm.rs`). Small.
9. Video generation through sd.cpp or TheNoise (upstream #3506, #4255). Large; only if wanted.

Rejected: llama.cpp HRX and Loom on gfx1150 (no speed figures, GPU faults), container-only engines, OGA, cloud, router, Windows and macOS work, and curated models.
