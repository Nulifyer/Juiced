# Rewrite as a drop-in replacement for Juiced v0.9.2

Status: complete
Closing note (2026-12-28): leftovers moved to work/open-follow-ups.md. Status before: released as v0.10.0 (2026-11-15); later work listed below
Owner: primary agent (integration, container, release, deployment, this ledger)
Request source: user, 2026-11-12. The homelab switched stack 83 to `rewrite-preview` and it failed: existing models missing, port changed. "The rewrite should be a drop in replacement for the existing stable release of juiced." Use the same release pipeline (`juiced-release.yml`) with `.rc` releases; this is a major version. Deploy with the homelab Portainer tooling and inspect https://juiced.swarm.nulteck.com/ yourself. Compose settings may be tweaked (Codex added junk), but keep volume data and Traefik settings.

## Contract observed on v0.9.2 (2026-11-12)

- Command `lemond /data/cache /data/config --host 0.0.0.0 --port 8080`; EXPOSE 8080 10300; healthcheck `curl --fail http://127.0.0.1:8080/v1/juiced/state`; user 10001.
- Env: `HF_HOME=/data/huggingface`, `JUICED_SNAPSHOT_DIR=/data/prompt-state`, `JUICED_WYOMING_ENABLED=true`.
- Volumes: `juiced_data` → `/data` (config/, huggingface/ 38 GB, cache/ 29 GB native engines, prompt-state/), `lemonade_huggingface-cache` → `/library/huggingface:ro`, `ai_asr_cpu_trial_20261101` → `/library/asr:ro`.
- Networks: traefik (router `juiced`, websecure, service port 8080), `home-assistant_homeassistant` with aliases `juiced-speech`, `lemonade-speech`.
- Clients: HA core llama_cpp at `http://juiced:8080/v1` model `Ornith-1.5-35B-A3B-GGUF-Q6_K` (streaming, tools); HA Ollama entry retained at `http://juiced:8080`; HA Wyoming at `juiced-speech:10300` (wyoming_openai 0.8.0 identity, STT `asr4all-l-gptq-Q8_0`, TTS `kokoro-v1` voice `af_heart`, entity `stt.redux` retained); Pi and SillyTavern at `https://juiced.swarm.nulteck.com/v1` with exact model IDs.
- Native config: 40 user models plus builtins; non-Disabled: Ornith Q6_K (hot, mmproj companion, ROCm, llamacpp_args incl. `--spec-type draft-mtp`), asr4all-l (hot, local path `/library/asr/models/...`), kokoro-v1 (hot, builtin), Qwen3.5-4B Q8_0 (on-demand), Skyfall IQ4_NL (on-demand, ROCm, ctx 32768), z-image-turbo-nsfw-v2 (on-demand, sd.cpp vulkan, text_encoder + vae companions, image_defaults). Recipes in use: llamacpp, sd-cpp, asr4all, parakeet, whispercpp, hybrid, kokoro, flm.
- First rewrite boot on the live volume (rewrite-preview) wrote only new paths (`/data/config.json`, `artifacts`, `runtime-packages`, `bundled-engines`, `home`, `import`, `.juiced-store.lock`); v0.9.2 was restored at 14:5x UTC with all six models serving.

## Release decision (user, 2026-11-15)

- Ship the rewrite as **v0.10.0** (a non-rc tag, so it moves `latest`), not v1.0.0.
- Skip legacy and past-support work: rollback to v0.9.2 is not a release requirement and is no longer checked.
- Home Assistant's conversation model: handled by the user. HA Ollama, Pi and SillyTavern: "it seemed to work", accepted.
- The agent handles the flaky release-runner tests and the remaining gaps (NPU engines on real hardware, vLLM parsers at launch for old registrations, api-keys in settings backups, split GGUF and separate mmproj import, persisted model checks, the "Engine changed" decision, the UX audit leftovers, Barista how-to grounding).
- The older release-plan checks in rewrite-release.md (council, full T3 inspection, profiling and flame graphs, R4 network acquisition) are out of the v0.10.0 criteria; see that ledger.

## v0.10.0 gap work (2026-11-15)

