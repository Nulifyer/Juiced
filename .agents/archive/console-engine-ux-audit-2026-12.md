# Console engine, runtime and model UX audit (December 2026)

Status: complete
Closing note (2026-12-28): audit input for engine-refresh, which tracks the gaps still open. Status before: research only, read-only audit. No code changed.
Base: /home/kyle/Projects/juiced-qwen4 at 773a1043 (v0.11.23).
Request source: engine-refresh-2026-12.md follow-up, "fully integrated experience for all of them and a cohesive UI/UX to manage them and to manage the models and runtimes".
Scope: console `juiced/rewrite/ui/src` and the service routes it calls in `juiced/rewrite/service/src`. Paths below are relative to `juiced/rewrite/` unless they start with `.agents/`.

Evidence levels: "verified" means I ran the UI function under `bun -e` with synthetic input. Everything else comes from reading the code. Nothing was checked in a browser or against a live service.

## 1. Summary

The console is mostly hard-coded per engine. The service sends engine identity (`engine`, `backend`, `build.tag`, availability reasons, `recommended`) and hardware rows. Display names, what each engine is for, which tasks it serves, which providers have settings, and Discover filtering all live in UI tables. The service holds three more copies of the same knowledge in different places:

- Engine names and purposes are in `ui/src/engines.ts:59-71`.
- Discover names are in `ui/src/libraryData.ts:85-86`.
- Barista's descriptions are in `service/src/barista/tools/inspect.rs:738-760`.
- Hardware display names are in `catalog-design/inventory.json` under `native_recipe_migrations`.

None of these is exposed through `/juiced/engines`.

Engine lifecycle in the console has one action, install. Update shows up as a second install. Remove is only in Storage › Reclaim space, in Barista, and on the native `/uninstall` route. Choosing a build for a model is hidden behind the inspector's Advanced switch. Python-environment engines such as vLLM cannot switch builds at all.

## 2. Engines and their builds (question 1)

### Routes (service)

Route table: `service/src/http.rs:241-401`.

| Route | Handler | Auth | Console caller |
| --- | --- | --- | --- |
| `GET /juiced/engines` | `http.rs:1285` → `supervisor/engines.rs:251` | operator | `Backends.tsx:11` (3 s poll), `Downloading.tsx:110`, `engines.ts:45,51`, `AddModel.tsx:57` |
| `POST /juiced/engines/install` | `http.rs:1291` → `supervisor/engines.rs:319` | operator | `engines.ts:46` (`installEngine`, polls `/juiced/engines` every 1 s) |
| `GET /juiced/runtime-packages` | `http.rs:1260` | operator | `InstalledRuntimes.tsx:9`, `RuntimeInspector.tsx:14` |
| `POST /juiced/runtime-packages/import` | `http.rs:1274` | operator | `InstalledRuntimes.tsx:21` (local bundle import dialog) |
| `GET /system-info` | `http.rs:245` | read | `Backends.tsx:10`, `FindModels.tsx:96` |
| `POST /install`, `/install/dry-run`, `/uninstall` (native compat) | `native_api.rs:1920,2019,2032` | operator | not used by the console |
| `POST /juiced/storage/reclaim` (removes unused engine packages) | `supervisor/storage.rs:250-295` | operator | `Storage.tsx:24,31` |
| `GET /juiced/flm`, `POST /juiced/flm/pull`, `POST /juiced/flm/models/add` | `http.rs:371-373` | operator | `FindModels.tsx:98,227,388` |

The `/juiced/engines` body (`supervisor/engines.rs:306-316`) has these fields: `installable[]` rows with `engine`, `backend`, `build` (the whole pinned `Build`: repository, tag, asset, sizes, runtime, environment), `availability`, `reasons`, `recommended` and `installed_package`. It also has `installed[]` (`package`, `engine`, `release`, `phase`, `reserved_bytes`, `binding_leases`, `models[]`, and `kind: "environment"` for Python environments), `jobs[]`, `recommendations` keyed by recipe, `generation` and `host`. It carries no display name, purpose, served operations, model formats, license, upstream link, or "binary or environment" flag on installable rows.

### Console (Engines & hardware › Engines)

