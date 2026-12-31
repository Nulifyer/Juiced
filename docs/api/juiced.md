# Inspect and manage Juiced

Use native discovery to inspect the server. Use the browser console for routine
mutations so you can review progress, dependencies, and reload consequences.
Operator controls require the admin credential when configured.

## Read the server state

```bash
curl --fail-with-body http://localhost:8080/v1/juiced/state
curl --fail-with-body http://localhost:8080/v1/juiced/catalog
curl --fail-with-body http://localhost:8080/v1/juiced/capabilities
curl --fail-with-body http://localhost:8080/v1/juiced/protocols
```

The operator catalog includes disabled registrations. Each entry has a
`vision` boolean. It is `true` when the model's llama.cpp launch binds a vision
projector (`--mmproj`), so `/v1/chat/completions` accepts `image_url` content
parts for it. It is `false` for other engines, for models without a projector,
and for models under a protected request profile, which accepts text parts
only. Juiced forwards chat request bodies to the worker unchanged; the 2 MiB
JSON request limit includes any images. Consumer discovery at
`/v1/models` includes only enabled available models. Native capabilities report
declared operations, component status, selected execution, and unknowns.

`/.well-known/juiced.json` points clients to native discovery. Its `auth` object
says whether `read`, `inference` and `operator` routes are `open` or need a `key`.
Its `credential` object describes the key sent with the request: `presented`,
`accepted` and the `authority` it grants (`read`, `inference`, `operator` or
`null`). An open deployment ignores keys, so a mistyped key shows
`accepted: false` there instead of failing later. When every route needs a key,
this file needs one too, and a `401` is the answer.

## Discover models for a client

A client that registers chat models needs one request:
`GET /v1/models?service=chat` (read key). It lists enabled, downloaded chat models
with the fields below. Without `service` it lists every enabled model and each
alias. `GET /v1/juiced/catalog` carries the same fields for every registration,
disabled ones included, plus operator details; it is the operator view. Check
`discovery_schema_version` (currently `1`) before parsing;
`/.well-known/juiced.json` and `GET /v1/juiced/capabilities` carry the same
number. Fields not listed here are operator details and may change.