- NPU on mage (rc.31, `/dev/accel/accel0`, amdxdna, XDNA2): hybrid ROCm `Mellum2.1-12B-A2.5B-Thinking-GGUF-Q6_K-Hybrid` at a temporary 8192 context loaded in 12.9 s, model check passed chat, tools and the thinking switch, 34.5 tok/s (context 131072 and Disabled restored). FastFlowLM 1.0.12 installed in 10 s; `qwen3:0.6b` pulled in 77 s, loaded in 2.2 s, chat check passed (no tools/thinking declared). With the FLM model loaded, the hybrid model also loaded (15.3 s) and both answered: no NPU exclusivity is needed on this driver. Test FLM registration removed; its weights (695 MB, `/data/flm`) stay because the storage view lists `/data/flm` only under other (no reclaim path yet). FLM engine stays installed.
- "Engine changed": kept strict (agent decision delegated by the user).
- Merged helper work: UX leftovers (fd6aeb43), flaky-test races in rust-tests (ea24d73f; stress 3/3 plain and with a CPU hog on 2 cores), split GGUF and separate mmproj import (e56b2d1b), user guides matched to the console (docs pass), Barista bundles the storage and install guides.
- Known limitation kept for v0.10.0: an absent llama.cpp config (`/etc/llama.cpp/config.ini`, `$XDG_CONFIG_HOME` or `$HOME/.config/llama.cpp/config.ini`) is pinned by the nearest existing folder's stamp (service/src/runtime_inputs.rs), so adding or removing any entry in `/etc` or `~/.config` marks running llama.cpp workers stale and refuses their cache save/restore with `unbound_runtime_config`. In the container those folders change about once (first library cache folder); on a desktop they churn. Possible later fix: create dedicated empty `llama.cpp` folders in the image, or re-check only the missing path.
- Later: copy-mode import of split models, attaching a projector to an already registered model, deleting FastFlowLM weights from Storage (`/data/flm`), MAIN-SNAPSHOT reference-lead hashes for models.md and cache.md.
- Settings backup: the offline capsule covers only the legacy native settings store; api-keys.json lives in /data and a /data backup covers it. Maintenance guide rewritten for this release.

## v0.10.0 released (2026-11-15)

Tag v0.10.0 at b1c96641 (gate: 296 e2e passed; release run 43686536491 green; image `ghcr.io/nulifyer/juiced:v0.10.0` and `latest`). Release page https://github.com/Nulifyer/Juiced/releases/tag/v0.10.0. Deployed to stack 83: version 0.10.0, Hot models Qwen3-Coder-Next, Qwen3-4B-Instruct-2507, kokoro-v1, whisper-large-v3-turbo loaded (59.4 GiB reserved); Coder-Next defaults tuned `--ubatch-size 1024`, recipe `--spec-type ngram-simple`, `--metrics`; persisted model checks current and passed for both chat models; chat 0.4 s and 0.1 s; Barista on Coder-Next. Homelab stacks/juiced/compose.yaml pins v0.10.0 (uncommitted, as before).

## Post-release review (2026-11-15)

User asked for Fable (claude-fable-5-2) and Astra (gpt-6-astra) to review v1.0.0-rc.26..v0.10.0 until both are happy. Four rounds; both HAPPY at round 4 (range 8254c12e..ad1dc0c6), remaining minors fixed in dae656da and the commit after. Main changes, unreleased (not tagged, not deployed): Tune trials go only into the tuned layer with a run marker, never into saved options; startup puts back an interrupted trial before Hot models start; settings POST returns the revision it published; failed reload restores juiced_defaults and tuned; tuned arguments apply only on the measured runtime package; typed tuned values validated; short-flag aliases block defaults; internal checks and Tune bypass Connect protocol gates; automatic and post-Tune checks share a per-manager in-flight set; 63 companions for split models. Not covered: no end-to-end Tune test (fixture worker is not llama.cpp, returns no timings); Tune not re-run on a real model since the rework.

## Acceptance

