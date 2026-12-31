# Engine refresh and new engines

Status: active
Owner: nulifyer
Repository: juiced/rewrite
Base: main at ae5cc5ee (v0.11.54)
Project: [plan phase 2](../PLAN.md), [catalog design](../../juiced/rewrite/catalog-design/DESIGN.md)
Request source: user, 2026-12-06: "Update them all to latest and [add] the missing ones you found"; 2026-12-07: "I wanted juiced to have its own means of updating from the upstream at runtime". Standing authorization: "You may update and release juiced as needed for engine and backend updates".

## Goal
Every engine is current, installs and updates at runtime, and is managed the same way in the console, with one settings vocabulary covering context, KV cache and prompt caching across engines.

## Acceptance checks
- [x] Each catalog pin is the latest upstream release or has a recorded reason ([upkeep](../UPKEEP.md)).
- [ ] Each new engine has a catalog entry, launch contract, tests and docs, and a smoke test where hardware allows.
- [x] The console installs, cancels, removes and assigns every engine the same way; updates come with Juiced.
- [x] New engines released: mistral.rs, ExLlamaV3, ik_llama.cpp, SGLang, Strata (v0.11.35).

## Scope
In: engine catalog, launch and supervisor code for engines, `Nulifyer/engine-builds`, docs, tests, releases.
Out: Apple, Intel and NVIDIA-datacenter engines, llama.cpp wrappers, Ryzen AI OGA.

## Current state
Phase: every engine installs from its release or our mirror; models larger than the GPU split on llama.cpp, ik_llama.cpp, mistral.rs and KTransformers.
Plan: none beyond the next action.
Dependencies: none
Integration: work lands on main; releases through `v*` tags and stack 83.
Next action: none waiting; take the next open row in Findings when the user asks.

## Decisions
| Decision | Reason | Evidence |
| --- | --- | --- |
| Pins first, new engines after, separate releases | Pin bumps are low risk and unblock Qwen4 on CUDA and other AMD GPUs | user request; staleness table in conversation 2026-12-06 |
| Engines update from their upstream projects at runtime; no bundle import, no Juiced-hosted engine builds | User 2026-12-07 | upstream.rs, supervisor/engine_updates.rs, docs/guide/runtimes.md "Update an engine" |
| Catalog pin is the tested fallback; a newer upstream release with the same asset shape (binary) or package (PyPI / GitHub wheel, lock compiled with hashes at install) is offered beside it; updates install side by side and move models; automatic choice takes the newest install | Rollback without a Juiced release | rust-tests engines.rs upstream_updates_install_beside_the_tested_build_and_take_its_models |
| A prerelease counts only when no stable release shares its asset series | ggml-org marks every b-tag prerelease but has a stable v1.1.1 | upstream.rs prereleases_count_only_in_a_series_without_stable_releases; live 2026-12-07: llama.cpp cpu/vulkan offered b13043 |
| One repo, Nulifyer/engine-builds, mirrors every engine: `engines/<name>.json` says build (scripts/build-cmake.sh per CPU/Vulkan/CUDA sm/ROCm target, libraries bundled, rpath $ORIGIN) and/or copy (upstream assets unmodified, digest-checked); releases tagged `<engine>-<upstream tag>`; Daily workflow builds each engine's newest release; index.json on the `index` branch lists the newest 5 per engine in GitHub's listing shape | User 2026-12-07: "would it be better to just one nulifyer/engine-builds repo?" and "I want all the target engines in there, even if they are raw binaries … I can worry about licencing myself" | github.com/Nulifyer/engine-builds; upstream.rs engine_builds_releases_are_followed_through_its_index_per_engine |
| engine-builds copies an upstream asset only from the exact release unless the config sets copy_from_earlier (Strata) | parakeet v0.6.0 has no assets; copying v0.5.0 files under a v0.6.0 tag would mislabel them | scripts/copy-assets.sh EARLIER |
| Copy engines whose files are identical move to engine-builds in the catalog (same assets and digests, new repository and `<engine>-<tag>` tag) | One index for update checks; mirrored files survive upstream deletions | digests in index.json match catalog pins (checked 2026-12-07) |
| QEngine stays out for now | User 2026-12-30: only kdesk could use it; look again if Juiced serves from an NVIDIA machine | QEngine row in Findings |
| Discover's engine filter is driven by per-file `engines` (format, task, GGUF architecture) | User 2026-12-07: search must show only models a chosen backend runs | library.rs runs_on; tests an_engine_search_lists_only_files_that_engine_runs |
| TabbyAPI source from GitHub's archive of the pinned commit; engine-tabbyapi workflow job removed | No Juiced-hosted engine artifacts; archive bytes stable across downloads | catalog/llm.rs TABBYAPI |
| vLLM ROCm "latest" means AMD's device-all nightly bundle, as Lemonade pins | lemonade-sdk/vllm-rocm stopped at 0.25.2.dev (Aug) | lemonade backend_versions.json `vllm.rocm` |
| Juiced computes the KTransformers split again at each launch | The engine has no automatic value, and free memory changes | user question, 2026-12-30; `ktransformers::refit` |
| Add KTransformers | The user wants it if popular models run on it, and DeepSeek V4 Flash, GLM 5.3 Flash and Qwen3 Coder Next do | user, 2026-12-30 |

