# Engine refresh and new engines, December 2026

Status: active
Owner: unassigned (started by Claude session eaeda33e in the juiced-qwen4 worktree, now removed)
Repository: /home/kyle/Projects/juiced (juiced/rewrite)
Base: main (the release line was fast-forwarded into main on 2026-12-11)
Project: [rewrite plan](../../juiced/rewrite/PLAN.md), [catalog design](../../juiced/rewrite/catalog-design/DESIGN.md), [integration list](../../juiced/rewrite/catalog-design/INTEGRATIONS.md)
Request source: 2026-12-07 user: "Drop it [OGA] and finish it. I don't want people uploading engines to juiced, I wanted juiced to have its own means of updating from the upstream at runtime so people can install or update their engines without me having to release a new version." Earlier, 2026-12-06 user: "Update them all to latest and [add] the missing ones you found." Scope choice: "Useful on Linux" — ik_llama.cpp, Ryzen AI OGA (NPU), SGLang, mistral.rs, ExLlamaV3, KTransformers, Strata. Standing authorization: "You may update and release juiced as needed for engine and backend updates".

## Goal
Every engine pin in `service/src/engines/catalog/{llm,media}.rs` sits on its latest upstream release, and juiced can install and run the seven Linux engines above, released through the normal `v*` tag flow and deployed to homelab stack 83.
2026-12-06 follow-up from user: "fully integrated experience for all of them and a cohesive UI/UX to manage them and to manage the models and runtimes". Each engine needs console (juiced/rewrite/ui) management, not just backend support. Agents/tools/MCP are planned as a separate product later; don't grow them here. Also: "Juiced handling stuff like kv cache, other caching, etc the full model runtime suite and everything that comes with managing that" — per-engine KV cache, prefix/prompt cache and related runtime settings must be managed uniformly across engines.

## Acceptance checks
- [ ] Each pin is the latest upstream release (or a recorded reason why not).
- [ ] fmt, clippy, workspace tests, console checks pass; CI green on the release tag.
- [x] Bumped engines that run on mage install and serve a request on the homelab (2026-12-07, v0.11.26): llama.cpp Vulkan b13035 chat ok (Qwen3.5-2B, now on b13035); sd.cpp Vulkan master-1202 image ok (SD-Turbo, now on master-1202); vLLM ROCm 0.34.1 env installed (24.2 GB) and served Qwen/Qwen3-0.6B ("42", 65 s cold start; smoke model removed, weights kept in HF cache); FLM 1.0.14 and ORT 0.4.0 install ok but not served (no FLM/ORT models registered). Not yet: llama.cpp ROCm b13035, Moonshine 0.1.5, AceStep/Trellis/TheNoise.
- [ ] Each new engine has a catalog entry, launch contract, tests and docs, and is smoke-tested where hardware allows; CUDA-only engines are marked untested.
- [ ] Console UI manages every engine, its runtimes/builds and the models on it consistently (install, update, remove, choose per model, see status).
- [x] Release(s) tagged, images built, stack 83 updated (v0.11.35, 2026-12-07).

## Scope
In: engine catalog, launch/supervisor code for new providers, docs, tests, releases.
Out: Apple/Intel/NVIDIA-datacenter engines, llama.cpp wrappers, research engines (user choice).

## Plan
1. **Pin refresh** (release v0.11.24): every pin to latest; deploy; smoke-test what mage can run.
2. **Engine descriptor + runtime settings vocabulary** (service): `/juiced/engines` returns one descriptor per engine (display name, purpose, tasks/operations, model formats, kind binary|environment, license, upstream, per-build hardware needs, notes). One engine-neutral settings vocabulary (context, slots/max sequences, GPU offload/memory share, KV cache type, prefix/prompt caching, speculative decoding, batch sizes, sampling defaults) with each engine adapter declaring which fields it supports, their allowed values and how they map to its flags. Model options carry `provider` as opaque and the service returns the editable field groups.
3. **Console** (consumes 2): Engines page with detail inspector (versions, hardware needs visible, install/update/remove, models using each build, "move models to new build"), Settings tab rendered from the field groups for every engine (fixes G1, G11), engine+build shown per model (G4), durable install errors and one Downloads list (G6), unified task list (G8), FLM folded into the common flows (G9). Audit: console-engine-ux-audit-2026-12.md.
4. **New engines**, each through the descriptor so UI needs no per-engine code: mistral.rs → ExLlamaV3+TabbyAPI (ROCm gfx1150 + CUDA) → ik_llama.cpp (juiced-built) → SGLang CUDA → Strata → KTransformers. Ryzen AI OGA dropped (user, 2026-12-07). Packaging facts: new-engines-packaging-2026-12.md.