| Field | Meaning |
| --- | --- |
| `id` | Exact model ID for inference requests |
| `operations` | Served APIs; a chat model lists `chat/completions` |
| `policy`, `downloaded`, `loaded`, `state` | Usable now: not `disabled`, weights present; `loaded` says whether a worker is running |
| `context.per_request_tokens` | Tokens one request can use. Same value as `context_length` |
| `context.per_request_source` | `observed` (the running engine reported its slot size), `applied` or `configured` (computed from the launch settings the way llama-server sizes slots), `declared` (the engine sizes the context itself; this is the training context split by slots, and `--fit` may lower it), or `null` (unknown) |
| `context.declared_tokens`, `configured_tokens`, `configured_slots`, `kv_unified` | Training context, the `--ctx-size` total budget, the slot count and whether slots share one cache |
| `context.observed_per_request_tokens`, `observed_slots` | What a loaded llama.cpp worker reported on `/props`; `null` otherwise |
| `max_output_tokens` | Present only when the launch sets `--predict` |
| `vision` | `true` when image input is accepted (`image_url` parts) |
| `thinking.supported` | `true` when the template has a reasoning switch or starts the reply in a reasoning block; `null` with reason `template_renders_reasoning_only` when it only renders earlier reasoning, which does not show the model reasons; `false` when it has no reasoning markup |
| `thinking.request_control` | The request field the template reads: `chat_template_kwargs.enable_thinking` (boolean; top-level `enable_thinking` and `thinking: {"type": "disabled"}` also work), or `reasoning_effort` (top-level; llama-server copies it into `chat_template_kwargs.reasoning_effort`, and either place works). `reasoning_effort` sets how much the model reasons; on templates such as gpt-oss it cannot turn reasoning off |
| `thinking.request_values` | `[false, true]` for `enable_thinking`. For `reasoning_effort`, the same levels as `effort_levels`, else `null`. A template that echoes any string lists every level llama.cpp probes, not only those the model was trained on |
| `thinking.choices` | Every way to ask this model to think, as one list to show in a menu. Each entry has a `value` (`none` for off, `on`, or a level) and a `request` with the fields to add to a chat completions request. Empty when there is nothing to choose, and on an alias that holds its requests to one level. `null` when it is unknown whether the model thinks. Absent on engines other than llama.cpp and ik_llama.cpp |
| `thinking.default_choice` | The `value` a request gets when it says nothing about thinking, or `null` when that is unknown |
| `thinking.effort_levels` | The `reasoning_effort` levels the model has, also on models whose `request_control` is `enable_thinking`. `[]` when it has none, `null` when they are not known yet |
| `thinking.effort_levels_source` | `engine` (the running engine reported them), `remembered` (the engine reported them the last time a model with this chat template ran) or `template` (the model never ran, and its chat template refuses all other levels). `null` when no levels are known |
| `thinking.effort_levels_reason` | Why `effort_levels` is `null`: `never_loaded` until the model's first load, or the same reason as `thinking.reason` |
| `thinking.default` | `on` or `off` from the launch settings; else `on` for `enable_thinking` (llama-server enables it unless told otherwise) and for templates that start the reply in reasoning; else `null` |
| `thinking.default_level` | The level Juiced uses when a request doesn't choose one, or `null` when none is saved. Absent on engines that can't use one. See [set request defaults](#set-request-defaults) |
| `thinking.recipe` | A tested thinking level for this model, as `level`, `reason` and `evidence`. It applies while `default_level` is `null`; absent when there is none |
| `speech` | On speech-to-text models with known limits, `max_seconds` (the longest clip) and `languages` (codes it knows); absent otherwise |
| `default_language` | On speech-to-text models that take a language, the language Juiced uses when a request names none; absent when it is detected |
| `default_voice` | On text-to-speech models, the voice Juiced uses when a request names none; absent when none is saved |
| `saved_voices` | On text-to-speech models, the names clients may send as `voice`, with what each stands for; absent when there are none |
| `embedding_dimensions` | On embedding models, how many numbers a vector has, from the model file; absent when unknown |
| `tool_calls.supported` | `true`, `false` or `null` |
| `thinking.source`, `tool_calls.source` | Evidence: `engine_template_caps` or `engine_chat_template` (the loaded engine), `gguf_chat_template` (the weights' chat template), `launch_chat_template`, `launch_arguments` or `operations`; `reason` explains a `null` |
| `labels` | Native labels derived from the same evidence: `chat`, `embeddings`, `transcription`, `tts`, `image`, `vision`, `reasoning`, `tool-calling` |
| `capability_contract` | The native contract entry, including `limits.per_request_context_tokens` and `features` (`tools`, `vision`, `reasoning`: `"declared"`, `false` or `null` for unknown) |
| `resident_bytes` | Memory reserved against the model budget while loaded. An unloaded model shows the reservation its next load takes; it is not the size on disk |
| `measured_memory` | In the catalog, while the model's engine runs: the memory it holds now, at most a few seconds old. `process_bytes` is ordinary memory, `gpu_bytes` the GPU's own memory, `gpu_shared_bytes` system memory the GPU uses and `npu_bytes` NPU buffers. `total_bytes` adds all but the NPU's. `gpu_bytes` and `total_bytes` are `null` when the driver doesn't say, as for NVIDIA GPUs inside a container |
| `loading_started_unix_ms` | While `state` is `loading`, when the engine process was started; absent otherwise |
| `last_load_ms` | How long the last successful load of this model on its current engine took, in milliseconds. Kept in memory until the service restarts; absent before the first load |
| `forced_load` | While a load forced past a prediction runs: `reasons` (`memory_estimate`, `engine_support`), `reservation_bytes`, `free_bytes` (budget left when it was forced) and `forced_at_unix_ms`; `null` otherwise |
| `engine_support` | When this model's engine build refused its architecture, or this model as it is set up now, before; see [load past a prediction](#load-past-a-prediction). `null` otherwise |

Context is never a naive division of the launch total: llama-server pads the total
to 256 tokens, divides it between slots unless the cache is unified, pads again and
caps the result at the training context. For example `--ctx-size 1000 --parallel 3`
gives 512 tokens per request, not 333.

## Set request defaults

`POST /v1/models/{model}/request-defaults` saves what Juiced fills in when a
request leaves it out. It needs operator authority, applies from the next request
and never restarts the model. Send only the keys to change; `null` clears one.

| Key | Models | Values |
| --- | --- | --- |
| `thinking` | Chat models on llama.cpp and ik_llama.cpp | A thinking level such as `low`, or `none` for off |
| `language` | Speech-to-text models on whisper.cpp and llama.cpp | A two- or three-letter code such as `en`, or `auto` |
| `voice` | Text-to-speech models | A voice of the model, a saved voice, a blend such as `af_sarah.4+af_nicole.6`, or a description on OpenMOSS models |
| `voices` | Text-to-speech models | Saved voices to add or change as `{"name": "voice"}`; a `null` value removes one and the others stay. Up to 32. A saved name such as `alloy` takes the place of OpenAI's voice of that name |

```bash
curl --fail-with-body http://localhost:8080/v1/models/your-model-id/request-defaults \
  -H 'Content-Type: application/json' \
  -d '{"thinking":"low"}'
```

A request that names a level, a thinking switch, a language or a voice keeps its own.

Without a saved level, a model's [recipe](../guide/settings.md#recipes) can supply
one. A recipe can also add sampler values to a chat or responses request that sets
none of `temperature`, `top_p`, `top_k`, `min_p`, `typical_p`, `repeat_penalty`,
`repetition_penalty`, `presence_penalty`, `frequency_penalty`, `mirostat` or
`samplers`.
`model_defaults.request_sampling` in `GET /v1/models/{model}/options` holds those
values, and `"juiced_defaults": false` turns both off.

`GET /v1/models/{model}/options` returns the saved values as `request_defaults`.

It also describes each launch setting the model can save, so a client needs no list
of its own. llama.cpp, ik_llama.cpp, image and asr4all models have them in
`launch_fields`; other engines in `engine_settings.schema.fields`. A field has a
`key`, `label`, `help` and `kind`, its limits or `choices`, a `tier` of `common` or
`advanced`, and an `effect`, which is `reload` for all of them: the new value needs a
reload.
A model that can't use a default answers `400` with
`thinking_default_unsupported`, `language_default_unsupported` or
`voice_default_unsupported`. A Kokoro voice that isn't in the model's voice pack
answers `voice_unknown`.

The catalog response carries a top-level `revision` and a weak `ETag`. Both change
when a model is added or removed, its policy, options or load state change, or an
alias changes. Send `If-None-Match` with the last `ETag` to get `304 Not Modified`
when nothing changed. `GET /v1/models` and `GET /v1/juiced/capabilities` use the same
revision.

`GET /v1/juiced/context?model=MODEL_ID` (read key) gives the same `per_request_tokens`
and `per_request_source` for one model, loaded or not, plus the engine observation.
Operator credentials also see the worker process details.
The [capability contract](https://github.com/Nulifyer/Juiced/blob/main/juiced/CAPABILITIES.md) defines fields and their
limits. Unknown or unrecorded qualification is not a successful test.

### Load past a prediction

`POST /v1/load` (operator key) takes `{"model": "MODEL_ID"}` or
`{"model_name": "MODEL_ID"}`. Juiced can refuse a load before it starts for two
predictions:

- `503 resident_budget`: the model's reservation does not fit the memory budget
  after evicting idle models. This is Juiced's estimate, not a measurement.
- `422 engine_unsupported_model`: the installed engine build refused this model's
  architecture, or this model with its current files and arguments, before. The
  same code answers the load that sees a llama.cpp, ik_llama.cpp or mistral.rs
  worker exit with such an error in its log.

Add `"load_anyway": true` to load regardless of either prediction. Juiced logs a
warning, reserves past the budget if needed, and sets the model's `forced_load`.
It still refuses a Disabled model, missing weights, the protected host memory
pool (`host_memory_exhausted`) and a slot mismatch.

A model's `engine_support` object describes the recorded refusal:

| Field | Meaning |
| --- | --- |
| `engine`, `display`, `backend`, `package`, `version` | The engine build that refused, as installed |
| `architecture` | `general.architecture` from the GGUF header, or `null` |
| `kind`, `detail` | `architecture`, `tensor_type`, `missing_key`, `missing_tensor`, `tokenizer` or `argument`, and the name the engine printed |
| `log_line`, `model`, `failed_at_unix_ms` | The engine's log line, the model that failed and when |
| `message` | The sentence the console shows |
| `update` | `{tag}` of the build this version of Juiced comes with, when it is newer than the one that refused, or `null` |
| `alternatives` | `[{engine, display, installed}]` other engines that read the same files |

Refusals are kept in `engine-support.json` in the configuration folder, at most
256 of them. An `architecture` refusal is kept per engine package and
architecture and answers for every model of that architecture. The other kinds
are kept per engine package and model, and stop applying once the model's files,
arguments, tuning or companions change. Installing a build of the same engine and
backend clears them, and so does a successful `load_anyway`.

## Set an alias

An alias is a second name for a model. `GET /v1/juiced/aliases` lists them with a
`revision`. `POST /v1/juiced/aliases` creates, changes or removes one. Both need
operator authority.

| Key | Values |
| --- | --- |
| `alias` | The name clients send as `model` |
| `target` | A registered model, or `null` to remove the alias |
| `thinking` | A thinking level such as `low`, or `none` for off. Leave it out to keep the saved level; `null` clears it |
| `expected_revision` | The `revision` you last read. A stale one returns 409 |

```bash
curl --fail-with-body http://localhost:8080/v1/juiced/aliases \
  -H 'Content-Type: application/json' \
  -d '{"alias":"quick","target":"your-model-id","thinking":"low","expected_revision":0}'
```

An alias's level replaces any level, thinking switch or thinking budget in the
request. Requests that use the model's own name aren't affected. The level needs a
chat model on llama.cpp or ik_llama.cpp with thinking levels; another target returns
400 `thinking_default_unsupported`. Pointing the alias at a model that can't use the
level clears it.

## Read operational inventories

| Endpoint | Contents |
| --- | --- |
| `GET /v1/juiced/devices?recipe=llamacpp&backend=cpu` | Devices for the selected recipe/backend; choose an installed variant for accelerator enumeration |
| `GET /v1/juiced/execution?model=MODEL_ID` | Selected profile, available profiles, and compatibility |
| `GET /v1/juiced/preparation` | Retained legacy job records; `?id=` reads bounded output and `?cache=1` lists retained weights. Producer planning/creation/resume is retired with HTTP410 `feature_retired` |
| `GET /v1/juiced/transfers` | Acquisition jobs and their state |
| `GET /v1/juiced/cache` | Cache settings, snapshots, and operational state |
| `GET`/`POST /v1/juiced/cache/sessions` | The conversation cache: settings, per-model mode and slots, and up to 256 saved states (operator). `POST` takes `configure`, `forget` or `retain` |
| `GET /v1/juiced/admission` | Pending work, reservations, allocations, and uncertain termination |
| `GET /v1/juiced/requests` | Bounded request metadata for diagnostics; `?limit=N` (1 to 1000, default 128) |
| `GET`/`POST /v1/juiced/requests/capture` | Opt-in body capture state; `POST {"enabled":true}` turns it on (operator) |
| `GET /v1/juiced/requests/{id}/capture` | The captured request and response bodies of one request (operator) |
| `GET /v1/juiced/state` | Version, resources (`measured_memory_bytes` is what the running engines hold together, `null` when one is unknown), residency, v0.9.2 adoption and `release`: `check` (the release check is on), `current`, `latest` (the newest published tag or `null`), `url`, `checked_at_ms` and `newer`. With the check off, `latest` is `null` |
| `POST /v1/juiced/release` | `{"enabled": false}` turns the daily GitHub release check off and saves `release_check` in `config.json`; `true` turns it on. Returns `{"release": ...}` |
| `GET /v1/system-stats` | CPU, memory, GPU and NPU use. A GPU's `gpu_percent` is `null` with `utilization_source: "amdgpu-sysfs-unverified"` while an AMD GPU has reported only 100% busy since the service started, because some integrated GPUs report 100% while idle. When ROCm processes are using such a GPU, `gpu_percent` is instead the share of compute units they occupy, with `utilization_source: "amdkfd-compute-units"` |
| `GET /v1/health` | Liveness plus `version`, `model_loaded`, `all_models_loaded` (one entry per running worker with `model_name`, `type`, `recipe`, `status`, `pid`, `context_length`), `max_models` and `pinned_models` per model type |

Each `GET /v1/juiced/requests` record carries `id`, `model`, `operation`,
`outcome`, `status`, `elapsed_ms`, `queue_wait_ms`, `completed_at_ms` (Unix
milliseconds), and the engine-reported `input_tokens`, `output_tokens`,
`prompt_tokens_per_second` and `decode_tokens_per_second`; unknown values are
`null`. Engines that report prompt reuse add `cached_tokens` and
`prompt_processed_tokens`. A chat or completion record adds `context_tokens`, the
tokens one request could hold on the engine that served it (llama-server's slot
`n_ctx`, or the context length a vLLM or SGLang worker was launched with), when
Juiced knows it. `filled` lists what Juiced added because the request left it out:
`thinking` (a level) and `sampling` (sampler values); it is absent when nothing was
added. Prompt-cache requests add `session_cache` with its
`path`, `slot`, and `restore_ms` when restored. `path` says what happened:
`restored` (Juiced loaded a saved state first), `slot-hit` (the engine still
held the start of the prompt: the same conversation, or at least 64 reused
tokens), `cold` (the engine read the whole prompt) or `bypass` (the request set
`"cache_prompt": false`). Juiced sets `slot-hit` and `cold` from the engine's
`cached_tokens` once the request completes. `protocol` names the sender: `openai`, `ollama`, `anthropic`,
`automatic1111`, `mcp`, `realtime`, `wyoming`, `console` (the Juiced console,
detected by `Sec-Fetch-Site: same-origin`), `internal` (checks and Tune) or
`native` (other Juiced routes). `key_name` is the API key's name, or
`LEMONADE_API_KEY` / `LEMONADE_ADMIN_API_KEY` for environment keys, and `null`
without a key. Records are newest first. The service keeps the last 1000 records
or 7 days, whichever is less, in `request-history.json` in the configuration
directory, so history survives a restart. Request IDs continue after restored
ones. A record with `"captured": true` has a capture.

Each `GET /v1/juiced/cache/sessions` row carries `session` (a digest, never
text), `kind`, `protocol`, `model`, `principal`, `state`, `bytes`,
`last_used_unix_ms`, `retained`, `expires_unix_ms` and `execution_current`:
`true` when the running worker can restore the state, `false` when it was saved
under other engine settings, and `null` while the model is not loaded. Juiced
deletes saved states on its own in these cases, and never a `retained` one:

- A later turn of the same conversation was saved.
- A newer state from the same client, API and model opens with the same text,
  that text is at least nine tenths of both requests and at least 1024 bytes,
  and the older state came from a single request that nothing continued.
- The model's worker started and the state was saved under other engine
  settings. This waits until a running Tune finishes.
- The state was unused for `retention_days`, or a budget needed its space.
- The model was removed.

A request restores a saved state of the same client, API and model when the
state is an earlier turn of the same conversation, or when the two start with
the same text, the shared text is at least 1024 bytes, and reading it again
would take at least twice as long as the restore. The shared text may end
inside a message.

Inference requests accept `X-Juiced-Cache: no-store`. The request reuses the
slot and saved states but its own state is not saved. Any other value, or the
header twice, returns `400 invalid_cache_directive`. `X-Juiced-Session`,
`X-Juiced-Session-Id` or `X-Juiced-Thread-Id` names a conversation; a new name
also restores a named conversation that starts with the same text.

Requests the service sends itself for model checks, Tune trials and Barista test
prompts are never saved. Their request records have `session_cache.key: null`.
States with `principal: "juiced-internal"` come from earlier versions and are
deleted at startup.

Capture is off by default, memory only and operator only. While on, the service
keeps the last 20 requests' bodies, each capped at 64 KiB. Each capture has
`request` and `response` parts with `text` (null for binary bodies), `bytes`,
`truncated` and `assembled` (true when a streamed reply was reassembled into
`content`, `reasoning` and `tool_calls` text). Turning capture off deletes every
capture; a restart turns it off. Captures never reach disk, logs or metrics.

Admission observations include `physical_slots` for requests with an observed
native slot inventory. Each record binds a worker generation to its inventory,
unique claimed slot IDs and pending count. Nested cache-state and inference
tickets share a physical claim; their memory charges remain distinct. An expired
wait for these slots returns `execution_slots_busy`. Protected or leased paths
reject missing inventory with `execution_slots_unknown`; conflicting observations
use `execution_slots_changed`. Unprotected legacy requests without an inventory
retain the backend's existing behavior and have no qualified slot claim. These observations do not qualify memory peaks or latency.

URL-encode model IDs in query parameters. Request metadata is not a stored
conversation API. The default native port for a source build is `13305`.
The Juiced container explicitly uses `8080`.

## Storage

`GET /v1/juiced/storage` (read key) reports every store Juiced writes or reads.
`?summary=1` returns only `volumes`, `warnings` and `settings` without measuring
directories, for frequent polling. The full view:

```text
{
  "schema_version": 1, "summary": false, "revision": "9f3c0d2a41b7e655",
  "settings": {"reserve_bytes": 2147483648, "low_space_bytes": 21474836480},
  "volumes": [{"path": "/data", "paths": ["/data", "/data/artifacts"], "roles": ["data", "models", "session_cache"],
               "total_bytes": 0, "available_bytes": 0, "used_bytes": 0, "read_only": false, "low": false}],
  "warnings": [{"code": "low_space", "path": "/data", "available_bytes": 0, "message": "..."}],
  "categories": [{"id": "models", "title": "Model weights", "bytes": 0, "reclaimable_bytes": 0}],
  "models": [{"model": "ID", "id": "model:ID", "bytes": 0, "files": 1, "shared_bytes": 0,
              "read_only_bytes": 0, "removal_frees_bytes": 0, "shared_with": [], "engines": ["package-..."]}],
  "shared": [{"id": "file:PATH", "name": "x.gguf", "bytes": 0, "used_by": ["a", "b"], "quants": [], "read_only": false}],
  "unreferenced": [ITEM], "partials": [ITEM], "engines": [ITEM],
  "npu": [ITEM], "legacy": [ITEM],
  "leftover_files": [{"filename": "job-....part", "reserved_bytes": 0, "reclaimable": false, "message": "..."}],
  "session_cache": {"path": "/data/kv-cache", "bytes": 0, "session_bytes": 0, "snapshot_bytes": 0,
                    "sessions": 0, "budget_bytes": 0, "over_budget": false},
  "other": [{"name": "home", "path": "/data/home", "bytes": 0, "files": 0, "truncated": false}],
  "truncated": false
}
```

Category IDs are `models`, `npu`, `library`, `downloads`, `engines`,
`session_cache`, `config`, `logs`, `legacy` and `other`. Each `ITEM` is
`{"id", "kind", "title", "path", "bytes", "reclaimable", "refusal", "message", "references"}`.
Item IDs are `file:<local inventory id>`, `partial:<job>`, `engine:<package>`,
`npu:<FastFlowLM folder>`, `legacy:cache`, `legacy:prompt-state`, `legacy:config` and `model:<id>`.
`refusal` is one of `read_only`, `not_owned`, `in_use`, `busy`, `active`,
`publication_uncertain`, `install_running`, `pull_running`, `kept` or `not_found`; `references`
names the models or downloads involved. Unreferenced files only come from stores
Juiced owns. Warning codes are `low_space`, `session_cache_over_budget` and
`acquisition_journal_unwritable`.

`POST /v1/juiced/storage/reclaim` (operator key) deletes items with the owning
store's rules. Preview first:

```json
{"items": ["legacy:cache", "file:/data/huggingface/hub/.../x.gguf"], "preview": true}
```

The preview returns `{"schema_version": 1, "preview": true, "applied": false,
"revision", "freed_bytes", "refused", "items": [ITEM]}` and changes nothing. Apply
with the preview's revision:

```json
{"items": ["legacy:cache", "file:/data/huggingface/hub/.../x.gguf"], "expected_revision": "9f3c0d2a41b7e655"}
```

The result is `{"schema_version": 1, "preview": false, "applied", "freed_bytes",
"items": [{"id", "kind", "title", "applied", "freed_bytes", "error"}]}`. Errors:
`storage_revision_required` (400, no revision), `storage_revision_conflict` (409,
storage changed since the preview), `storage_item_refused` (409, an item is still
in use; nothing is deleted) and `invalid_storage_reclaim` (400, 1-64 items).
`model:<id>` disables, unloads and unregisters the model like `POST /v1/delete`,
then deletes the weights only that model used. Read-only library mounts are never
written.

Downloads, engine installs and snapshot saves refuse with HTTP 507
`insufficient_storage` when the target volume would drop below
`storage.reserve_bytes`; the message gives the shortfall. Library pulls and
`POST /v1/pull` jobs are journaled in `/data/acquisitions.json`, survive a
restart and resume from committed bytes; `GET /v1/downloads` and
`GET /v1/juiced/library/pulls` list them again after the restart.

Adding, starting and loading a model verify its files by SHA-256. Juiced reads a
file in full the first time after it starts and
reuses the result while the file keeps the same inode, size, modification time and
change time. It reads a changed file again and refuses a stored file whose
content no longer matches: `artifact_corrupt` or `artifact_hash_mismatch` when
adding, `model_artifact_changed` when loading. An artifact set's
`content_verification: "required-on-acquire"` means every hold of the set
passes this check. Checksums are kept until the service stops; set
`JUICED_REMEMBER_CHECKSUMS=1` to save them in the data folder and reuse them
after a restart.

## Search and download models

`GET /v1/juiced/library/search` lists Hugging Face repositories Juiced can run,
with files on this machine attached. Query parameters:

| Parameter | Meaning |
|---|---|
| `q` | Words to match, at most 128 bytes. Without `q` the list is what is trending. |
| `task` | `chat`, `embeddings`, `transcription`, `tts`, `image`, `audio-generation`, `3d` or `classify` |
| `engine` | `vllm`, `exllamav3`, `onnxruntime` or `thenoise` list original checkpoints for that engine. An engine whose files no Hugging Face filter selects lists by its tag or format, described below. Any other engine lists GGUF repositories. Every row keeps only the files that engine runs. An unknown engine returns 400 `invalid_library_query`. |
| `sort` | `trending`, `downloads`, `likes`, `updated`, `created` or `match`. The default is `match` with `q` and `trending` without; `match` without `q` is `trending`. |
| `size` | Parameter count: `small` (up to 4B), `medium` (4B-14B), `large` (14B-40B) or `huge` (over 40B). Hugging Face filters by its own count, which may describe an adapter or one shard; Juiced drops a row whose stated count (as in the estimate below) or smallest known build lies more than 25% outside the class |
| `fit_bytes` | Keep repositories whose estimated size plus 15% fits this many bytes; repositories without an estimate are left out |
| `limit` | 1-20, default 10. A page holds at most this many entries |
| `cursor` | `page.next_cursor` from the previous page, unchanged. Other query parameters must stay the same |
| `hub=false` | Answer from cached Hugging Face pages and local files only |

Without `engine`, Juiced lists GGUF repositories, or speech models for
`task=transcription`, text-to-speech models for `task=tts` and ONNX classifiers
for `task=classify`. Without `q`, `task=embeddings` merges the GGUF repositories
tagged `feature-extraction` with those tagged `sentence-similarity`, in Hugging
Face's order, and `task=image` lists GGUF repositories tagged `text-to-image`;
with `q` both search every GGUF repository, so a repository published without
the tag is found by name. Without `q` or `engine`, `task=tts`,
`task=transcription`, `task=audio-generation` and `task=3d` also read the
listing each engine for that task uses with an `engine` filter (described
below) and merge those streams with the task's own in Hugging Face's order;
`next_cursor` then holds one resume point per stream. A repository that more
than one stream lists comes from the first engine stream that keeps it, so no
page repeats it, and `engine_note` says how the list was made. A stream that
reaches its read cap sits out the rest of the request, so the merged order
depends on where pages end: with a different `limit`, a row can land a few
places earlier or later. While a page holds no row yet, it reads up to nine
pages of each engine stream instead of three. Once every engine stream is
exhausted, a page that reads its whole budget of the task's stream without
reaching `limit` ends the list, and so does a page that exhausts the engine
streams and finds nothing: `next_cursor` is null and `engine_note` adds how
many more repositories Juiced read without finding a page of models it runs. A
listing without
`q` leaves out repositories no Juiced engine runs, such as a text-to-speech GGUF
outside a known layout; with `q` they stay, with `unsupported: "no_engine"` on
their quants. A GGUF is judged by its own evidence before its repository's
task: its header when read, else the Hugging Face summary when that describes a
model file (a summary with architecture `clip` beside model files describes a
projector and is ignored), else the task. Opening a repository with `repo=`
reads one header from each name series of single-file GGUFs: the file names
with the quantization token removed, so `X-Q4_K_M.gguf` and `X-Q8_0.gguf` share
one read while `X-Encoder-F16.gguf` and `X-DFlash2-BF16.gguf` each get their
own. The other files of a series take the role and evidence of the one read. A
GGUF with `<architecture>.context_length` is a language model, which llama.cpp
runs whatever the repository is tagged. For a speech-recognition repository
(such as `ggml-org/Qwen3-ASR-1.7B-GGUF`) or a classifier, it chats. It takes
audio input in `chat/completions` only beside a llama.cpp audio projector: a
GGUF with `general.architecture` `clip`, `clip.has_audio_encoder` true and an
audio `clip.projector_type` (such as `nemotron_transcribe` in
`mradermacher/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-GGUF`). Such a projector
pairs by its header, whatever its name says. The nvidia and Jmica Nemotron
Transcribe repositories ship a nemo-speech encoder instead (architecture `pee`,
no `clip.*` keys) that llama.cpp can't load, so their builds run as text-only
chat. `/v1/audio/transcriptions` doesn't route to these
models. Cohere Transcribe 2 (`general.architecture` `cohere_asr_v2`, such as
`ggml-org/cohere-transcribe-2.0-nano-GGUF`) is the exception: llama.cpp runs it
only as speech to text, so it serves `/v1/audio/transcriptions` and never chats.
It needs its audio projector; adding it without one returns 409
`audio_projector_required`. A language model whose attention isn't causal
(`<architecture>.attention.causal` false, or `causal: false` in the Hugging
Face summary) writes no text, so it never chats: a cross-encoder reranker tagged
`text-classification`, such as `gpustack/bge-reranker-v2-m3-GGUF`, has the task
`rerank`. When Juiced adds a GGUF, its header sets the endpoint. A
`<architecture>.pooling_type` of 4, or a classifier head on an encoder, serves
`/v1/rerank`; any other pooling serves `/v1/embeddings`. A build of a
`text-ranking` repository with neither is `unsupported: "no_engine"`. A text-to-speech, audio generation or 3D
repository's language model can't serve its task alone. A GGUF whose whole
header names an architecture but no context length, beside language models,
is their companion, such as a speech encoder: llama.cpp loads no model without
one, so it is not listed as a quant, and pulling it returns 422
`library_companion_file`. A GGUF whose header says architecture `dflash` is a
drafter, whatever its name says. A pull reads the header of each file it is
asked for before deciding. On the first page of a search with `q` and no `engine`,
Juiced also asks Hugging Face for every format. Repositories whose file layouts
Juiced knows (such as Kokoro, Moonshine and whisper.cpp) are found when every
word of `q`, at least three characters long, starts a word of the repository,
one of its file sets or a non-GGUF alias, even when no Hugging Face page lists
them. The all-format page adds repositories with a generative checkpoint (a
`text-generation` or `image-text-to-text` model) and a task Juiced runs. Known
layouts first, then those checkpoints, add at most three rows after the GGUF
results; they don't continue on later pages. When `q` is an `owner/name`
identifier, that repository is looked up directly and listed first. These rows
count toward `limit`. The listing rows they leave no room for open the next
page. A Transformers folder tagged for another pipeline, such as
`fill-mask`, `feature-extraction`, `any-to-any` or `image-classification`, is
not a vLLM checkpoint: searches skip it, and a repository opened with `repo=`
lists it with `unsupported: "no_engine"`. Neither is a checkpoint that ships no
chat format: a vision or OCR model tagged `image-text-to-text` (such as
Florence-2, GOT-OCR or a PaliGemma base model) whose `tokenizer_config.json` has
no `chat_template`, with no `chat_template.*` or `encoding_*.py` file. vLLM can't
answer a chat request for it, so it is skipped and listed as unsupported in the
same way. Search pages for checkpoints ask Hugging Face for each repository's
`tokenizer_config` to tell; a page without it keeps the pipeline task. Hugging Face
applies `q`, `size` and `sort`. Juiced applies `task` to GGUF listings and
`fit_bytes` itself, and reads 20 repositories from each Hugging Face page while
it does. Every page follows the Hugging Face cursor for up to three pages of each
stream until it holds `limit` rows, so rows Juiced leaves out (a repository with
no model file, one no engine runs) don't shorten it.
`page` reports `limit`, `next_cursor`, `pages_read` and `partial`; `partial` is
true when Juiced stopped at that cap with fewer than `limit` matches.
`next_cursor` resumes right after the last repository the page listed, so no
repository is skipped or repeated, and a Hugging Face page can end up split
across two of Juiced's pages. Treat it as opaque. `match` re-ranks each
page by how well the repository name matches `q` (exact, prefix, word, then
substring), keeping Hugging Face's download order within a rank. Files on this
machine are listed with `q`, or when Hugging Face can't be reached.

Hugging Face can't filter by the files some engines load, so an `engine`
filter for one of them asks for a tag or format plus the engine's family name,
then keeps the repositories laid out for that engine. The response's
`engine_note` says how the search was made, and is absent for other engines and
for listings that read no engine's stream.

| `engine` | Hugging Face query | Kept when |
|---|---|---|
| `whisper.cpp` | tag `whisper.cpp` | it holds `ggml-*.bin` files |
| `parakeet.cpp` | tag `parakeet.cpp` | Hugging Face reports the `parakeet` GGUF architecture |
| `kokoros` | format `onnx`, text `kokoro` | an ONNX model sits beside a `voices*.bin` pack, in a folder without `tokens.txt` (a sherpa-onnx export) |
| `moonshine` | format `onnx`, text `moonshine` | it is laid out like a Moonshine streaming set Juiced knows |
| `futo-transcribe.cpp` | format `gguf`, text `asr4all` | Hugging Face reports the `asr4all` GGUF architecture |
| `acestep.cpp`, `thinksound.cpp`, `trellis.cpp` | format `gguf`, text `ace-step`, `thinksound` or `trellis` | it is laid out like a file set Juiced knows for that engine |
| `openmoss` | format `gguf`, text `moss` | a GGUF sits beside its `.extras.gguf` sidecar, or it matches a known set |

A file set matches wherever its layout sits: in a mirror of the repository Juiced
knows it from, or in another folder. Only complete sets match. Text in `q`
replaces the family name. With `q`, `whisper.cpp` and `parakeet.cpp` search
every format instead of their tag, so a repository published without the tag is
found by name.

A repository that publishes each EXL3 bitrate on its own branch lists the
branch names in `branches`, such as `["3.0bpw", "4.0bpw"]`, and no quants. A
search reads only these names. Juiced reads the checkpoints on the branches when
the repository is opened with `repo=`. A repository with no branch besides
`main` is left out.

A listed repository has `metadata: "listing"`. Hugging Face lists its file names
but not their sizes or digests, so its quants have `bytes: null` and
`pullable: false`. Juiced classifies its `task` from the pipeline tag, tags and
GGUF header fields. An untagged GGUF of a BERT-family architecture llama.cpp
embeds with (`bert`, `nomic-bert`, `jina-bert-v2` and similar) is `embeddings`.
An encoder no Juiced engine serves (`t5encoder`, `deberta`, `roberta`, `clip`
and similar) has no task and its quants are `unsupported: "no_engine"`. Any other
untagged GGUF with a context length is `chat`. Juiced adds
`parameters`, `architecture`, `context_length`, `trending_score`,
`last_modified`, `created_at`, `base_models` and an `estimate`:
`{"bytes": 4418750000, "label": "Q4_K_M", "basis": "parameters"}`. `basis` is
`files` when the smallest complete variant's sizes are known, and `parameters`
when the estimate is the parameter count times the bits per weight published
builds of the smallest listed quant measure. Those are medians of file bytes over
parameters across popular GGUF repositories: a Q4_K_M build measures about 5.05
bits per weight and an IQ2_S build about 2.73, because builds keep the output
head, embeddings and some attention tensors at higher types. The parameter count
is Hugging Face's unless the repository or a file name states one more than 25%
away from it, such as the 35B total in `Qwen4-35B-A3B`; then the stated count
wins, since Hugging Face may count one shard, an adapter, a per-layer table or a
separate n-gram table file. When the
smallest known file is more than four times the estimate, the estimate comes
from that file. Estimates leave out n-gram tables and GGUF files whose name
states no quantization, which are often adapters. A listing takes a lone GGUF
for an adapter when its name has the word `lora` or `adapter`, or when it states
no quantization in a repository Hugging Face lists as an `adapter` of its base
model. Such a file is listed under `adapters`, with `bytes: null`, the
repository's architecture and its first base model; a repository holding only
adapters has no `task` and no quants. Estimates undercount split and
multi-file repositories.
A listing reads no GGUF headers, so it marks no `default` quant and can't tell
whether a lone file fills a split's missing part: the split is listed with
`complete: false` until the repository is opened with `repo=`.

`repo=owner/name` looks up that one repository instead of searching, with exact
sizes, digests and the quants on this machine attached. It can't be combined with
`q` or `cursor`. A repository Hugging Face doesn't have returns no Hugging Face
result, and the Hugging Face status stays `ok`.

Each result has `repo`, `license`, `gated`, `downloads` and `quants`. A checkpoint
quant looks like this:

```json
{"label": "Checkpoint", "kind": "checkpoint", "format": "transformers", "engine": "vllm",
 "file": "config.json", "bytes": 1519182365, "pullable": true,
 "files": [{"file": "config.json", "bytes": 726, "sha256": null, "member": "config.json"},
           {"file": "model.safetensors", "bytes": 1503300328, "sha256": "f47f…", "member": "model.safetensors"}],
 "local": {"present": false, "set": null, "storage": null}}
```

`kind` is `quant` (GGUF), `bundle` (a known file set with companions, whose
`native_id` names the model it adds) or `checkpoint`; `format` is `transformers`, `onnx-classifier` or
`thenoise-diffusion`. `member` is the file name inside the downloaded folder.
`sha256` is null for small files Hugging Face keeps outside LFS until Juiced has
downloaded them. `sources.huggingface.authenticated` reports whether the server
has a Hugging Face token for gated repositories: `HF_TOKEN`, the file
`HF_TOKEN_PATH` names, `$HF_HOME/token`, or `~/.cache/huggingface/token`
(`%USERPROFILE%` on Windows). The token files are read only when
`JUICED_HUGGINGFACE_URL` is unset or names `https://huggingface.co`; a mirror
gets a token only from `HF_TOKEN`.

A GGUF quant may also have:

- `default: {"fits": true}` on the one quant Juiced would pick for this machine:
  the highest precision up to 8.5 bits per weight whose files plus 15% fit GPU
  memory (RAM without a GPU). A build whose name states no quantization is the
  default only in a repository without a labelled build. Labels cover
  llama-quantize's presets and the ggml types of llama.cpp b13046, including
  `MXFP4`, `NVFP4`, `Q1_0`, `Q2_0` and `F8_E4M3`. Bits per weight use the parameter count the
  estimate uses; a count under which even the smallest build measures over 34
  bits per weight is ignored, and then only 16- and 32-bit names count as above
  8.5. Juiced picks the plain build over an MTP build of the same quant. `fits`
  is false when nothing fits and the smallest was picked.
- `model_bytes`: the size that runs. It leaves out an n-gram table part, which
  the engine reads from disk without reserving GPU or system memory; `bytes`
  is the whole download. Fit and `default` use `model_bytes`.
- `table_inside: true` when this build holds an n-gram table inside its own
  files. Its `model_bytes` then counts the table and `resident_bytes` leaves it
  out; fit and `default` use `resident_bytes`. Once the build's tensor table has
  been read (see below), `table_inside` and `resident_bytes` come from the exact
  bytes of its `per_layer_token_embd` tensors and `size_basis` is `exact`. Until
  then `table_inside` means a sibling build has an n-gram table part and this one
  has none, `resident_bytes` leaves out an estimate (the sibling table nearest in
  precision, scaled to this build's bits per weight but no lower than 4.5) and
  `size_basis` is `estimate`. At load, Juiced reads the table tensors' sizes from
  the file and reserves no memory for them.
- `tensors`, once the build's tensor table has been read: `bits_per_weight`,
  `parameters`, `bytes` and `tensors` count the model's own tensors and leave
  out per-layer table tensors, which `table_tensors` and `table_bytes` count.
  `types` lists each ggml type with its `tensors`, `bytes` and `percent` of
  `bytes`, largest first. `output` names the output head's type, or the token
  embedding's when the head is tied to it. A type id Juiced doesn't know is
  listed by number (`"ggml type 42"`) in `types` and `unknown_types`, and its
  tensors are sized by their offsets in the file. `summary` reads like
  `4.83 bpw, mostly Q4_K (71%), Q6_K output`.
- `bits_per_weight` with `bits_source`: `tensors` from a read tensor table, or
  `exl3_branch` for an EXL3 checkpoint whose branch states its bitrate, such as
  `4.0bpw`. A GGUF quant label never sets it: `Q4_K_M` names only the main
  tensor type, so a build's bits per weight are unknown until its tensor table
  is read.
- `mtp: true` when the build carries multi-token prediction layers.
- `projectors`: vision projectors that apply to it, best first. A pull adds the
  first one unless `files` names another or the request sets
  `"skip_projector": true`.
- `table: {part, parts, file, candidates}` when one split part is an n-gram
  table. `candidates` lists the matching tables with `file`, `bytes`, `sha256`
  and `label`; name one in `files` to choose it, or Juiced takes the first that
  fits on disk. A series whose own later part holds only `per_layer_token_embd`
  has that part as its single candidate.
- `drafters`: separate drafters for speculative decoding that apply to it, best
  first, each with `file`, `bytes`, `sha256`, `label`, `kind` (`mtp`, `dflash`
  or `eagle3`) and `spec_type` (the llama.cpp `--spec-type` it drafts with).
  They rank by how close their folder is to the build's, then an exact quant
  match, then the nearest bits per weight. A quant compares as the preset it
  builds on: `UD-Q6_K_XL` as `Q6_K`, and `Q4_K` as `Q4_K_M`. `default_drafter` names the one the
  console preselects: null when the repository mixes kinds, or when every
  drafter is an MTP sidecar and the build has its own MTP head. A pull adds a
  drafter only when `files` names it, and at most one.
- `unsupported: "needs_joining"` for byte splits (`.gguf.partNofM`), which
  can't be pulled; a pull returns 422 `library_needs_joining`.
- `unsupported: "no_engine"` for a file no Juiced engine runs, such as a
  text-to-speech GGUF outside a known layout; a pull returns 422
  `library_no_engine`.

An opened repository also lists `adapters`, GGUF files whose header says
`general.type` `adapter`. They are never quants. A repository with adapters and
no quants has no `task`. Each has `file`, `bytes`,
`sha256`, `architecture`, `adapter_type` (such as `lora`), `alpha`,
`base_model` and `targets`, the installed llama.cpp models with the same
architecture it can attach to. Pull one through
[`POST /v1/models/{model}/adapter`](#attach-an-adapter); a library pull of an
adapter alone returns 422 `library_adapter_needs_model`.

Opening one repository (`repo=`) reads the GGUF headers of small or ambiguous
files and of every later split part, up to 96 headers, to tell models from
projectors, drafters, importance matrices and n-gram tables. A file whose header
couldn't be read is listed by its name. The result then has `metadata_note`:
`headers_rate_limited` (with `retry_after` in seconds), `headers_unread` or
`headers_capped`, and no quant is marked `default`, since a file taken by its
name may be a table. A drafter or importance matrix left unread sets no note.

`GET /v1/juiced/library/tensors?repo=owner/name&file=…` reads one GGUF
variant's tensor tables from Hugging Face and returns `repo`, `revision`, `file`,
`label`, `files` (the model files read, without a separate n-gram table part),
`model_bytes`, `resident_bytes`, `size_basis: "exact"` and `tensors` as above.
`file` names any file of the variant; `revision` defaults to the current commit.
Juiced reads each file's whole header with ranged requests, at most four at a time
per repository, and keeps it by the file's SHA-256, so a later search of the
repository carries `tensors` and exact sizes.
It needs operator access. Errors: 404 `library_file_not_found` when `file` names
no GGUF model of the repository (a projector, table part, checkpoint or bundle
included), 422 `library_tensors_unavailable` for an incomplete split or a build
no Juiced engine runs, 429 `library_rate_limited` with when to retry, and 502
`library_tensors_unread` when Hugging Face didn't return the header. A file on
this machine has its tensor table read in the background after a library scan;
`GET /v1/juiced/library/local` then shows it as each quant's `tensors`.

`POST /v1/juiced/library/pull` downloads one variant:

```json
{"repo": "Qwen/Qwen3-0.6B", "file": "config.json", "expected_generation": 12}
```

`expected_generation` is the store generation from `GET /v1/juiced/artifacts` or
the search reply's `artifact_generation`; a stale one returns 409
`artifact_revision_conflict`. Download progress does not change the generation.

`file` names any file of the variant, or `files` lists several from one variant;
Juiced downloads the whole variant at the repository's current commit, or at
`revision`. When Hugging Face rate-limits the header reads a pull needs, the
pull returns 429 `library_rate_limited` and says when to retry. Small files without a published SHA-256 are fetched first and checked
against their git blob id (`library_file_mismatch`, 502, when they differ). The
reply and `GET /v1/juiced/library/pulls/ID` return the pull with `state`
(`downloading`, `waiting`, `publishing`, `complete` or `failed`), `files`, `jobs`,
`set`, `suggested_id` and, for checkpoints, `format` and `engine`. Pause or
resume a pull through its `jobs` with `POST /v1/juiced/artifacts/jobs/ID`.

When the connection to the hub drops, the pull shows `waiting` and resumes the file
where it stopped, up to six times over about nine minutes, before it fails. A new
pull of the same files picks up the bytes of a download that failed this way.
`POST /v1/juiced/library/pulls/{id}` with `{"action": "resume"}` starts a failed
pull again in place: a part whose connection dropped continues from its bytes,
other failed parts start over, and a `then` that failed with the download waits
again. Only a failed pull resumes (409 `library_pull_not_failed`); when another
pull of the same files already runs, the reply is 409 `library_pull_active`.

### Model card suggestions

`GET /v1/juiced/library/card?repo=OWNER/NAME` (operator) reads the repository's
`README.md` at the revision Hugging Face lists and returns the flags of the
`llama-server`, `llama-cli` and `llama-mtmd-cli` commands in its fenced code
blocks:

```json
{"repo":"OWNER/NAME","status":"ok","commands":[{"tool":"llama-server","flags":[{"flag":"-ngl","value":"99"},{"flag":"--jinja"}]}]}
```

Only flags llama.cpp accepts as extra arguments are kept. Values that are paths,
hosts, ports, shell variables, placeholders or model files are dropped with their
flag, and so are prompt and conversation flags. At most 8 commands with 32 flags
are returned. `status` is `ok`, `none` (no README or no commands) or
`unavailable` with a `code` such as `huggingface_rate_limited`. Results are
cached for an hour, and a Hugging Face rate limit is respected. The token is
sent only to the Hugging Face origin. A malformed `repo` returns 400
`invalid_repo`. Juiced never applies these flags.

### Attach an adapter

`POST /v1/models/{model}/adapter` attaches a LoRA adapter to an installed
llama.cpp model. Send one of:

- `{"repo": "owner/name", "file": "Model-LoRA-F16.gguf", "scale": 0.8}` to
  download the adapter first; `revision` and `expected_generation` are
  optional. The reply is the library pull, and the adapter attaches when it
  finishes.
- `{"artifact": "<sha256>", "scale": 0.8}` to attach a stored adapter at once.
- `{"scale": 1.5}` to change the attached adapter's scale.

`scale` is optional: a number from -4 to 4 other than 0 (400
`invalid_adapter_scale`), and `1` applies the adapter as trained. Juiced
starts llama.cpp with `--lora` or, for another scale, `--lora-scaled
PATH:SCALE`. The model's reservation grows by the adapter's bytes.

Refusals are 422: `adapter_architecture_mismatch` when the adapter's
`general.architecture` differs from the model's, `adapter_invalid` for a file
that isn't an adapter GGUF, `adapter_engine_unsupported` for a model on another
engine, `adapter_model_unsupported` for a model Juiced doesn't store, and
`model_metadata_unavailable` when the model's header can't be read.
`DELETE /v1/models/{model}/adapter` detaches it (422 `adapter_not_attached`
when none is). Both need the admin key when access keys are on.

### Attach a drafter

`POST /v1/models/{model}/drafter` adds a draft model to an installed llama.cpp
model, or replaces the one it has. Send one of:

- `{"repo": "owner/name", "file": "dflash-Model-Q8_0.gguf"}` to download the
  drafter first; `revision` and `expected_generation` are optional. The
  repository must publish the drafter for the exact model file that is
  installed (422 `drafter_mismatch`). The reply is the library pull, and the
  drafter attaches when it finishes.
- `{"artifact": "<sha256>"}` to attach a stored drafter at once. Juiced checks
  that the file is an MTP, DFlash or EAGLE-3 GGUF (422 `drafter_invalid`), not
  that it was made for this model.

The model's reservation grows by the drafter's bytes. Other refusals are 422
`drafter_engine_unsupported` for a model on another engine and
`drafter_model_unsupported` for a model Juiced doesn't store.
`DELETE /v1/models/{model}/drafter` detaches it (422 `drafter_not_attached`
when none is). Both need the admin key when access keys are on.

`GET /v1/models/{model}/options` reports a llama.cpp model's `companions`:

```json
{"projector": {"name": "projector", "bytes": 851000000, "in_use": true},
 "drafter": {"name": "dflash-Model-Q8_0.gguf", "bytes": 700000000, "kind": "dflash",
             "spec_type": "draft-dflash", "in_use": false, "idle_reason": "parallel_slots",
             "support": "supported"},
 "adapter": {"name": "adapter.gguf", "bytes": 90000000, "scale": 0.8, "in_use": true}}
```

Each is null when the model has none. A projector is not `in_use` when the
`vision` engine setting is false. A drafter's `idle_reason` is
`parallel_slots`, `engine` or `operator_spec_type`. Its `support` is
`supported`, `needs_engine_update` (a llama.cpp build older than b11393) or
`unsupported`. The `vision` engine setting appears only for models with a
projector; `false` writes `--no-mmproj`, leaves the projector out of the
launch and removes its bytes from the reservation.

### A download becomes a model

Every pull ends as a model. `then` chooses its loading policy and name:

```json
{"repo": "unsloth/Qwen3-0.6B-GGUF", "file": "Qwen3-0.6B-Q4_K_M.gguf",
 "expected_generation": 12, "then": {"policy": "on-demand", "id": "Qwen3-0.6B-Q4_K_M"}}
```

`policy` is required in `then`; `id` and `engine` are optional. The default name
is the file name without its extension, the repository name for a checkpoint, or
the bundle's `native_id` (`TRELLIS-3D-Q4`, `kokoro-v1`). Pass
`"engine": "thenoise"` for split diffusion checkpoints that sd.cpp could also
read. The intent is journaled with the pull, so it survives a page reload and a
restart. When the engine Juiced picks is not installed, the service installs that
build first, and it retries a registration that failed for a passing reason.

Without `then` the pull only downloads. Its files are then registered like any
other file on disk (see below): as Disabled, once they have been unchanged for
30 seconds and an installed engine can run them. No engine is installed for
them. A client that registers the files itself has that long to call
`POST /v1/juiced/models/add`.

The pull view carries `then: {kind, id, policy, engine, state, model, error,
message}`; `state` is `pending`, `done` (with `model`) or `failed` (with `error`
and `message`). Joining a running pull of the same files keeps the first `then`.

`GET /v1/juiced/library/pulls` lists only downloads in progress or failed. A pull
whose model exists leaves the list, and so does a finished pull without `then`;
`GET /v1/juiced/library/pulls/ID` still answers for it until the service
restarts or needs its slot.
`POST /v1/juiced/library/pulls/{id}` takes these actions:

| Action | Effect |
| --- | --- |
| `resume` | Starts a failed download again, as above. |
| `retry` | Runs a failed `then` again on a finished download (409 `library_pull_not_failed` otherwise). |
| `remove` | Cancels the transfers, deletes the partial files and the finished files nothing else uses, and forgets the pull. A part still waiting for a download slot never starts. Returns `{pull, removed, freed_bytes}`. 409 `library_pull_active` while a finished pull is still registering its model. |
| `dismiss` | Forgets a finished or failed pull and keeps its files. Kept for existing clients; the console no longer uses it. |

`POST /v1/juiced/models/add` registers files by hand, for example a linked file
or an upload: `{"artifact_set": "set-…", "policy": "on-demand"}`, or `artifact`,
`parts` or `path`. Without the engine installed the reply is 409
`engine_not_installed` with the build to install; on a host the engine cannot run
on it is 409 `no_usable_backend`. A model that needs more memory than
`resident_budget_bytes` returns 409 `model_exceeds_memory_budget`.

### Files on disk are models

Juiced registers every complete model file on disk that no model uses, as
Disabled, under its default name (`-2` to `-9` is appended when the name is
taken). It looks in its own storage, in each Hugging Face cache it can read and
in files already linked. It never changes an existing model, and it skips
partial split models, projectors and text encoders. The scan runs in the
background at startup, after a download or an engine install, and at most every
30 seconds while a client lists `GET /v1/juiced/catalog`. A file that appears
while the service runs is registered once it has been unchanged for 30 seconds.
The scan waits for first-boot adoption of a Juiced 0.9 volume to finish, and it
leaves the files of a Juiced 0.9 volume mounted outside Juiced's data folder to
that volume's settings import (`install.error` is `native_volume`).

`GET /v1/juiced/library/local` reports each complete quant no model uses with
`install: {state, error, message}`. `state` is `pending` (not reached yet),
`failed` (retried every five minutes and at once after an engine install, for
example `engine_not_installed` or `model_exceeds_memory_budget`) or `unusable`
(the file cannot be a model as it is, for example `unsupported_model_format` or
`companion_file`). Failures are also written to the service log, and
`GET /v1/juiced/storage` adds the message as `note` on the file's row.

`POST /v1/juiced/library/local/delete` with `{"files": ["ID", …]}` (1 to 64
file `id`s from `GET /v1/juiced/library/local`) deletes files no model uses and
returns `{deleted, freed_bytes}`. It deletes nothing and refuses with the first
reason when a file is gone (404 `local_file_not_found`), a model uses it (409
`local_file_in_use`), it is in a read-only folder (409 `local_file_read_only`),
it is outside Juiced's data folder (403 `local_file_not_owned`) or a running
worker or download holds it (409 `local_file_busy`).

### Remove a model

`GET /v1/juiced/models/removal?model=ID` previews a removal:

```json
{"model": "Qwen3-0.6B-Q4_K_M", "revision": 9, "removable": true, "refusal": null,
 "unload": true, "active_requests": 0,
 "freed_bytes": 484220320,
 "deletes": [{"name": "Qwen3-0.6B-Q4_K_M.gguf", "bytes": 484220320, "location": "/data/…"}],
 "keeps": [{"name": "mmproj-F16.gguf", "bytes": 811000000, "reason": "shared",
            "used_by": ["Qwen3-0.6B-vision"], "location": "/data/…", "role": "projector"}],
 "downloads": [{"pull": "…", "name": "unsloth/Qwen3-0.6B-GGUF Q4_K_M", "models": ["Qwen3-0.6B-Q4_K_M"]}]}
```

`unload` is true when the model is loaded, starting or has a process.
`active_requests` counts its running requests. `downloads` lists the downloads
the removal cancels: ones that belong to the model, such as its update.

`POST /v1/juiced/models/remove` with `{"model": "ID", "expected_revision": 9}`
removes the model in this order:

1. Sets it to Disabled, so no new request or load starts.
2. Cancels its own downloads. A finished download of the files being deleted
   that has not made its model yet is forgotten.
3. Waits up to 30 seconds for running requests to finish and for a start in
   progress to end.
4. Unloads it.
5. Checks again, removes the registration and deletes the files only it uses.

It returns `{model, removed, unloaded, freed_bytes, deleted, kept,
downloads_cancelled, sessions_forgotten}`.

- A file another model uses stays (`reason: "shared"`). `role` says what it is
  (`projector`, `table`, `shard`, `model`), so a shared vision projector or
  n-gram table is named.
- A file linked from a folder outside Juiced's storage and Hugging Face caches
  stays where it is (`reason: "linked"`).
- A file that could not be deleted is listed with `reason: "undeleted"`.
- Nothing changes, and the reply is 409 with the reason, when an alias targets
  the model (`alias_target`), another download still fetches or needs one of its
  files (`model_files_downloading`), a file is in a read-only folder
  (`model_files_read_only`), a file is in a Hugging Face cache outside Juiced's
  data folder (`model_files_not_owned`), or the revision is stale
  (`revision_conflict`). Juiced would find those files again and bring the model
  back, so set the model to Disabled instead. An unknown model is 404.
- When requests still run after 30 seconds (409 `model_busy`, with the count) or
  the unload fails, the model stays registered and Disabled, and the message
  says so.

To remove several models together, preview with `POST /v1/juiced/models/removal`
and `{"models": ["ID", …]}` (1 to 64 different models). The reply has the same
`freed_bytes`, `deletes`, `keeps` and `downloads` for the whole set, `removable`
(how many can go), and `models`: one `{model, revision, removable, refusal,
unload, active_requests}` per name, in request order. A file that only models in
the set use is deleted with them. Then `POST /v1/juiced/models/remove` with
`{"models": [{"model": "ID", "expected_revision": 9}, …]}` removes each model
that can go and returns 200 with `{models, removed, freed_bytes, deleted, kept,
downloads_cancelled, sessions_forgotten}`. Each `models` row is `{model,
removed, refusal, disabled, unloaded}`; `disabled` is true when the removal set
the model to Disabled but it stayed. A repeated or missing name, or more than 64,
is 400 `invalid_model_removal`.

`POST /v1/delete` with `expected_revision` still removes only the registration.
The files it leaves in Juiced's storage or a Hugging Face cache are registered
again as a Disabled model.

`POST /v1/models/{id}/update` with `{"expected_revision": 4}` downloads the
current upstream revision of a stored model's files and then moves the model to
them. The download repeats the model's companion choice:

- Every part of a split model, with the per-layer table file it used.
- The projector and drafter it was downloaded with, each the same file while the
  repository still publishes it. Otherwise the update takes the file a new
  download would take.
- No projector for a model that had none.

It returns the pull, whose `then` is `{kind: "update", model, from_artifact,
state, …}`, and `notes`: sentences naming each companion that changed, such as a
projector that is no longer published. The model keeps its settings and policy.
Arguments that named a renamed projector or table (`{member:NAME}`) name the new
file. An attached adapter stays attached while the new files have its
architecture; otherwise it is detached and the finished `then.message` says so. A
projector or drafter attached from another repository stays too. A loaded worker
stops and starts again on the new files, after its running requests finish. On
failure the model keeps its old files. After a successful update, the files the
model ran from (its main file and its old set's members, apart from an adapter)
are deleted unless another model uses them. Other files of the same download,
such as a drafter the model never bound, stay.

Errors, all before anything downloads: 409 `revision_conflict` (stale revision),
409 `update_unsupported` (the model's files were not downloaded from Hugging Face
by Juiced), 409 `update_file_gone` (the model's file is no longer in the
repository), 409 `update_projector_gone` (the model has a projector and the
repository no longer publishes one, so the update would turn off image input) and
409 `update_check_offline` (hub unavailable). In the pull's `then`,
`model_files_changed` means the model's files changed during the download.

`POST /v1/juiced/flm/pull` takes `then: {"policy": "hot"}` the same way and
registers the checkpoint when FastFlowLM finishes. FastFlowLM pulls live in memory, so this
intent does not survive a restart.

### Download a file from a URL

`POST /v1/juiced/artifacts/pull` takes `{"download": {"source_url": "https://…"},
"expected_generation": 3}`. Only `source_url` is required.

- `expected_sha256` is optional. Without it the store keeps the SHA-256 it
  computes, the job reports `computed_digest: true`, and the stored file is
  listed with `unverified: true` in `GET /v1/juiced/library/local`. Like any
  model file in Juiced's storage, it is then registered as a Disabled model. With
  it, a
  mismatch quarantines the file (`artifact_hash_mismatch`).
- `expected_bytes` defaults to the length the server reports, from `HEAD` or a
  one-byte range request. When the server reports neither, the transfer may use
  the free space above `storage.reserve_bytes` and fails with
  `artifact_size_mismatch` beyond it. With no free space above the reserve the
  request returns 507 `insufficient_storage`.
- `maximum_bytes` defaults to the expected size, or to that free-space ceiling.

## Read a model's launch command

`GET /v1/models/{model}/launch` (operator, under every native prefix) returns
the model's launch command with the source of each argument: the running command
when the model is loaded (`"source":"running"`), otherwise the one its next load
would use (`"planned"`).

```json
{"schema_version":1,"model":"qwen","revision":4,"provider":"llama-cpp","executable":"llama-server","source":"planned","juiced_defaults":true,
 "arguments":[{"flag":"--ctx-size","value":"8192","source":"operator","reason":"Saved in the launch settings.",
   "overridden":[{"value":"131072","source":"header","reason":"The context the model was trained for, from its file header."}]}],
 "placement":{"status":"not_applicable"},"card":null}
```

`source` is one of `header` (the model file), `repo` (a companion file chosen
from the repository), `recipe`, `family`, `tune`, `hardware` (a placement Juiced
measured on this machine), `operator` (saved launch settings, engine settings
and extra arguments, and every argument of a model registered through
`POST /v1/models/register`) and `engine` (how Juiced starts and reaches the
worker). `overridden` lists, in order, the values lower sources would have
passed. Private values are shown as `(private port)` and `(cache folder)`, and
the model as its file name. A model registered before Juiced recorded its own
choices reports its saved arguments as `operator` with a reason that says so.
Companion flags have their own rows: `-md` and the drafter's `--spec-type` are
`repo`, with the drafter's kind under an `operator` or `tune` `--spec-type` that
replaces it; `--lora` and `--lora-scaled` (shown as `NAME:SCALE`) are
`operator`; and with the `vision` setting off, `--no-mmproj` is `operator` with
the left-out `--mmproj` in `overridden`.

`placement` reports how a llama.cpp or ik_llama.cpp model is split between GPU and
system memory:

| `status` | Meaning |
|---|---|
| `not_applicable` | Not a GPU build of llama.cpp or ik_llama.cpp, or Juiced defaults are off |
| `fits` | `llama-fit-params` found room for every layer on the GPU; the launch is unchanged |
| `applied` | Juiced passes `context`, `gpu_layers`, `tensor_split` and `overrides` from `llama-fit-params` as `-ngl`, `-ts` and `-ot`, with `--fit off` |
| `engine` | ik_llama.cpp places the layers itself: Juiced passes `--fit` and `--fit-margin` with `margin_mib` |
| `kept` | `source` (`operator`, `tune` or `recipe`) set the placement, so Juiced leaves it |
| `unavailable` | `code` is `fit_params_unavailable`, `fit_params_failed` or `fit_params_path_encoding`; the model starts with every layer on the GPU. In a fit answer the `code` can also be `model_running` |

Each of the other statuses carries a `reason`. `llama-fit-params` sizes the model alone, so
Juiced raises its `--fit-target` margin (1024 MiB per device by default, or 256 MiB
when that keeps every layer of a model without experts on the GPU) by the
bytes of the drafter, the adapter and, unless `vision` is off, the projector.
It passes a `--ple` table at its stored path and leaves out the launch's own `-ot`
patterns, which `llama-fit-params` refuses when it places layers.
`GET /v1/models/{model}/fit` returns the same `placement` and estimates memory
with it. Its `devices` lists each device's `model_bytes`, `context_bytes` and
`compute_bytes` as `llama-fit-params` reports them. The query takes
`context_tokens`, `gpu_layers`, `kv_cache_type`, `parallel_slots` and `devices`
to estimate a draft before saving it; an empty `devices` means every device.
While the model is loaded, the answer reports the placement it is running with. A
draft for a loaded model gets `unavailable` with the code `model_running`, because
the running model holds the memory that the draft would use.

`GET /v1/models/{model}/devices` lists the devices the model's llama.cpp build
can offload to, from its `--list-devices`: `name` (such as `CUDA0` or
`Vulkan1`), `description`, `total_bytes` and `free_bytes`. Juiced caches the
list for 10 seconds. A model on another engine, or a build without
`llama-fit-params`, returns an empty `devices` with an `unavailable` code. Save
a model's choice as the `devices` launch option, which Juiced passes as
`--device`; the placement above then fits the model on those devices only.

`card` is `null` unless the model runs on llama-server and its Hugging Face
repository is known. Otherwise it is the
[model card suggestions](#model-card-suggestions) with each flag marked `state`:
`same`, `differs` or `not_passed`, and `juiced` holding the `value` and `source`
Juiced passes for that flag. An unknown model returns 404 `unknown_model`.

## Workflow jobs and stored conversations

Juiced runs no caller-defined workflows and stores no conversations. These
routes answer under every native API prefix so clients can detect that:

| Request | Reply |
| --- | --- |
| `POST /v1/jobs`, `POST /v1/jobs/ID/resume` | HTTP 501 `{"error":"Juiced does not execute caller-defined workflows or resume legacy graphs"}` |
| `GET /v1/jobs` | `{"jobs":[]}` |
| `GET` or `DELETE /v1/jobs/ID` | HTTP 404 `{"error":"unknown job"}` |
| `POST /v1/jobs/ID/pause` or `/interrupt` | HTTP 404 |
| `GET /v1/juiced/threads`, `GET` or `POST /v1/juiced/thread` | HTTP 410 `{"error":"Juiced does not store conversations. Downstream clients own chat history."}` |

Writes and the thread routes need operator access.

## Pause new work for maintenance

```bash
curl --fail-with-body http://localhost:8080/v1/juiced/admission \
  -H 'Content-Type: application/json' \
  -d '{"paused":true}'
```

This operator control rejects new and pending work. It does not interrupt active
inference or change model policies. Wait for active work to settle and unload
idle workers before changing resource topology. Resume with `{"paused":false}`.

Execution and retained-artifact cleanup share the native manager's model identities
and publication rules. See [runtime profiles](https://github.com/Nulifyer/Juiced/blob/main/juiced/RUNTIME-PROFILES.md)
and [resource admission](https://github.com/Nulifyer/Juiced/blob/main/juiced/RESOURCE-ADMISSION.md) for the detailed
source contracts. Raw `/internal/*` configuration operations are operator controls.

Native routes register `/api/v0/`, `/api/v1/`, `/v0/`, and `/v1/` aliases.
Ollama, Anthropic, AUTOMATIC1111, and MCP retain their protocol-specific paths.
