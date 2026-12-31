# Use the OpenAI-compatible API

Configure an OpenAI-compatible client with `http://localhost:8080/v1`.
Choose an enabled model that implements the operation you need.

## Send a chat request

Use the exact chat model ID returned by `GET /v1/models` in place of the example ID:

```bash
curl --fail-with-body http://localhost:8080/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"your-enabled-chat-model-id","messages":[{"role":"user","content":"Reply with a short greeting."}],"max_tokens":64,"stream":false}'
```

For authenticated deployments, add `Authorization: Bearer` with your inference key.

## Turn thinking on or off per request

Send `chat_template_kwargs.enable_thinking` with `true` or `false`. Juiced passes it
to llama-server, which renders it into the model's chat template. Check
`thinking.request_control` in the model's catalog entry first; models whose template
has no switch ignore it.

```json
{"model":"your-thinking-model","messages":[{"role":"user","content":"Hi"}],"chat_template_kwargs":{"enable_thinking":false}}
```

Native clients' forms also work on `/v1/chat/completions`: a top-level
`enable_thinking` boolean, `thinking: true|false` and
`thinking: {"type":"enabled"|"disabled"}`. Juiced moves them into
`chat_template_kwargs.enable_thinking` and drops the top-level fields; a value already
in `chat_template_kwargs` wins. Anthropic `thinking` and Ollama `think` map the same
way. Juiced does not prepend `/no_think`. Under a protected request profile these
fields are refused.

## Choose how much a model thinks

Send `reasoning_effort` on `/v1/chat/completions` or `reasoning.effort` on
`/v1/responses`. `thinking.choices` in the model's catalog entry lists what a llama.cpp
model can do, with the request fields for each choice. Juiced remembers the levels, so
they stay listed while the model is unloaded. A model that has never run can list only
on and off until its first load.

- `minimal`, `low`, `medium`, `high`, `xhigh` and `max` always work. When the model
  lacks the one you send, Juiced uses the nearest level it has, the higher of two
  equally near ones, and names it in the `X-Lemonade-Warning` response header. A model
  with `low`, `high` and `xhigh` runs `medium` as `high`.
- `none` and `off` turn thinking off when the model's template allows it. Use
  `enable_thinking: false` to turn it off on any model with that switch.
- On a model that refuses levels it does not know, any other word returns `400`
  `unsupported_reasoning_effort` with the levels to use, and an `enable_thinking`
  value that contradicts the level wins.

A request that sends no level and no thinking switch uses the level saved under
**Thinking** in the model's settings, if there is one.

Models without levels receive the field unchanged, and so do other engines. Levels that
arrive through the Anthropic or Ollama API are dropped there, and in protected memory
mode, with a warning.

Set `stream` to `true` for a supported streaming path and use a client that reads
server-sent events. Tool use and vision require model and backend support.

## Read a reply's context numbers

Chat and completion replies (`/v1/chat/completions` and `/v1/completions`) carry a
Juiced extension field, `juiced_context`, with the numbers the engine reported:

```json
{"id": "chatcmpl-1", "object": "chat.completion",
 "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hi!"}, "finish_reason": "stop"}],
 "usage": {"prompt_tokens": 1650, "completion_tokens": 4, "total_tokens": 1654},
 "juiced_context": {"capacity_tokens": 32768, "prompt_tokens": 1650,
                    "evaluated_tokens": 19, "cached_tokens": 1631, "generated_tokens": 4}}
```

| Field | Meaning |
| --- | --- |
| `capacity_tokens` | Tokens one request may hold: llama-server's slot `n_ctx`, or the context length a vLLM or SGLang worker was launched with |
| `prompt_tokens` | Every prompt token, cached or not |
| `evaluated_tokens` | Prompt tokens the engine processed for this request (llama.cpp `timings.prompt_n`) |
| `cached_tokens` | Prompt tokens reused from the engine's cache |
| `generated_tokens` | Tokens the reply generated |

A number the engine didn't report is left out, never guessed, and a reply that
reports none has no `juiced_context`. A non-streamed reply carries it at the top
level. A streamed reply carries it on its last chunk before `data: [DONE]`: the
chunk with `finish_reason`, or the usage chunk when you send
`stream_options.include_usage`. Juiced holds only that chunk until the next one
arrives, so tokens still stream as they come. Everything else in the reply stays
as the engine sent it, and error replies get no field. OpenAI clients ignore
unknown fields. Request history records `capacity_tokens` as `context_tokens`
(see [Juiced management](juiced.md)).