- Page: `Backends.tsx:9-52`. It has a machine strip (`:70-94`) and one row per engine, with one chip per backend (`Chip`, `:54-68`).
- Grouping: `engines.ts:82-127` merges `/juiced/engines` rows with `/system-info` backend rows through the hard-coded `managed` map (`:59-71`) and `recipeEngines` (`:73`).
- Chip states: installed, installing, installable, unavailable, no-installer (`engines.ts:75-80`). "Show all" reveals the last two (`Backends.tsx:40-41`).
- **Version:** shown as small text on installed and installable chips (`Backends.tsx:56`). The value is the pinned tag or the installed package's tag. There is no "latest upstream" comparison. Engine pins are compiled into the service (`engines/catalog/{llm,media}.rs`), so an update appears only after a Juiced release changes a pin.
- **Update:** `engines.ts:95` marks an installable chip `replaces` when an older package of the same engine and backend is installed. The chip then reads "Update ROCm" (`Backends.tsx:57-58`). Installing it does not move any model. The tooltip says "Models switch to it when you choose it in their Settings."
- **Remove:** none on this page. Installed chips are plain spans with no action (`Backends.tsx:64-66`).
- **Hardware needs:** chips are labelled by backend through `hardware.ts:40` (`backendNames`). The reason a build is unavailable appears only in a hover `title` plus screen-reader text (`Backends.tsx:67`). Available builds say nothing about what they need: GPU target, driver or ROCm version, AVX-512, or memory.
- **Progress:** `installEngine` polls and feeds the chip's progress bar (`Backends.tsx:20,60-63`). Errors go to page-local state (`Backends.tsx:22,33`).
- **Import local bundle:** `InstalledRuntimes.tsx:34-46`, a dialog that takes an absolute path on the service host.

## 3. Models (question 2)

| Concern | Route(s) | Console |
| --- | --- | --- |
| Library search and pull | `GET /juiced/library/search`, `POST /juiced/library/pull`, `/juiced/library/pulls[/{id}]` (`http.rs:325-330`) | `FindModels.tsx` (Discover); pull at `:232-246`; Downloads tab `Downloading.tsx` |
| NPU models | `/juiced/flm*` | separate branch in Discover: `libraryData.ts:88-136`, `FindModels.tsx:98-107,195-196,224-231,382-391` |
| Add and register | `POST /juiced/models/add` (`http.rs:279`) | `AddModel.tsx:48`. On `engine_not_installed` it offers "Install engine and model" (`AddModel.tsx:55-58,69-70`) |
| Remove | `GET /juiced/models/removal`, `POST /juiced/models/remove` | `RemoveModel.tsx`, inspector Manage tab (`Models.tsx:347`) |
| Options | `GET/POST/DELETE /models/{m}/options` (`http.rs:264-265,294`) | `ContextInspector.tsx:61,108,257`; parser `profiles.ts:19-26` |
| Runtime package choice | `GET/POST /models/{m}/runtime` (`http.rs:273-274`; `supervisor/runtime_selection.rs:182-260`) | `RuntimeInspector.tsx`, rendered only with Advanced on (`Models.tsx:342`) |
| Policy | `POST /juiced/policy` | `Models.tsx:142-160` (row select, bulk bar `:123`, policy board `:243-254`, inspector segmented control `:315`) |
| Aliases | `GET/POST /juiced/aliases` | `Aliases.tsx` (Models › Aliases tab) |
| Load and unload | `POST /load`, `/unload` | `Models.tsx:121-122,162-167,328-331`, through `App.tsx:109-126` |
| Recipes | `service/src/model_recipes.json` (compiled in by `engines/memory.rs:839`) | Not listed anywhere. Applied arguments show per model as source "Tested recipe" in Juiced defaults (`ContextInspector.tsx:223`; `modelDefaults.ts:12`) |

Notes:
- `model_recipes.json` is llama.cpp-only by design. Its `_comment` describes curated llama.cpp arguments matched by GGUF basename, and each recipe has only `basename`, `arguments` and `reason`. There is no `engine` key, so a vLLM or SGLang recipe has nowhere to go.
- The model catalog carries `recipe` (`supervisor/discovery.rs:444,163-164`). The console uses it only as a search term in the picker (`modelPicker.ts:46`). It is not shown on rows or in the inspector.
- The policy UI is consistent across all engines because it is engine-agnostic.