## Findings
| Finding | Evidence | Status |
| --- | --- | --- |
| Console gaps G6 to G9 | f0fb4d9e, v0.14.0, fcbed232 | closed |
| Extra arguments are editable only for llama.cpp models | v0.11.42 notes | open; rollback builds are now removable (f0fb4d9e) |
| `POST /juiced/engines/switch` is synchronous, about 62 s per busy model | v0.11.44 notes | open; setting a model to Hot now loads it (f0fb4d9e) |
| ROCm: some sd.cpp and whisper.cpp targets resolve but report `backend_unavailable`; gfx1103 and gfx1033/1035/1036 have no build though `family_matches` still marks gfx1103 available | hardware/backends.rs, 2026-12-11 review | open |
| Strata refused every download that carried a vision projector, so the documented path failed; mistral.rs had the same fault | kdesk, 2026-12-30, Unsloth Q2_K_XL through Juiced | fixed in v0.18.0 |
| Strata 0.1.97 works on an RTX 5080: load 48 s, about 200 tokens/s, 19,505-token prompt in 33 s and 2.5 s when repeated, tools, streaming, cancel and unload | same run | verified; upstream v0.2.46 keeps this CUDA engine |
| TheNoise never worked: three size limits, a dropped `python3` link, an identity check that expected the launcher script, and a JSON reply it no longer sends | mage, 2026-12-30: a trial container built from the fix made a 512x512 image in 33 s, then 4 s | fixed in v0.18.1 |
| TheRock 10.x needs `.kpack` device code bundled beside rocBLAS and rocSOLVER | engine-builds build script | fixed in engine-builds |
| KTransformers 0.7.3 needs NVIDIA plus 56 to 306 GiB of RAM for its popular models; Qwen4 there needs `--trust-remote-code`, which Juiced refuses | upstream tutorials, 2026-12-30 | closed |
| KTransformers gave fluent answers with small mistakes (one bracket too many), because Qwen3 MoE, Qwen3-Next and MiniMax M2 classes miss `rope_theta` under Transformers 5 and use 10000. SGLang 1.0.0 has the same fault for Qwen3-Next only, read in its source and not run | [reference check](engine-refresh/reference_check.py): the checkpoint in plain PyTorch was right; after the fix the engine picked the same token in 357 of 360, 71 of 73, 123 of 127 and 200 of 200 cases, all misses near ties | fixed by `sglang::bind_rope_theta` |
| Its lock from PyPI alone lacks a CUDA toolkit: without `CUDA_HOME` the expert split never attaches, and without `curand.h` the first sampled reply kills the engine | kdesk, 2026-12-30 | fixed in the lock |
| KTransformers through Juiced on an RTX 5080 with 8 cores: 35 of 128 experts on the GPU, first load 13 min, later loads 3 min, 5 to 20 tokens/s on a busy machine, a 4,989-token prompt in about 80 s | same run, `Qwen/Qwen3-30B-A3B-GPTQ-Int4` | verified; only this class and format were run |
| QEngine 2.7.3 against llama.cpp (`server-cuda` of 2026-12-30, UD-IQ4_XS, MTP depth 2, ubatch 2048), Qwen4-35B-A3B on an RTX 5080 with other jobs running, prompt to finished answer: a 400-word story 10 s against 21 s, a 1,200-token file edit 13 s against 36 s, a question on 13,600 tokens 3.6 s against 9.7 s, ten coding tasks 31 s against 48 s, ten thinking problems 249 s against 317 s. Right answers: coding 9 of 10 against 10 of 10, the rest equal | kdesk, alternating runs, two each. In one calm run llama.cpp finished the thinking problems in 183 s, faster than any QEngine run | done; QEngine needs its own weight files, an RTX 3000 to 5000 card and covers nine models, and is two months old with near-daily releases |
| Who plans GPU memory: llama.cpp (Juiced asks `llama-fit-params` for every GPU model), ik_llama.cpp (`--fit`), mistral.rs, Strata, sd.cpp and TheNoise split by themselves; SGLang (`--enable-paged-experts`) can but it is off; KTransformers and ExLlamaV3 need numbers | source review, 2026-12-30 | settled |
| Larger than an RTX 5080 (13.9 GB free), 32K context, other jobs running, one run each: Qwen3-14B Q8 writes 6.2 tok/s on llama.cpp (25 of 41 layers), 6.7 on ik_llama.cpp, 3.5 on mistral.rs (it places only 14 of 40 layers); Qwen3-30B-A3B Q4_K_M writes 27 on llama.cpp and 52 on ik_llama.cpp. Before, ik ran out of GPU memory on the 14B, and mistral.rs refuses such a start (read in its source) | kdesk through the Juiced container | done |
| For a dense split, ubatch 512 with 34 layers on the GPU writes 12.5 tok/s against 7.8 for ubatch 2048 with 31; prompts 1,610 against 2,085 tok/s | llama-bench, Qwen3-14B Q8, kdesk, one run | a dense model takes the larger batch only when it costs no layers |
| A start reused a placement measured while another model filled the GPU (10 layers instead of 25), and ik_llama.cpp CUDA builds counted as CPU builds, so they missed the GPU defaults | seen on kdesk | fixed |

## Changes
| Path or artifact | Change | Verification |
| --- | --- | --- |
| Nulifyer/engine-builds | Shared mirror with daily builds and one index | Daily releases; pruned from 414 GB to 168 GB on 2026-12-30, then daily by scripts/prune.sh |
| service/src/engines, engine_settings.rs | Descriptors, runtime updates, per-engine settings | released through v0.11.54; detail in git before 2026-12-28 |

## Risks and unknowns
- The AMD vLLM bundle has no upstream check.
- mistral.rs refuses split GGUFs, and its KV size setting fails at load on the CPU build.
- Served live on mage on 2026-12-30: ONNX Runtime, TRELLIS, ACE-Step and FastFlowLM.
