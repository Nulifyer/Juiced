# Decisions

## Binding decisions
- 2026-11-09-no-weight-production: Juiced finds existing quants and never converts, quantizes or repacks weights; user direction. Evidence: juiced/PLATFORM-PLAN.md.
- 2026-12-06-models-not-agents: Juiced covers running models; agent, tool and MCP growth belongs to a separate future product. Evidence: user, 2026-12-06.
- 2026-12-07-one-engine-mirror: `Nulifyer/engine-builds` builds or copies every engine and publishes one index (rejected: a repository per engine). Evidence: github.com/Nulifyer/engine-builds.
- 2026-12-07-no-ryzen-ai-oga: Ryzen AI OGA is dropped. Evidence: user, 2026-12-07.
- 2026-12-10-no-model-suggestions: Discover browses the live catalog and names no recommended models, because suggestions date. Evidence: user, 2026-12-10.
- 2026-12-10-evidence-over-filenames: File roles come from headers and repository layout before names, and each launch setting carries its source. Evidence: service/src/library/resolve.rs.
- 2026-12-11-release-from-main: Work, tags and releases happen on `main`. Evidence: e7cb6949.
- 2026-12-11-fable-ui-review: Fable reviews moderate or larger UI changes before release; small UI fixes skip it. Evidence: user, 2026-12-11.
- 2026-12-12-kld-for-quants: Compare post-training quants by KL divergence from a near-lossless reference, not by perplexity, which ranked Qwen4 quants wrongly. Evidence: mage benchmarks, 2026-12-12. Revisit when: a quant is trained (QAT or QAD), since KLD does not measure its task quality.
- 2026-12-28-nano-on-llama-cpp: Speech to text on mage and Home Assistant is Cohere Transcribe 2 Nano through llama.cpp (rejected: transcribe.cpp, which has no HTTP server; whisper-large-v3-turbo, slower and no more accurate on English). Evidence: user, 2026-12-28; archive/cohere-transcribe-nano.md.
- 2026-12-29-subprocess-engines: Engines stay subprocesses, not Docker-managed containers (rejected: mounting the Docker socket). Evidence: user, 2026-12-29; .agents/work/container-runtimes/exploration.md. Revisit when: a wanted engine ships only as an image.
- 2026-12-29-automatic-engine-releases: GitHub releases Juiced when newer engine builds exist and the tests pass; minor when an engine's major or minor version changed, else patch. Evidence: user, 2026-12-29; .github/workflows/juiced-engines.yml.
- 2026-12-29-engines-update-with-juiced: Installed engines update only by updating Juiced, which then installs its pinned builds and moves the models (rejected: fetching newer upstream engines inside Juiced). Python engines wait for the operator, and their pins for a GPU test. Evidence: user, 2026-12-29; service/src/supervisor/engine_updates.rs.
- 2026-12-29-drop-npu-rocm-hybrid: Juiced no longer offers our llama.cpp NPU and ROCm build; imported settings run on ROCm, and FastFlowLM stays the NPU engine. Evidence: user, 2026-12-29.
- 2026-12-29-nearest-thinking-level: A `reasoning_effort` the loaded model lacks becomes its nearest level with a warning, and Anthropic and Ollama levels reach the model, so clients need no per-model setup (rejected: passing levels through unchanged, which made Qwen4 refuse `medium`). Evidence: user, 2026-12-29; `docs/api/openai.md`. Revisit when: llama-server maps levels itself.
- 2026-12-29-linux-only: Juiced runs on Linux, directly or in its container; Windows and macOS are not built, tested or supported (rejected: fixing the 26 and 18 service tests that failed there). Replaces the native Windows and macOS packaging in the platform and rewrite plans. Evidence: user, 2026-12-29.
- 2026-12-29-recipes-by-evidence: Measured speed settings apply only on the backend they were measured on; publisher and community values are labelled as such; per-request samplers apply only to requests that set none. Evidence: user accepted D1, D3, D5, D7 and D8, 2026-12-29; service/src/model_recipes.json.
- 2026-12-29-mage-keeps-qwen4: mage's main model stays Qwen4-35B-A3B UD-Q5_K_XL (rejected: Inkling 2 Mini, level on time at low effort and slower on routine tasks). Evidence: user, 2026-12-29; archive/inkling-2-mini.md. Revisit when: llama.cpp #35361 speeds up AMD.
- 2026-12-30-prune-engine-builds: `Nulifyer/engine-builds` keeps the newest five releases per engine and every build a Juiced release installs; its Daily workflow deletes the rest. Evidence: user, 2026-12-30; engine-builds scripts/prune.sh.
- 2026-12-30-alias-thinking-level: An alias may hold one thinking level, which replaces whatever the client asks for, so a client that cannot set a level still gets it. Evidence: user, 2026-12-30; cc6b8aff.
- 2026-12-31-one-thinking-list: Juiced publishes one list of thinking choices per model, with the request fields for each. Levels come from the engine, then its last saved answer for the same chat template, then a template check that refuses every other level; otherwise they are unknown until the first load (rejected: rendering chat templates inside `lemond`, which would run untrusted templates and still miss the lists llama.cpp hard-codes; guessing levels). Evidence: user, 2026-12-31; service/src/supervisor/thinking_levels.rs.

## Open decisions
None.

## Superseded decisions
- 2026-12-07-futo-only-mirror: One mirror repository per engine; replaced by 2026-12-07-one-engine-mirror.
- 2026-12-07-engines-from-upstream: Engines update at runtime from upstream, with the catalog pin as the tested fallback; replaced by 2026-12-29-engines-update-with-juiced.