## 4. Engine-specific knowledge: hard-coded or metadata-driven (question 3)

### UI places that encode per-engine knowledge

| # | File:line | What is hard-coded | Effect for an engine it doesn't know |
| --- | --- | --- | --- |
| U1 | `ui/src/engines.ts:59-71` | `managed`: engine → recipe, display name, purpose (11 engines) | Raw id and an empty purpose. The 5 media engines missing today: acestep.cpp, thinksound.cpp, trellis.cpp, openmoss, thenoise |
| U2 | `ui/src/engines.ts:73` | `recipeEngines` (`llamacpp-hrx` → llama.cpp) | Hardware rows for its recipe form a second, uninstallable group (see G5) |
| U3 | `ui/src/hardware.ts:40` | `backendNames` (cpu, vulkan, cuda, rocm, …, hrx) | A new backend id (for example `xpu`, `ryzenai`, `oga-npu`) shows raw |
| U4 | `ui/src/profiles.ts:1-2,20,28` | `Provider` union and whitelist (9 providers) | **`parseModelOptions` and `parseModelContext` throw**, so the Settings tab shows "The model launch settings are invalid" (verified, G1) |
| U5 | `ui/src/ContextInspector.tsx:77,134-135,239` | Only `llama-cpp` gets launch settings; only `stable-diffusion-cpp` and `asr4all` get engine defaults | Every other engine reads "This engine has no adjustable launch settings" |
| U6 | `ui/src/libraryData.ts:85` | `searchEngines` Discover filter: llama.cpp, vllm, onnxruntime, thenoise | The engine can't be filtered in Discover |
| U7 | `ui/src/libraryData.ts:86` | `engineNames` for "Runs on" (`FindModels.tsx:372`) | Raw id. ds4, parakeet, FUTO and every media generator already show raw |
| U8 | `ui/src/libraryData.ts:89,141,147,157,160` | `npuEngine = "flm"`; `gpuOnly = {vllm, thenoise}` drives fit labels | A GPU-only engine (SGLang, ExLlamaV3, KTransformers) is told it "runs on the CPU" when it doesn't fit VRAM |
| U9 | `ui/src/FindModels.tsx:266` | `engine: entry.engine === "thenoise" ? "thenoise" : undefined` in the pull | Any other checkpoint engine that needs an explicit `then.engine` gets the default |
| U10 | `ui/src/FindModels.tsx:110,195,206,298,324,331,382-391` | FastFlowLM-specific results, wording and add flow | An NPU engine such as Ryzen AI OGA needs its own branch or a generalised one |
| U11 | `ui/src/AddModel.tsx:13` | `supportedFormats` text | Already stale: no safetensors checkpoints for vLLM, ONNX classification or ds4 |
| U12 | `ui/src/runtimePackages.ts:11` | `implementation_id: "llama-cpp" \| "whisper-cpp"` (type only; the parser accepts any token at `:25`) | Type drift only |
| U13 | `ui/src/domain.ts:133-135` | `services`: chat, transcription, speech, images, embeddings | Engines serving classify, rerank, audio generation or 3D get no task label on rows and no filter chip |
| U14 | `ui/src/libraryData.ts:83` | Discover `tasks` | A new task must be added here |
| U15 | `ui/src/ServiceTest.tsx:15-24` | Test kinds (no classify or rerank) | A new operation has no test panel |
| U16 | `ui/src/management.ts:193-197` | `registration()` provider checks (llama-cpp, whisper-cpp, external-http) | Used only by unit tests (`test/management.test.ts`, `test/artifactSets.test.ts`); dead in the app |
| U17 | `ui/src/Downloading.tsx:83`, `AddModel.tsx:66,69`, `engines.ts:55` | Raw `job.engine` and `needs.engine` in text ("fastflowlm", "futo-transcribe.cpp") | Raw names in Downloads and in "Needs the … engine" |