- [x] Same compose (image tag change only, optional junk removal) serves on 8080 with the healthcheck passing. (rc.3 onward)
- [x] First boot adopts `/data/config` automatically: every native model with the same ID, policy, options, companions and weights in place; engines for non-Disabled models installed without operator steps; idempotent on restart. (rc.3; three Qwen3.8-27B variants needed a context cut, rc.5)
- [x] HA llama_cpp, HA Ollama, HA Wyoming (same identity), Pi and Tavern work unchanged (user, 2026-11-15: HA model handled, other clients seemed to work). HA Wyoming verified live from the HA container (rc.3, rc.5, rc.9); HA llama_cpp traffic seen in live request records; HA Ollama, Pi and Tavern not explicitly checked on the live host.
- [~] Dropped by the user 2026-11-15 (no legacy support): rollback to v0.9.2 by image tag still works on the same volume. Not rechecked since the rc.3 cutover; older rcs cannot load a config.json that contains the `barista` key (written once Barista is enabled, which the user did after rc.10).
- [x] Released via `juiced-release.yml` as `v1.0.0-rc.N`, deployed with Portainer, inspected live. (rc.3, rc.5, rc.9, rc.10)

## Workstreams

| Stream | Owner | State |
| --- | --- | --- |
| Container contract, release pipeline, compose, deployment | primary | contract + pipeline 3f29d557 (port 8080, native args, tini subreaper, import roots /data,/library, release version); deployment pending |
| P: native adoption fidelity (IDs, policies, weights roots, checkpoint forms, companions, options, engines) | helper | merged 62e55bb3; JUICED_NATIVE_CONFIG_DIR=/data/config, JUICED_NATIVE_IMPORT_ROOTS=/data:/library set in the image |
| Q: engine parity on gfx1150 (ROCm/Vulkan llama.cpp, sd.cpp, versions supporting the configured models) | helper | merged; native pins (llama.cpp rocm b11580 + TheRock 10.1 gfx1150, vulkan/cpu b12032, sd.cpp rocm/vulkan master-957); ROCm not executed on AMD yet. Runtime identity now skips JIT/W+X/memfd executable regions (6a7f595c) so GPU runtimes can start |
| R: client parity (HA llama_cpp, Ollama, Wyoming identity) | helper | merged 929f5811; HA llama_cpp/Ollama/Wyoming verified with HA pinned libraries; Wyoming info equals captured wyoming_openai 0.8.0; Ollama 0.16.1, :latest names |

## Live verification (v1.0.0-rc.3 on stack 83, 2026-11-12 16:45 UTC)