## Current state
Phase: 5/6 — one shared mirror repo, Nulifyer/engine-builds, for every engine; Juiced follows it through its index.json.
Dependencies: none
Integration: stack 83 runs v0.11.42 (2026-12-11; CI 48797464814 green on a rerun after a system_stats timing flake). sd.cpp installs from engine-builds; on stack 83 the Vulkan install took master-1213-4e1f8e1 (newest release carrying the asset), moved all 11 sd.cpp image models to it with their old builds kept as rollback, and z-image-turbo-nsfw-v2 generated a 512x512 image in 27 s. Qwen4-35B-A3B-UD-IQ4_XS (split GGUF) now gets a fit placement (`fits`) and matches its 2026-12-06 speeds on llama.cpp b13146 ROCm: decode 30.6/30.0/24.3 tok/s at 2K/8K/32K, code rewrite 31.6, fresh code 27.8, MTP acceptance 65%. The newer mirror releases master-1204 and master-1213 are incomplete: 1204 is missing CUDA sm_120, and 1213 is missing CUDA sm_86/100/120/121 and ROCm gfx120X. Both also carry assets from other engines. deploy.sh refuses tags without green CI.
Next action: fix the engine-builds publish step so each release holds only its own engine's complete set, then move sd.cpp to the newest complete build. Move ik_llama.cpp to engine-builds (main still installs from ikawrakow/ik_llama.cpp). Console display of `<engine>-<tag>` versions. Release pruning needs the user. Local e2e needs a short TMPDIR such as ~/.cache/jx: Chromium aborts when its socket path is too long.
Target experience (user, 2026-12-07): search any model, run it on the best engine for the hardware, install/update engines inline, filter search by engine.
Console gaps still open: G6 install cancel, G8 rerank/classify panels + Discover task list, G9 FLM in common flows, G7 per-build target notes; extra arguments editable only for llama.cpp models; removing a build that models keep only as rollback is refused.
Follow-ups from the v0.11.42 Fable reviews (2026-12-11), none blocking:
- The sd-cpp and whispercpp ROCm support rows in catalog-design/inventory.json come from the native backend table (checked against juiced/BACKENDS.md), so sd.cpp gfx908/gfx90a and whisper.cpp gfx103X/gfx908/gfx90a builds resolve but can't be installed (`backend_unavailable`). Fix needs the native metadata and a regenerated BACKENDS.md.
- gfx1103 and gfx1033/1035/1036 no longer map to the gfx110X/gfx103X family builds (no device code for them). Hosts that set `HSA_OVERRIDE_GFX_VERSION` lose ROCm install and update there; installed packages keep working. Detection could report the overridden ISA.
- hardware/backends.rs `family_matches("gfx110X", "gfx1103")` still marks ROCm available on those iGPUs while the catalog finds no build; the console shows `no_matching_gpu`.
- vLLM ROCm (AMD's device-all environment) also lost gfx1103; restore per engine only after confirming the archive carries gfx1103 code.
- No host-level test that a gfx1103 host resolves NoMatchingGpu for ROCm and recommends Vulkan.
- The engine-builds publish step put other engines' assets into the sd.cpp master-1204 and master-1213 releases and left them missing targets; per-build updates still pick the newest release carrying each asset.

## Decisions
| Decision | Reason | Evidence |
|---|---|---|
| Pins first, new engines after, separate releases | Pin bumps are low risk and unblock Qwen4 on CUDA and other AMD GPUs | user request; staleness table in conversation 2026-12-06 |
| Engines update from their upstream projects at runtime; no bundle import, no Juiced-hosted engine builds | User 2026-12-07 | upstream.rs, supervisor/engine_updates.rs, docs/guide/runtimes.md "Update an engine" |
| Catalog pin is the tested fallback; a newer upstream release with the same asset shape (binary) or package (PyPI / GitHub wheel, lock compiled with hashes at install) is offered beside it; updates install side by side and move models; automatic choice takes the newest install | Rollback without a Juiced release | rust-tests engines.rs upstream_updates_install_beside_the_tested_build_and_take_its_models |
| A prerelease counts only when no stable release shares its asset series | ggml-org marks every b-tag prerelease but has a stable v1.1.1 | upstream.rs prereleases_count_only_in_a_series_without_stable_releases; live 2026-12-07: llama.cpp cpu/vulkan offered b13043 |
| Builds for engines with no upstream binaries live in a per-engine Nulifyer repo (FUTO: Nulifyer/futo-transcribe, daily build of the asr4all-updated-models head, tag `<date>-<hash12>`); juiced-engine-release.yml removed | User 2026-12-07: "It is okay if we distribute things via our github"; chose FUTO-only repo over a shared one | v0.11.36; upstream.rs hashes_and_gpu_targets_keep_their_place |
| Engines whose Linux builds don't come from their own project get a Nulifyer build mirror (whisper.cpp: Nulifyer/whisper.cpp-builds, daily, upstream tags unchanged, CPU variants + Vulkan + ROCm 10.2.0 for gfx110X/1150/1151/120X) | User 2026-12-07: "all engines that we can download at runtime from their upstream we should have a mirror of so we don't have to compile downstream" | v0.11.38; homelab Vulkan and ROCm transcription |
| One repo, Nulifyer/engine-builds, mirrors every engine: `engines/<name>.json` says build (scripts/build-cmake.sh per CPU/Vulkan/CUDA sm/ROCm target, libraries bundled, rpath $ORIGIN) and/or copy (upstream assets unmodified, digest-checked); releases tagged `<engine>-<upstream tag>`; Daily workflow builds each engine's newest release; index.json on the `index` branch lists the newest 5 per engine in GitHub's listing shape | User 2026-12-07: "would it be better to just one nulifyer/engine-builds repo?" and "I want all the target engines in there, even if they are raw binaries … I can worry about licencing myself" | github.com/Nulifyer/engine-builds; upstream.rs engine_builds_releases_are_followed_through_its_index_per_engine |
| engine-builds copies an upstream asset only from the exact release unless the config sets copy_from_earlier (Strata) | parakeet v0.6.0 has no assets; copying v0.5.0 files under a v0.6.0 tag would mislabel them | scripts/copy-assets.sh EARLIER |
| Copy engines whose files are identical move to engine-builds in the catalog (same assets and digests, new repository and `<engine>-<tag>` tag) | One index for update checks; mirrored files survive upstream deletions | digests in index.json match catalog pins (checked 2026-12-07) |
| Discover's engine filter is driven by per-file `engines` (format, task, GGUF architecture) | User 2026-12-07: search must show only models a chosen backend runs | library.rs runs_on; tests an_engine_search_lists_only_files_that_engine_runs |
| Ryzen AI OGA dropped | User 2026-12-07 | — |
| TabbyAPI source from GitHub's archive of the pinned commit; engine-tabbyapi workflow job removed | No Juiced-hosted engine artifacts; archive bytes stable across downloads | catalog/llm.rs TABBYAPI |
| vLLM ROCm "latest" means AMD's device-all nightly bundle, as Lemonade pins | lemonade-sdk/vllm-rocm stopped at 0.25.2.dev (Aug) | lemonade backend_versions.json `vllm.rocm` |

## Findings
| Finding | Evidence | Status |
|---|---|---|
| TheRock 10.x splits rocBLAS/rocSOLVER/hipBLASLt device code into `.kpack/<blas_lib|solver_lib>_<gfx>.kpack`, looked up at `../.kpack/` or `.kpack/` beside the library (`.rocm_kpack_ref` section). Bundles without them lack GPU kernels; whisper.cpp-builds ROCm 1.9.6 archives have none | readelf -p .rocm_kpack_ref on librocblas.so.5 from the first gfx1150 llama build; engine-builds 9th commit bundles them and fails when none are found | fixed in engine-builds; whisper.cpp-builds ROCm still affected until whisper moves |
| Pins before refresh: llama CUDA b11395, llamacpp-rocm b1338, HRX b99, FLM 1.0.12, ds4 b0001, ORT 0.3.7, vLLM ROCm 0.20.1, vLLM CUDA 0.33.0, uv 0.13.7, sd.cpp master-957, Moonshine 0.0.62, AceStep 0.1.1, Trellis 0.4.3, TheNoise 0.10.1 | catalog/{llm,media}.rs at 773a1043 | open |

## Changes
| Path or artifact | Change | Verification |
|---|---|---|
| github.com/Nulifyer/engine-builds | Shared build/mirror repo: build.yml (resolve by release tag or branch head, build matrix with build-cmake.sh, copy with copy-assets.sh, publish, index), daily.yml, 18 engine configs; releases llama.cpp-b13046 (CPU/Vulkan copied, CUDA sm_75–121, ROCm gfx103X/110X/1150/1151/120X/908/90a with kpack), whisper.cpp-v1.9.6 (CPU, Vulkan, CUDA, ROCm ×7) and 13 copy engines | sm_120 build: llama-bench Qwen3-0.6B Q8_0 on RTX 5080, pp512 43k t/s, tg64 697 t/s; copy digests equal catalog pins; local ik_llama AVX2 build runs |
| service engines catalog + upstream.rs listing_url + ReleaseEndpoints.engine_index | llama.cpp (all backends), whisper.cpp, FLM, HRX, ds4, ORT, Kokoros, Moonshine, parakeet, mistral.rs, TheNoise, AceStep, ThinkSound, Trellis, OpenMOSS on engine-builds; gfx1150 llama.cpp no longer needs the TheRock runtime companion; update checks read engine-builds' index.json | service 961, rust-tests all pass, clippy clean, docs check |
| service/src/engines/catalog/{llm,media}.rs + tests/docs | Pins: ggml b13035, CUDA llama b13026, llamacpp-rocm b1400, HRX b148, FLM 1.0.14, ds4 b0012, ORT 0.4.0, uv 0.13.13, sd.cpp master-1202-711e3f3, Moonshine 0.1.5, AceStep 0.1.2, Trellis 0.8.1, TheNoise 0.18.0; sizes/digests from GitHub asset `digest` | service tests 919 pass; archive layouts compared for FLM/HRX/ORT/Moonshine |
| vLLM ROCm | New `EnvironmentSource::Vendor` + `ReleaseEndpoints.vendor/archive_url`; AMD device-all 0.34.1.dev0 (rocm 10.3, py3.14), sha a2a15920…, 10224674530 bytes (streamed and hashed locally); installer detects lib/python3.N | service tests pass; not yet installed on mage |
| vLLM CUDA | locks/vllm-0.34.0-cu130.txt regenerated with uv 0.13.13 | lock hash test; no CUDA host to run |
| 9269bfe4 engine descriptors | `/juiced/engines` returns per-engine descriptor (display, purpose, tasks, formats, upstream, note, kind, backends); console reads names from it | service + UI tests |
| remove/switch routes | `POST /juiced/engines/remove` (one package or all for a backend), `POST /juiced/engines/switch` (move models between packages); parity inventory + WRITE_ROUTES + rust-tests/engines.rs | engines rust-test passes |
| ui EngineDetail.tsx, Backends.tsx, Models.tsx, App.tsx | Engine detail inspector (installed builds, models per build, move/remove, available, not-for-this-machine); model inspector shows Engine row linking to it; detail links back to models | 181 UI tests; e2e backends.spec 15/15 |
| discovery.rs | model entries carry `engine` | rust-tests pass (9b7ce638) |
| service/src/engine_settings.rs, supervisor/options.rs | Engine-declared settings (schema + values + merge-patch apply over launch args); vLLM: context, parallel requests, KV cache bytes/dtype, prefix caching, batch tokens, chunked prefill, eager, sampling via --override-generation-config; KV bytes move the reservation with budget check; parallel requests drive admission slots | 3 unit tests; rust-tests/engine_settings.rs |
| ui EngineSettings.tsx, engineSettingsData.ts | Settings tab renders any engine's declared groups | unit tests; e2e model-settings vLLM test 3/3 |
| e938ff62 llama prompt cache settings | --cache-ram/--cache-reuse/--ctx-checkpoints via engine_settings; hidden from and refused in extra args, kept on extras replace | rust-tests engine_settings; e2e 82 pass |
| 1bc40577 whisper/parakeet/ds4 settings | threads, flash attn, beam size, best of; concurrency; ctx, prefill chunk | unit + full rust-tests; e2e 79 pass |
| 74b4b406 failed installs | chip shows Failed, detail shows reason + Retry, Downloads newest failure per build + Retry, count includes engine jobs, installs wait while one runs | unit + e2e backends 27 pass |
| be4eaa2d task names | Installed filters/labels for rerank, classify, audio, 3D | unit + e2e models 49 pass |
| b7e18974 mistral.rs | Engine::MistralRs / Provider::MistralRs (`mistralrs`, impl `mistral-rs`) v0.9.5 CPU + cuda130 sm80–sm120; Juiced-only recipes projected from SUPPLEMENTAL_SUPPORT_ROWS (hardware/backends.rs `juiced_recipes`); `alternative_to` in the descriptor; console Engine picker in AddModel for GGUF chat downloads and local .gguf; select_engine accepts any engine of the format (also fixes ds4); reply `model` rewritten (mistralrs::ModelRename); engine settings incl. paged attention, KV bytes in MiB, prefix cache count; CUDA KV sized from the estimate | 927 unit, all rust-tests, 187 UI, e2e local-files/backends/add-model 45 pass; live on this host (RTX 5080 sm_120): CPU 41 tok/s, CUDA 105 tok/s, KV setting cut GPU 4.6→1.5 GiB and moved reservation |
| ExLlamaV3 CUDA (v0.11.30) | Engine/Provider `exllamav3`; uv lock exllamav3-1.7.0-cu130 (cu132 wheel by URL) + `SourceTree` TabbyAPI tarball (engine-tabbyapi-5a9afb162073) unpacked onto PYTHONPATH; `exl3` checkpoints route to it; estimate weights + FP16 cache (256-token pages) + 1 GiB; registration `-m main ... --cache-size --max-batch-size 4`; validation (cache multiple of 256, ≥ context); settings incl. cache tokens/precision moving the reservation; reply rename generalised to model_rename.rs (whitespace-tolerant); library kind `exl3`, `quantization_config.json` member, hub branches → one variant per bitrate with `revision`, pulls named `<repo>-<branch>`, pull suggestion beats checkpoint_id | 934 unit, 353 rust-tests, 189 UI; live RTX 5080: install via lemond, chat 367 tok/s streamed, Q4 cache cut reservation by 448 MiB, bad cache refused, turboderp 3.5bpw branch pulled + added + chatted |
| ExLlamaV3 ROCm (v0.11.31) | uv environments may name `indexes` (AMD pytorch/core whl-next + PyPI, unsafe-best-match, joined into the pin); locks exllamav3-1.7.0-rocm10.0-gfx1150/gfx1151 (torch 2.13.0+rocm10.0.0, amd-torch-device-<t>, rocm sdist built at install); supplemental row amd_gpu (gfx1150, gfx1151) | trial uv install 6.4 GB locally; stack 83 (gfx1150): installed via API, 4.0bpw branch pulled + added, chat ok, 146 tok/s streamed |
| ik_llama.cpp (v0.11.33) | Engine/Provider `ik_llama.cpp` from upstream images; alternative to llama.cpp for GGUF | release CI green |
| 6a3b76af SGLang CUDA (v0.11.34) | uv environment, launch contract, settings; first load about 3 min | live in rootless podman (unmask=ALL) on RTX 5080; CI 47783689523 green |
| Strata (v0.11.35) | Engine/Provider `strata`: CUDA engine 0.1.73 (v0.2.25) + Control 0.1.75.2 (v0.2.28) as companion runtime with `RuntimeHost::Github`; launch writes tokenizer pack + run config and starts Control's serve/server.py; `qwen35moe` only (descriptor `architectures`, hub `gguf.architecture`, console filters engines, 409 `engine_architecture_unsupported`); settings context/batch/kv/prompt cache/conversation cache/MTP | 958 unit, all rust-tests, 191 UI, e2e; live RTX 5080: Qwen3.6-35B-A3B UD-Q4_K_XL install + add + chat ~100 tok/s, fp8 KV reload, clean SIGTERM |
| releases | v0.11.25 failed (api-parity count), v0.11.26 green + deployed, v0.11.27 tagged | CI runs 47716442914 ok |

## Runtime settings design (phase 2b, vLLM slice implemented)
- Service owns the field schema: `runtime_settings::fields(provider)` returns `{key, group, label, help, kind, min, max, step, choices, advanced, engine_default}`; `/models/{id}/options` adds `fields`. UI `modelSettings.ts` `tunedFields` becomes the fallback only; ContextInspector renders groups from `fields` for any provider (fixes G11).
- Groups: Context and slots · Memory and KV cache · Prompt caching · Batching · Sampling defaults · Speculative decoding.
- Per-provider flag map replaces llama-only `profiles::FLAGS/option_field`; `LaunchOptions` gains engine-neutral keys (gpu_memory_share, prefix_caching, cache_reuse, draft settings). `resolve` takes the provider's map.
- vLLM map: context_tokens→--max-model-len, parallel_slots→--max-num-seqs, gpu_memory_share→--gpu-memory-utilization (drops --kv-cache-memory-bytes), cache_type_k→--kv-cache-dtype (auto|fp8|fp8_e4m3|fp8_e5m2; one dtype for K and V), prefix_caching→--enable-prefix-caching/--no-enable-prefix-caching, batch_size→--max-num-batched-tokens, sampling→--override-generation-config JSON. Today vLLM args are fixed at registration (engines/models.rs ~1105) and `typed_spans` exist only for llama.cpp (runtime_arguments.rs ~926).
- llama.cpp additions: --cache-reuse (prompt cache reuse chunk), --swa-full, --ctx-checkpoints; speculative: --model-draft / --draft-max / --draft-min.

## Risks and unknowns
- engine-builds keeps every release: llama.cpp alone adds ~7 GB a day (8 CUDA + 7 ROCm archives). Pruning must keep every tag a Juiced release pins (catalog fallback), e.g. a pins list in engine-builds that the Juiced release step updates. Needs the user's call.
- Strata stays on Niko1221/Strata in the catalog: its engine asset carries the engine version (0.1.73), not the release tag, so asset_for can't map it across releases; mirrored in engine-builds anyway.
- ik_llama.cpp config (branch-head tracking, AVX2/AVX-512 + CUDA per sm) is committed but not yet run in CI; Juiced still uses upstream's GHCR images, whose CPU image is built with GGML_NATIVE=ON.
- b13046 binaries report "build 1" (shallow clone); later builds pass -DLLAMA_BUILD_NUMBER.
- New asset names or runtime layouts in newer releases may break install code paths.
- CUDA builds cannot be tested on mage; this workstation has an RTX 5080 (sm_120, driver 620) and runs them.
- mistral.rs: split GGUFs are refused (one -f file); safetensors + ISQ/MTP not wired (needs the checkpoint-directory linking vLLM uses). Its KV size setting fails at load on the CPU build (needs paged attention).
- vLLM ROCm environment (AMD vendor bundle) has no upstream check yet.
- Strata has no upstream check: each component stays on the release that first built it, so newer builds arrive only through a Juiced release until its signed feed (strata-feed-*.json) is read. Not catalogued for HIP (untested; no gfx1150 build). Its settings do not move the memory reservation.
- whisper.cpp stays 1.8.4: upstream 1.9.6 publishes no Linux binaries and lemonade-sdk/whisper.cpp-rocm has nothing newer. A Juiced-built release is ruled out (2026-12-07), so it waits for upstream Linux binaries.
- llamacpp-rocm b1400 adds gfx1152/gfx1153/gfx117X assets; not catalogued yet (gfx1153/117X are not in the native device declaration; gfx1152 is).
- FLM 1.0.14 ships `HRX_fastflowlm_1.0.14_linux.tar.gz` (FLM on HRX); not catalogued.
- Parakeet ships Vulkan/CUDA builds and AceStep/ThinkSound ship ROCm builds that juiced doesn't catalog.
- vLLM 0.34.x support for Qwen4 is unverified.
- Other quants copy does not carry engine_settings flags (llama prompt cache) — extra_args copy keeps each target's own.
- Console audit: .agents/work/console-engine-ux-audit-2026-12.md (engine metadata hard-coded in UI; Settings broken for 8/16 engines).
- /tmp/claude-1000 quota is near full from other sessions (guget 4.8 GB); keep large work files under .agents/ (gitignored? no — keep untracked and delete).