### API response types that would need extending (instead of growing U1-U15)

- `/juiced/engines` installable and installed rows (`supervisor/engines.rs:251-316`, `engines.rs:316-376`) should carry the engine descriptor: display name, purpose, served operations and tasks, accepted model formats, kind (binary package or Python environment), license, upstream repository, and per-backend hardware requirements (`gpu_target`, minimum driver, CPU ISA, NPU). Most of these already exist as `EngineInfo` (`engines/catalog.rs:39-53`), `Build` (`:107-122`), `engine_use` and `engine_note` (`barista/tools/inspect.rs:738-770`) and inventory display names.
- `/models/{m}/options` and `/juiced/context` (`supervisor.rs:2634`, `supervisor/state.rs:601`) send `provider` as a free string. The UI should treat it as opaque and receive a list of editable field groups from the service rather than branch on the provider (U4, U5).
- `/system-info` `backends[]` (`hardware/backends.rs:555-640`, seeded from `catalog-design/inventory.json` `native_recipe_migrations`) is keyed by recipe and never by engine. The UI joins the two through U1 and U2.
- `/juiced/library/search` quant rows carry `engine`. The filter values (U6) and fit rules (U8) should come from the engine descriptor.
- The model catalog (`supervisor/discovery.rs:444`) should carry engine, backend and build tag for display. Today it carries only `recipe`.

### Touch points to add a new engine (for example SGLang)