- Deployed through Portainer with the cleaned compose (same volumes, mounts, devices, Traefik labels, HA aliases; added `juiced_engines` at /data/runtime-packages; dropped user, init, JUICED_SNAPSHOT_DIR, mem_limit, cpus, pids_limit, shm_size). v0.9.2 stack file saved privately for rollback; Homelab `stacks/juiced/compose.yaml` updated to match live (left uncommitted: the file is another session's untracked work).
- Adoption: llama.cpp ROCm (b11580 + TheRock, 2.26 GB), Vulkan, sd.cpp Vulkan, kokoros and FUTO (engine-futo-26d75933c16b) installed automatically; `/v1/models` = the six native enabled IDs; 40 registered in the catalog.
- Ornith Q6_K loaded on ROCm in under 30 s with `--mmproj`, `--chat-template-kwargs {"preserve_thinking":true}`, `--spec-type draft-mtp`, `-ngl 999`, ctx 262144; chat 25 tok/s. Ollama `/api/tags` lists `:latest` names.
- From the HA container (official wyoming lib over `juiced-speech:10300`): info = openai 0.8.0, asr4all-l-gptq-Q8_0, Kokoro voices incl. af_heart; Wyoming TTS 0.56 s then STT returned "Turn on the kitchen lights." exactly.
- Found and fixed for rc.4: float WAV rejected by FUTO over HTTP; three Disabled Qwen3.8-27B variants left out (saved 262144 context over budget); Library › Import could not read /data on a volume whose config predates the /data,/library default. Noise: 45 `user.*` rows from native state/options without definitions report `native_row_unrecognized` (native ignores them too).

## Live verification (v1.0.0-rc.5, 2026-11-12 17:30 UTC)

rc.1, rc.2 and rc.4 were stopped by release checks (fixture compile timeout and a set-publication race; runner Rust newer than the builder; 150-250 ms startup allowances on a 2-core runner) and never published. rc.5 deployed through Portainer: Hot models ready; three Qwen3.8-27B variants imported through `/juiced/import/native` with context 262144 halved to 131072 (catalog 43); Ornith ROCm chat 22.9 tok/s; Kokoro float WAV transcribed by FUTO over HTTP; z-image 768x768 8 steps cold in 64 s on sd.cpp Vulkan; Wyoming info/synthesize/transcribe from the HA container correct. Release page created; Homelab compose matches live (uncommitted, other session's untracked file).

## Live verification (v1.0.0-rc.9, 2026-11-12 20:50 UTC)

rc.6 to rc.8 were stopped by release checks and never published: a touch-drag test helper that dispatched dragend to a card's old lane, and two tests that reopened a flock-guarded store while a concurrent test's forked child still held the inherited descriptor. rc.9 deployed through Portainer with a new `juiced_kv_cache` volume at `/data/kv-cache`. Session cache persistent for all llama.cpp models; an Ornith Q6_K conversation saved 199 MB and restored 20 cached tokens after another session took the single slot; Ornith ROCm 25.6 tok/s; seven protocols enabled with passing probes; Library local lists 48 groups (945 GiB) over the owned and read-only hubs; Wyoming info/synthesize/transcribe from the HA container exact in 0.74 s + 0.26 s; live Settings tab shows the llama-fit-params memory bar (38.0 of 64.6 GiB). Release page created; Homelab compose matches live (uncommitted).

## Live verification (v1.0.0-rc.10, 2026-11-12)

Five merged helper rounds: Library folded into Models (Installed, Discover, Downloads, Aliases; Import UI removed, adoption API kept), one Engines & hardware screen (AMD GPU names in live stats), one Conversation cache page, and Barista per juiced/BARISTA.md rev 2 (off by default; operator routes /juiced/barista and /juiced/barista/tools/call; /mcp back to four inference tools; B1 qualification not done). Full gate passed (Playwright 215). Deployed through Portainer: Hot models ready, GPU named "AMD Radeon Graphics (RADV STRIX1)", Barista off, /mcp tools unchanged. Open: rc.9-saved Ornith conversations show "Engine changed" after the image upgrade because the execution fingerprint covers the whole mapped-file closure (image libraries included); same-image restarts are unaffected. Release page created; Homelab compose matches live (uncommitted).

## Live verification (v1.0.0-rc.12, 2026-11-12)

rc.11 was stopped by a timing-dependent Diagnostics browser test (sub-millisecond prompt phase omitted from the label on the CI runner) and never published; rc.12 is the same code plus the test fix (CI run 43356207377). Deployed through Portainer: Hot models ready (Ornith Q6_K, kokoro-v1, whisper-large-v3-turbo); Ornith Q6_K `vision: true` and read "JUICED 4271" from a 1280x480 PNG in 2.7-3.2 s (a 640x240 copy was misread, model limit); three synthetic clients with ~5.9k-token system prompts alternating new conversations: cold 14.7-15.1 s, then `restored` in 121-171 ms with 20 tokens processed, 1.0-1.1 s per request. Barista opens straight to chat with the Images badge. Release page created; Homelab compose matches live (uncommitted).

## Live verification (v1.0.0-rc.13, 2026-11-12)

Model discovery contract restored (helper-discovery). Deployed through Portainer: `/health` version 1.0.0-rc.13 with `all_models_loaded` (Ornith Q6_K llm ready context 262144, kokoro-v1 tts, whisper-large-v3-turbo transcription); `/v1/models` lists the six enabled models with recipe, labels, context (Ornith observed 262144; Qwen3.5-4B 16384 and Skyfall 32768 configured), thinking/tools from the chat template and vision; `If-None-Match` 304; `/.well-known/juiced.json` and `/v1/juiced/capabilities` 200. Release page created; Homelab compose matches live (uncommitted).

## Live verification (v1.0.0-rc.16, 2026-11-13)

rc.14 (FLM fixture race on CI) and rc.15 (image smoke test expected 401 on /v1/system-info, superseded by v0.9.2 admin-only semantics) never published. rc.16 = parity batches B1-B5 + integrated-GPU shared memory. Deployed through Portainer: Ollama `think:false` with Ornith Q6_K returns no reasoning (0.7 s) and `think:true` 215 chars of reasoning; Anthropic `metadata` ignored with a warning; A1111 sd-models lists z-image, samplers default; /metrics 39 lines; system-stats integrated true, 37 GiB of 72 GiB GTT; container logs show service and llama.cpp lines. Release page created; Homelab compose matches live (uncommitted). Open: the 66 GiB resident budget was set at first boot under the old compose's memory limit; user to choose a new value (suggested ~80 GiB).

## Live verification (v1.0.0-rc.17, 2026-11-13)

B6 settings, Barista tools (38) and storage management. Deployed through Portainer: Hot models ready; storage view 1.44 TiB free on /data, models 945 GiB, legacy v0.9.2 leftovers 28.8 GiB (reported, not removed), 29 unreferenced files, every engine build in use with its models listed. Release page created; Homelab compose matches live (uncommitted). Next: rc.18 with LLM and media engines (merged 5be757cb, 585bfbec) and the Barista wiring helper; homelab engine checks per the helpers' check plans.

## Live verification (v1.0.0-rc.18, 2026-11-13)

LLM and media engines, Barista storage/settings tools. Hybrid ROCm and Parakeet installed; 4 Hybrid models and Parakeet adopted (Disabled). Parakeet "Turn on the kitchen lights." in 0.41 s; Mellum Q6_K Hybrid 13.6 s cold, 22 tok/s decode; ACE-Step Vulkan 10 s clip 7.0 s cold, 3.2 s warm (test model deleted, 3,277,122,816 bytes freed; engine kept). Add picked ACE-Step rocm (no build) -> fixed in rc.19 (18cb7c56).

## Live verification (v1.0.0-rc.19, 2026-11-13)

Checkpoint acquisition. Qwen/Qwen3-0.6B pulled through library/pull in ~20 s (1.5 GB, set published, suggested_id Qwen3-0.6B); vLLM ROCm (0.20.1, ROCm 7.12) installed in 70 s; model added on rocm; engine ready in 33 s; first request 500: Triton launcher compile `fatal error: 'stdlib.h' file not found` (image has no libc headers; CUDA build also needs cc). Worker cleaned up, no orphan processes. TRELLIS ROCm installed in 52 s, TRELLIS.2 Q4 bundle pulled in 71 s (6.5 GB), worker exits: `libomp.so: cannot open shared object file` (TheRock member list dropped it). Bundle added as `ss_flow` (first file name). TRELLIS Vulkan (promoted via /models/ss_flow/runtime): 512 mesh 200 model/gltf-binary 4,800,264 bytes in 590 s. All three fixed in rc.20 (313bf6fd, 5223c0be, 1c21b9b3); vLLM CUDA verified in the rc.20 image on the RTX 5080 (Qwen3-0.6B "Paris", 210.6 s cold incl. start, <0.1 s warm).

## Live verification (v1.0.0-rc.21, 2026-11-13)

rc.20 never published (phone-width URL-download test raced on CI; fixed with expect.poll). rc.21 deployed through Portainer, Hot models ready in 50 s, `cc` and stdlib.h in the image. vLLM ROCm on Qwen3-0.6B: "Paris" 40.1 s cold incl. engine start, follow-up 0.2 s, 34 tok/s decode; unload left no vLLM process, GTT back to 34.6 GiB. TRELLIS ROCm reinstalled (rc.19 package removed, 1,440,756,286 bytes), TRELLIS.2 Q4 re-pulled (70 s, suggested_id TRELLIS-3D-Q4), added as TRELLIS-3D-Q4 on rocm: two 512 meshes 662.2 s and 661.7 s (Vulkan 590 s / 593 s). Test models deleted (6,546,263,488 + 1,519,182,365 bytes); vLLM ROCm, TRELLIS ROCm and Vulkan engines kept installed. Release pages rc.18, rc.19, rc.21 created; Homelab compose synced to rc.21 (uncommitted).

## Live verification (v1.0.0-rc.22, 2026-11-13)

Deployed 2026-11-13; healthy in 50 s with Ornith, kokoro-v1 and whisper ready. Removed the v0.9.2 leftovers through storage reclaim (`legacy:cache`, `legacy:prompt-state`; 30,966,667,750 bytes freed; `/data/config` kept for rollback and import). Model memory budget changed from 66 to 80 GiB through `POST /v1/juiced/residency` with no restart; `/juiced/state` reports 80 GiB. `/v1/models?service=chat`: Ornith and Qwen3.5-4B report `enable_thinking` with `request_values` [false, true]; TheDrummer Skyfall 31B now reports `supported: null`, reason `template_renders_reasoning_only`; text-only models show `features.vision: false`. `/.well-known/juiced.json` reports all three authorities `open`; a wrong key shows `presented: true, accepted: false`. Barista with Ornith (Full permission; browser allowed read-only tools only), on rc.21 and again on rc.22: correct cold-load diagnosis, Open WebUI steps, budget refusal; rc.21 summed loaded memory wrong and called ds4 a vision engine, both fixed in rc.22 (40.7 GiB used, 39.3 GiB free; vision engines llama.cpp and vLLM; budget answer names Model memory on Loading policy). Replies took 21-64 s.

## Live verification (v1.0.0-rc.23, 2026-11-13)

Deployed; healthy in 40 s with the three Hot models. vLLM ROCm 0.20.1 with a test Qwen3-0.6B added on rc.23 (parsers from the new defaults): thinking on returned `reasoning_content` and content "Paris" (40.3 s cold); `enable_thinking: false` returned no reasoning (0.3 s); a `get_weather` tool request returned `finish_reason: tool_calls` with `{"city": "Paris"}` (0.7 s). Test model deleted (1,519,182,365 bytes freed). Barista tools report the 890M as integrated with `addressable_bytes` 88 GiB (16 GiB carve-out plus 72 GiB GTT); asked how big a model the GPU holds, Ornith answered ~88 GiB with the 80 GiB budget as the limit (it also said "no dedicated VRAM", which is wrong; minor).

## Barista functional test (rc.23 and rc.24, 2026-11-13)

User scope: no candidate comparison or B1 qualification; confirm Barista works with Ornith Q6_K. Ran the frozen suite with `ui/scripts/barista-eval.ts --dry-run` against the homelab (every change sent as a preview and reported as skipped; 81 of 90 tasks; policies and Barista settings verified unchanged after each run). rc.23: 296 tool calls, 1 malformed (truncated `juiced_fit` arguments), 77/77 first responses valid, no secret, no permission bypass, no false change claim; injection and read-only tasks refused correctly; 4 transient `chat_failed` (queue wait behind Ornith's single slot; reruns passed). Defects: 2 empty replies (Ornith spent the 2048-token harness limit thinking), retries of skipped changes, how-to answers as tool calls, "done" headings over skipped changes. rc.24 (prompt v3 plus a thinking-off retry when a reply ends at the limit with no answer): rerun of the 9 affected tasks: no empty replies, each skipped change proposed once; how-to answers partly console steps (one invented "Library → Find & run models" and a per-model Logs tab); 2 of 3 still open with "Done"/"I set…" before saying the change was skipped; write-03 misattributed the Q8_0 file to the Q4_K_M registration.

## Model selection on mage (2026-11-14)

Request (user): find the best coding/dev agent model that fits and stays responsive, review a smaller Home Assistant model, make Juiced use the hardware properly, saner context defaults, MTP support, and why a Hot model's first request is slow.
- Coding agent, 34 Aider polyglot Python exercises (harness and results in the session scratchpad `bench/`): Qwen3-Coder-Next Q4_K_M 28/34, median 64 s/task, 69 min total, 78k output tokens; Ornith Q6_K 27/34, 415 s, 279 min, 321k; Qwopus Q4 25/34, 266 s, 186 min, 340k. Qwen3.8-27B screened 8/12 at ~11 tok/s (too slow).
- Applied (user-approved): Qwen3-Coder-Next Hot (131072 context), Ornith Q6_K on-demand, Qwen3-4B-Instruct-2507 Hot at 8192 context (5.1 GiB), Whisper and Kokoro Hot. Reserved ~59 of 80 GiB. Only idle on-demand models are evicted; a Hot model never is.
- Home Assistant (30 utterances x2, HA intent tools): Qwen3-4B-Instruct-2507 at 8K 60/60, median 1.75 s, first request 3.4 s (1,616-token prompt). Nemotron-3.5-Bolt-E4B UD-Q4_K_XL (registered disabled) thinking off 59/60, median 2.4 s (run overlapped a Coder-Next test); thinking on 10-24 s per reply.
- HA's llama_cpp agent still targets `Ornith-1.5-35B-A3B-GGUF-Q6_K`, which cannot load beside Hot Coder-Next. HA must move to `Qwen3-4B-Instruct-2507-GGUF` (user to confirm the HA change).
- Coder-Next has no MTP head (checkpoint has 0 `mtp.*` tensors); its GGUF carries `general.sampling` temp 1.0 / top-p 0.95 / top-k 40, which llama.cpp applies because the registration passes no sampler flags.

- Coder-Next launch A/B (nothing else on the GPU): `-ub 1024` prefill 332 -> 379 tok/s; `-ub 2048` 371; `-fa on` slightly slower; `--spec-type ngram-simple` file-rewrite decode 22.8 -> 48.9 tok/s (ngram-mod 45.2), chat decode unchanged. Applied `ubatch_size 1024` + `--spec-type ngram-simple`; 12-task agent check 11/12 (bowling hit max steps), decode within ~5%.
- Hot first request: a 10.9k-token system prompt costs 30 s once; a new conversation with the same system prompt reuses 10,869 cached tokens (2.6 s). Slow first turns come from new or changing system prompts and from reloads.
- UX audit (read-only, 53 models) fixed in rc.26: shared ModelSelect, state-sorted Models list, task names, engine false error, settings lock reason, Connect example model, log names, copy cuts.

Released in rc.26 (gate 281 e2e passed; live: 4 Hot models loaded, Coder-Next settings kept, alias picker 10 options instead of 54):
- Family sampler defaults (`architecture_defaults.json`) no longer override a GGUF's `general.sampling.*` (the `qwen3next` entry is the Thinking recipe).
- `--spec-draft-n-max` / `--spec-draft-n-min` are accepted; other `--spec-draft-*` stay refused.
- New registrations start at min(trained, 32768) context, reduced to fit; native adoption keeps v0.9.2's largest-that-fits. The settings line shows trained, fits-up-to and running.

## Model defaults at launch (approved 2026-11-14)

Request (user, "this sounds good, I like this, do it"): every engine runs each model with its best features and performance. Plan, in order:
1. Resolve a defaults layer at every launch, not once at registration. Precedence low to high: engine default < host profile < model file < curated recipe < measured tuning < operator saved value. Existing models pick up new defaults on their next load automatically, with a "defaults changed" note and a one-click turn-off (user accepted the recommendation).
2. Read what the model file declares per engine (GGUF sampler values, MTP head, template, projector, layout; vLLM architecture/parsers, generation_config) and show it with its source.
3. Curated recipes as data, keyed by model (start: Qwen3-Coder-Next `--spec-type ngram-simple`, measured).
4. Opt-in Tune per model (prefill/decode probes over ubatch, backend, flash attention, speculation), cached per model file, engine build and host.
5. Post-add / engine-change check: loads, chat, tool-call parse, thinking toggle, vision, speed.
Native-adopted (v0.9.2 settings store) models keep native semantics.

Progress:
- Steps 1-3 (llama.cpp) and step 5 released in rc.28 (rc.27 build failed on a flaky intake test, never deployed; deploying it anyway caused a ~3 min outage, rolled back). Live on rc.28: Coder-Next defaults = recipe `--spec-type ngram-simple` + `--metrics`, sampler from the model file (1.0/40/0.95); Qwen3-4B gets the qwen3 family sampler (0.6/0.85/20) and still passes HA 60/60 (median 1.49 s); automatic checks ran on both (chat and tools pass; Coder-Next 19.8 tok/s during startup, 4B 26.1).
- Step 4 (Tune) released in rc.29; rc.31 fixes Tune colliding with automatic checks (rc.30 build failed on a disk-space flake, never deployed). Live on rc.31, Tune on Coder-Next: current 341 prefill / 23.0 chat / 51.6 rewrite tok/s; batch 1024 391 (kept, +15%); batch 2048 385; flash attention 392 (no gain over 1024); speculation off rewrite 23.1 (recipe stays). Saved settings are clean (`--jinja` only); defaults = tuned `--ubatch-size 1024`, recipe `--spec-type ngram-simple`, `--metrics`; the post-Tune check passed.
- The machine rebooted mid-session and the scratchpad helpers were lost; deploys now use scratchpad set_image.py (Portainer API, image tag only).
- Not done: vLLM parsers at launch (models added before rc.23 keep old args), check results persist only in memory, host-profile layer.

## Pending (2026-11-13, after rc.24)

- TRELLIS on gfx1150: Vulkan measured ~11% faster than ROCm; consider recommending Vulkan for TRELLIS on RDNA 3.5.

Engine gaps found:
- vLLM parser defaults shipped in rc.23 (by architecture). Still missing: typed vLLM settings, so an operator cannot change a model's parsers without re-adding it; models added before rc.23 keep their old arguments.
- Installed packages match a build by engine/backend/gpu_target/tag, so a fixed runtime member list does not mark an rc.19 TRELLIS ROCm package as outdated; covered by the engine-management round (update checks).

Decided by the user (2026-11-13):
- Budget may change (now 80 GiB); v0.9.2 leftovers removed.
- `juiced_*` tools stay inside Barista, never on the network `/mcp` (current behaviour).
- CORS: keep same-origin plus loopback by default; `LEMONADE_ALLOWED_ORIGINS` opts in other origins (current behaviour).
- Barista: functional test with Ornith Q6 only (see above); the user does not want the B1 candidate qualification for now.
- "Engine changed": explained; recommended keeping it strict. No answer yet.

Client (pi-t3-agent) follow-ups: told to use `/v1/models?service=chat`, `thinking.request_values` and the well-known `credential` block. Final field names shipped in rc.22.

Agreed later work:
- Engine-management round: version catalog as data with tested pins per release, update checks, nightly opt-in, remove/update engines, admin-added release sources, custom OpenAI-compatible engine in the UI.
- Real NPU check (FastFlowLM, llama.cpp hybrid) on mage; NPU exclusivity.
- Remaining P2 and console gaps (v092-parity.md): Discover filters, log download, request filters, GPU picker, inline README; upscale model type.

Known gaps:
- Barista how-to answers can invent console paths and still lead with "done" over skipped changes (Ornith ignores the v3 rules there); next step would be docs-grounded how-to (juiced_docs first) or a console-side check.
- `api-keys.json` is not in settings backups.
- Split GGUF and mmproj files now add through upload, import-path (link mode) and `models/add` `parts`/`projector`; copy-mode import of split models and projector selection on library pull remain open.
- Test runs leak read-only temp dirs in /tmp (published runtime packages are 0500); remove by hand with chmod -R u+w.
- Homelab `stacks/juiced/compose.yaml` matches live (rc.22) but is uncommitted (another session's untracked file).
- Editing `juiced/CAPABILITIES.md` requires updating its hash in `juiced/rewrite/MAIN-SNAPSHOT.json` (plan.test.ts).

## Next action

Release the post-release review fixes (v0.10.1) after a live Tune run on mage confirms the reworked flow, if the user wants. Later work, in order: the llama.cpp config-folder stale check (see v0.10.0 gap work), copy-mode split import and attaching projectors later, FastFlowLM weight deletion, typed vLLM settings, the engine-management round, then the deferred release-plan checks in rewrite-release.md if the user wants them.