## Choose a service

| Method and path | Requirement |
| --- | --- |
| `GET /v1/models` | Returns enabled consumer models with native fields |
| `POST /v1/chat/completions` | Enabled chat model |
| `POST /v1/responses` | Backend implementing the supported Responses subset |
| `POST /v1/embeddings` | Compatible embedding model |
| `POST /v1/audio/transcriptions` | Compatible transcription model, multipart audio upload |
| `POST /v1/audio/speech` | Compatible speech model and voice |
| `GET /v1/audio/voices?model=MODEL_ID` | The model's voices and your saved ones |
| `POST /v1/images/generations` | Compatible image model |
| `POST /v1/images/edits` | Compatible image model, multipart image upload |
| `POST /v1/images/variations` | Compatible image model, multipart image upload |
| `POST /v1/images/upscale` | Validated only; Juiced has no upscaling models |
| `POST /v1/videos` | Compatible video model; starts a job |
| `GET /v1/videos`, `GET /v1/videos/ID` | The videos your key started |
| `GET /v1/videos/ID/content` | The finished clip |
| `POST /v1/videos/ID/cancel`, `DELETE /v1/videos/ID` | Stop a video, or stop and forget it |

Each `GET /v1/models` entry has the OpenAI fields plus `recipe`, `downloaded`,
`labels`, `context`, `context_length` (tokens one request can use), `vision`,
`thinking`, `tool_calls` and, when the launch sets `--predict`, `max_output_tokens`
and `max_completion_tokens`. [Juiced management](juiced.md#discover-models-for-a-client)
defines them. Aliases appear as their own entries with `aliased_to`.
`?show_all=true` also lists disabled and missing models, `?service=chat|transcribe|speak|images|videos|embeddings`
filters by model type, and an `anthropic-version` header returns the Anthropic model
list shape with chat models only. Responses carry a weak `ETag`; send `If-None-Match`
to get `304` when the list is unchanged.

Responses support does not include provider-hosted tools or stored conversation
management. Token counting, structured output, vision, and tool behavior depend
on the selected engine/profile.

## Transcribe an audio file

Set `JUICED_TRANSCRIPTION_MODEL` to an enabled transcription model ID and use a
local audio file:

```bash
curl --fail-with-body http://localhost:8080/v1/audio/transcriptions \
  -F "model=$JUICED_TRANSCRIPTION_MODEL" \
  -F 'file=@speech.wav' \
  -F 'language=en'
```

The returned transcription depends on the selected backend and audio format.
Use a short WAV file for a first check.

Cohere Transcribe 2 runs on llama.cpp and takes `response_format` `json` or
`text`, no `prompt`, and at most 35 seconds of audio per request. A longer
recording returns 413 `transcription_too_long`.

Without `language`, whisper.cpp and llama.cpp models use the language saved in the
model's settings, or detect it when none is saved. `auto` always detects.

## Generate speech

Choose an enabled speech model and a voice it supports. Without a `voice`, or with
`default`, Juiced uses the model's own [voice](../guide/settings.md#edit-a-model).
Replace both example values before sending the request:

```bash
curl --fail-with-body http://localhost:8080/v1/audio/speech \
  -H 'Content-Type: application/json' \
  -d '{"model":"your-enabled-speech-model-id","input":"Hello from Juiced.","voice":"your-supported-voice","response_format":"wav"}' \
  --output speech.wav
```

Check the response status before treating the output file as audio.
`GET /v1/audio/voices?model=MODEL_ID` lists the model's voices and the ones you
saved, with the `default` one. URL-encode the model ID in that query.

OpenMOSS models return `wav` (the default for them) or `pcm` only, and accept
`instructions`. With MOSS-VoiceGen, `voice` may be a plain description of the
voice, such as `"A calm older narrator with a low voice"`. Native voice design on
other OpenMOSS models (`voice_design_description`) is not available.

## Generate images or embeddings

Use an enabled image model for an image request:

```bash
curl --fail-with-body http://localhost:8080/v1/images/generations \
  -H 'Content-Type: application/json' \
  -d '{"model":"your-enabled-image-model-id","prompt":"A wooden cabin in a snowy forest","size":"512x512","n":1}'
```

Image output format depends on the backend and supported request settings.
Decode or fetch the returned image data in your client. TheNoise models (ROCm only) return PNG
images; their request fields are mapped to TheNoise's own generator, and image
edits and variations are not available for them.

For music, sound effects and 3D meshes, see
[audio and 3D generation](lemonade.md#generate-audio-and-3d-meshes).

### Generate a video

A clip takes minutes, so `POST /v1/videos` answers at once with a job:

```bash
curl --fail-with-body http://localhost:8080/v1/videos \
  -H 'Content-Type: application/json' \
  -d '{"model":"your-enabled-video-model-id","prompt":"A fox walking through snow","size":"832x480","seconds":"2"}'
```

Read `GET /v1/videos/ID` until `status` is `completed`, then download the clip:

```bash
curl --fail-with-body http://localhost:8080/v1/videos/ID/content --output clip.webm
```

`status` is `queued`, `in_progress`, `completed`, `failed` or `canceled`, and
`progress` counts to 100. A failed job says why in `error.message`.

| Field | Meaning |
| --- | --- |
| `model`, `prompt` | Required. |
| `input_reference` | First frame: a PNG or JPEG as base64, a data URL, or `{"image_url": "data:..."}`. The JSON body may be up to 8 MiB. |
| `size` | `WIDTHxHEIGHT` in multiples of 16. Sizes far below the model's own give noise: Wan 2.2 5B works at `704x480` and fails at `480x320`. |
| `seconds` | Length, at most 60. `video_frames` sets the exact number of frames instead. |
| `fps`, `steps`, `cfg_scale`, `flow_shift`, `seed`, `negative_prompt` | Optional. |
| `output_format` | `webm`, or `mp4` on TheNoise. |

Fields you leave out use the engine's defaults. sd.cpp models then make 33 frames
at 16 frames per second. The engine may round the length up, so read `frame_count`
and `seconds` in the finished job.

One video renders per model at a time, and up to 8 can wait. Juiced keeps finished
clips in memory for an hour, 32 of them or 512 MiB at most, and forgets them when it
restarts. Another key can't see your videos; an operator key sees them all.

### Edit images

Send `multipart/form-data`, as the OpenAI SDK's `images.edit` does:

```bash
curl --fail-with-body http://localhost:8080/v1/images/edits \
  -F model=your-enabled-image-model-id \
  -F "prompt=Add a red barn in the background" \
  -F image=@source.png
```

- `image` (one file) or repeated `image[]` (up to 8 references, in order): PNG, JPEG or WebP.
- Optional `mask`, `n` (1 to 10), `size` (`WIDTHxHEIGHT`, multiples of 8 up to 2048),
  `output_format` (`png` or `jpeg`), `steps`, `cfg_scale`, `seed`, `negative_prompt`.
- Without `size`, the output keeps the first image's size, scaled down to at most
  2048 pixels per side.
- `user`, `quality`, `background`, `input_fidelity`, `output_compression` and any
  other unrecognized fields are accepted and ignored, as in Juiced 0.9. The whole
  form can be up to 8 MiB.

`/v1/images/variations` takes the same form with exactly one `image`, no mask and
no prompt. Editing quality depends on the model; editing-capable models such as
Flux Klein work best.

`/v1/images/upscale` checks its JSON body (`image` as base64, `model`) like Juiced
0.9 did, but Juiced registers no ESRGAN upscaling models. An unknown model returns
`404`, and any registered model returns `400`.

Use a compatible embedding model for vectors:

```bash
curl --fail-with-body http://localhost:8080/v1/embeddings \
  -H 'Content-Type: application/json' \
  -d '{"model":"your-enabled-embedding-model-id","input":"A short sentence to embed."}'
```

## Reuse a prompt snapshot

For a qualified persistent Chat Completions profile, send the full current history
and a stable `X-Juiced-Session-Id` header. Do not reuse a session ID across
unrelated conversations. Other protocols have different cache restrictions.
See [cache and identity](../guide/cache.md).

Native OpenAI-style and management routes also register `/v0/`, `/api/v0/`, and
`/api/v1/` aliases. Use `/v1/` consistently for a new client.