Service, as seen for ds4 and vLLM:
- `config.rs:266-292` (`Provider`), `:307,:327` (`implementation_id` and parse)
- `engines/catalog.rs:18-35` (`Engine`), `engines/catalog/llm.rs` or `media.rs` (`EngineInfo` row and `Build` pins, uv locks under `catalog/locks`)
- `catalog-design/inventory.json` `native_recipe_migrations` (hardware support rows and display name), or supplemental rows in `hardware/backends.rs`
- `engines/models.rs:173` (format → engine candidates) and `:1265` (profile adapter)
- `runtime_arguments.rs:332,663,912,1033` (argument arity and handling), `launch_plan.rs:330,614,699`
- `supervisor/discovery.rs:163` (provider → recipe), `supervisor.rs:3880,4193`, `supervisor/engines.rs:1136` (engine special cases)
- `barista/tools/inspect.rs:738-770` (Barista's engine descriptions)
- docs and API parity inventories

UI (today): U1, U3 (if new backends), U4, U5 (if it has settings), U6, U7, U8 (GPU-only), U9 (checkpoint engine), U10 (NPU engines), U11, U13-U15 (new tasks), U17.

## 5. UX gaps and inconsistencies (question 4)

G1-G10 are ranked by impact. G11 onward are lower.

**G1. The Settings tab is broken for 8 of 16 engines.** `profiles.ts:2` whitelists 9 providers. The service also sends `vllm`, `ds4`, `onnxruntime`, `acestep`, `thinksound`, `trellis`, `openmoss` and `thenoise` (`config.rs:278-291`). `parseModelOptions` (`profiles.ts:20`) and `parseModelContext` (`profiles.ts:28`) throw "The model launch settings are invalid. Refresh before saving a profile." This was verified with `bun -e` for vllm, ds4, onnxruntime, acestep and thenoise. The error renders at `ContextInspector.tsx:128`. The fixture models `fixture.music` (acestep) and `fixture.mesh` (trellis) exist (`scripts/fixture.ts:237-238`), but no e2e test opens their Settings.

**G2. Engines can't be removed from the Engines page.** Installed chips have no action (`Backends.tsx:64-66`). Removal lives in three other places with different granularity:
- Storage › Reclaim space, per package, titled "llama.cpp vulkan" with no version (`supervisor/storage.rs:262-268`, `storageData.ts:94` "Unused engine")
- Barista `juiced_uninstall_engine`, by engine and backend (`barista/tools/maintain.rs:65-80`)
- native `POST /uninstall`, which removes every package of an engine and backend (`supervisor/engines.rs:1382-1492`; `native_api.rs:2032`)

After an update the old build stays as a second chip with the same backend label (`engines.ts:98-107`), with nothing to remove it. Storage reclaim appears to cover only runtime packages (`supervisor/storage.rs:250`). I found no reclaim path for Python environments (vLLM).

**G3. Updating an engine does not move models to the new build.** "Update X" installs the new pin (`Backends.tsx:57`). Each model then has to be switched one at a time, unloaded, in Settings with Advanced on (`Models.tsx:311,342`; `RuntimeInspector.tsx:27,45`). There is no bulk "move N models to the new build" step and nothing on the Engines page saying which models still use the old one; chips show only a count (`Backends.tsx:64`). For environment engines (vLLM CUDA/ROCm) the runtime switch can't work: `/juiced/runtime-packages` lists only packages, and environment models have no `runtime_package`. The inspector reads "Current: Set by the registration", then "No other installed engine fits this model. Install one from Backends & hardware." (`RuntimeInspector.tsx:42,46`; `supervisor/environments.rs:59-90` lists environments only in `/juiced/engines`).

**G4. You can't see which engine and build a model runs.**
- Model rows show task names and quant only (`Models.tsx:258`).
- Overview shows policy, worker, check and quants (`Models.tsx:313-337`), but no engine.
- The engine appears only under Settings › Advanced › Engine "Current" (`RuntimeInspector.tsx:42`).
- The catalog's `recipe` field is unused for display.
- No engine filter exists on Installed.

**G5. Engine metadata is duplicated, and the gaps show.** Four copies exist: U1, U7, `barista/tools/inspect.rs:738`, and `inventory.json`. Two effects, verified with `bun -e` on `engineGroups`:
- acestep.cpp, thinksound.cpp, trellis.cpp, openmoss and thenoise show their raw id with no purpose.
- With Show all on, their hardware rows form a second group, for example "ACE-Step · No installer yet", with a "Vulkan: no-installer" chip, beside the installable `acestep.cpp` Vulkan chip (`engines.ts:108-123`).

**G6. Install progress and errors are fragile.**
- The Engines page keeps a failure only in component state (`Backends.tsx:22`). `engineGroups` ignores failed jobs (`engines.ts:91` uses `activeJob`), so after navigating away the failed chip is plainly installable again.
- The error is a raw code in parentheses (`engines.ts:55`; `supervisor/engines.rs` stores `&'static str` codes such as `engine_size_limit`).
- Failed engine rows in Models › Downloads have no actions (`Downloading.tsx:71`) and stay until restart (16 retained jobs, `supervisor/engines.rs:12`).
- The Downloads tab count leaves out engine jobs (`Downloading.tsx:104` passes no engine jobs; `App.tsx:139,150`).
- The service allows one install at a time (`supervisor/engines.rs:93-100`, `engine_install_busy`), but other chips stay clickable (`Backends.tsx:57` disables only when offline).
- Engine installs can't be cancelled (no route; Barista's tool says so, `barista/tools/acquire.rs:173`).
- Engine installs live under Models › Downloads, not on the Engines page.

**G7. Hardware requirements are hidden.** Reasons appear only in a hover `title` (`Backends.tsx:67`), and the help says "Hover a build to see why" (`Backends.tsx:41`), which doesn't work on touch. Available builds don't say what they target, for example ROCm gfx1150 build, CUDA compute capability, needs AVX-512, or "installs a Python environment, first load compiles kernels" (`barista/tools/inspect.rs:762-770` already has that note). The ★ recommended build is explained only in a tip (`Backends.tsx:37`).

**G8. Task coverage differs page to page.**
- Models service chips: 5 tasks (`domain.ts:133`).
- Discover types: 8 (`libraryData.ts:83`).
- Test services: 7 (`ServiceTest.tsx:15-24`).

As a result, classify and rerank (ONNX Runtime) have no test panel, and audio generation, 3D and classify models have no task label or filter on Installed.

**G9. FastFlowLM runs as a parallel product path.**
- It has its own routes and add flow (`FindModels.tsx:224-231,382-391`).
- Its downloads are not in Models › Downloads (`Downloading.tsx` reads only library pulls, artifacts and engine jobs).
- Non-chat checkpoints are hidden (`libraryData.ts:123`; still open from November).
- Discover's engine filter lists only 4 engines plus FLM (`libraryData.ts:85`; `FindModels.tsx:280`).

The `thenoise` special case (`FindModels.tsx:266`) shows the same pattern starting for checkpoint engines.

**G10. Navigation and copy don't connect engines and models.**
- Engine management is under "Engines & hardware" (`App.tsx:28`), next to Storage, where engine removal actually lives.
- Engine choice for a model is under Models › inspector › Settings › Advanced.
- RuntimeInspector still says "Backends & hardware" (`RuntimeInspector.tsx:46`).
- The Engines help says "Choose an engine for a model in its Settings while it's unloaded" without mentioning Advanced (`Backends.tsx:37`).
- There is no link from an engine chip to the models that use it, and none from a model to its engine.
- `worker_exited` says "Review its launch configuration" (`Models.tsx:38`), with no link to that model's logs. Logs filter by model only inside Diagnostics (`Diagnostics.tsx:213`).
- The Engines page has no inspector or detail view, which breaks the console's "detail in one side inspector" principle (`.agents/work/console-parity.md`, Principles).

Lower impact:
- G11. Engine-specific settings exist only for llama.cpp (launch and Tune), sd.cpp (image defaults) and FUTO (ASR options) (`ContextInspector.tsx:134-135`). Whisper, Parakeet, Moonshine, Kokoro and vLLM have none, although vLLM has launch arguments the service parses (`runtime_arguments.rs:332,663`).
- G12. Recipes are invisible as a set and llama.cpp-only. There is no list of which models get tested arguments, and no per-engine recipes.
- G13. There is no "engine updates available" notice. Pins move only with Juiced releases, and the Engines page shows "Update" chips with nothing on Dashboard or the sidebar. Models › Check for updates covers Hugging Face weights only (`Models.tsx:185-196,229`).
- G14. Fit labels assume llama.cpp-style CPU offload for every engine except `gpuOnly` (`libraryData.ts:141-161`). New GPU-only engines would be labelled wrongly.
- G15. `supportedFormats` copy is stale (`AddModel.tsx:13`).
- G16. The import-bundle dialog asks for a path on the service host (`InstalledRuntimes.tsx:39-41`). This is fine for operators, but it is a third install path next to managed installs and Storage, with different wording ("runtime", "bundle", "engine").

## 6. Features outside "running models" (question 5, inventory only)

Service:
- Barista operator assistant: `service/src/barista.rs` (534 lines), `barista/tools.rs` (1116), `barista/tools/{acquire,check,configure,explain,inspect,maintain,tune,verify}.rs`, `barista/docs.rs`, `barista/handles.rs`, `barista/skills.rs` plus 10 skill files in `barista/skills/*.md` (cache-check, compare-variants, connect-client, diagnose-slow, engine-choice, find-and-run-model, free-disk, how-to, increase-context, setup-voice), and assets `barista/assets/{object-check.png,speech-check.wav}`.
- Barista routes: `GET/POST /juiced/barista`, `POST /juiced/barista/tools/call`, `POST /juiced/barista/handles/{handle}` (`http.rs:384-387`). Settings live in `supervisor/barista.rs`, and the model role is `juiced-assistant` (`barista.rs:25`).
- About 35 Barista tools (`juiced_help`, `juiced_docs`, `juiced_set_*`, `juiced_load`/`unload`, `juiced_search_models`, `juiced_download`, `juiced_add_model`, `juiced_install_engine`, `juiced_uninstall_engine`, `juiced_wait_job`, `juiced_cancel_job`, `juiced_remove_model`, `juiced_delete_files`, `juiced_forget_sessions`, `juiced_pause_service`, `juiced_restart_model`, `juiced_status`, `juiced_hardware`, `juiced_list_*`, `juiced_requests`, `juiced_logs`, `juiced_storage`, `juiced_cache`, `juiced_connections`, `juiced_test_model`, `juiced_benchmark`, `juiced_fit`, `juiced_inspect_repo`, `juiced_create_api_key`).
- MCP gateway `POST /mcp` (`compat.rs:133,371,432,1258-1271`; `protocols.rs:1187-1240,1683`), with tools `lemonade_list_models`, `lemonade_chat`, `lemonade_complete`, `lemonade_embed`, `lemonade_transcribe_audio`, `lemonade_generate_image`, `lemonade_docs`. It is listed as a protocol (`http.rs:1733`), gated by protocol access (`protocol_access.rs:91,221`), and advertised by `connect.rs:169`. These are inference tools for MCP clients, not agent features inside Juiced.
- Tool-call passthrough in OpenAI, Anthropic and Ollama translation (`protocols.rs:357-389,639,777`). This is part of serving models, listed only for completeness.

Console:
- `ui/src/Barista.tsx` (375 lines): panel, setup, invite (`App.tsx:17,68-74,161-163,210`).
- `ui/src/baristaTools.ts` (307): system prompt, tool loop, step labels.
- `ui/src/barista.css`.
- Tests: `ui/test/baristaTools.test.ts`, `ui/e2e/barista.spec.ts` (507), `ui/e2e/barista-scenarios.spec.ts` (277).
- Eval harness: `ui/scripts/barista-eval.ts` (210), `ui/scripts/barista-eval/tasks.json` (2053).
- Connect › Protocols shows the MCP URL and client config (`connectData.ts:1,74,97,108,135`).

Docs: `docs/guide/barista.md`, `juiced/BARISTA.md`, `docs/api/mcp.md`, plus mentions in `docs/README.md`, `docs/api/juiced.md`, `docs/guide/cache.md` and `docs/guide/diagnostics.md`. Ledger: `.agents/work/barista-tools-design.md`.

## 7. Prior findings: status

From `.agents/work/ux-audit-2026-11.md`:

| Item | Status now | Evidence |
| --- | --- | --- |
| Discover filters apply to the fetched page only | Partly open. Search and filters query the service and Show more follows `next_cursor`, but Hardware and Size still filter fetched pages ("N of the first M models match") | `FindModels.tsx:198,268,273` |
| FastFlowLM non-chat checkpoints hidden | Open | `libraryData.ts:123` |
| Picker search has no publisher or repo field | Open | `modelPicker.ts:46` |
| Storage says "unused" for Not added files | Fixed (kinds "Not a model", "Unused engine") | `storageData.ts:94` |
| Complete pull whose add failed has no retry | Fixed (Retry in Discover detail) | `FindModels.tsx:393` |
| No NPU suggestion in Discover | Likely open (suggestions come from the catalog; FLM results join only when searching) | `FindModels.tsx:193-196` (not run) |
| Threads and Prompt threads read "Engine default" | Not rechecked; the fallback text is still at `modelSettings.ts:70` | `modelSettings.ts:69-70` |
| Read-only caches can only be Disabled; scan failures retry with no button; upload panel keeps one Install step | Not rechecked | — |
| Release notice pages stop at v0.11.4 | Operations, outside the console | — |

From `.agents/work/console-parity.md`:

| Item | Status now | Evidence |
| --- | --- | --- |
| Acceptance checkboxes | All still unchecked; the ledger is superseded by drop-in-replacement.md | `console-parity.md` Acceptance |
| "Backends: … install" | Done for install. No update or remove flow (G2, G3) | |
| "Detail in one side inspector" principle | Not applied to engines (G10) | |
| Split GGUF and mmproj upload or import refused | Probably fixed: `AddTarget` has `parts` and `projector` | `AddModel.tsx:10` (not run) |
| Real AMD NPU check; `transcription_rejected` 400 mapping | Not rechecked | — |

## 8. Suggested direction (not a plan)

1. One engine descriptor from the service on `/juiced/engines`: name, purpose, tasks, formats, kind, hardware needs per build, notes. Delete U1, U7, U8 and U11, and have Barista read the same source.
2. Make the UI treat `provider` as opaque and render settings from service-declared field groups. This fixes G1 and removes U4 and U5.
3. An engine detail inspector on the Engines page: builds with versions, sizes and models using each; Install, Update with a "move models to the new build" step, and Remove for unused builds. Environments included.
4. Show the engine and build on model rows and in Overview, with links in both directions.
5. One task list shared by Models chips, Discover and Test services.
