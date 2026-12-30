# Model setup by type: design

Status: draft for review, 2026-12-29. No code changed.
Request, verbatim: "think through each type of AI (stt,TTS,chat,etc) and the setup process of each both generic and then what each type needs as common often adjusted settings and finally advanced settings and recipes for specific models / engines"

## How to read this

Every claim about Juiced today has a file and line I opened. Paths are short:

- `svc/` is `juiced/rewrite/service/src/`
- `res/` is `juiced/rewrite/service/resources/`
- `ui/` is `juiced/rewrite/ui/src/`
- `docs/` and `.agents/` are from the repository root

Anything marked **Proposal** does not exist yet. Anything marked **unverified** is a value or behavior I could not confirm in the repository or a source I opened. Do not ship an unverified value as a default.

The llama.cpp NPU and ROCm hybrid build is dropped and left out.

## The short version

Juiced already does most of the generic path well: search, pick a quant that fits, pick an engine and build, fetch the companion files, add the model, and run a check. The weak spots are after that.

1. Settings are organized by engine, not by what the user is doing. Chat shows about 14 settings before Advanced. Speech, image and audio models show engine flags or nothing.
2. Only chat has a check. Every other type relies on the user trying it by hand.
3. Recipes cover llama.cpp launch flags only, match by name or architecture only, and cannot say "this was measured on ROCm, don't apply it on CUDA".
4. Sampling is one set per model. Models like Qwen4 want one set with thinking and another without.
5. Embedding and rerank GGUFs appear to register as chat models. This one is a bug, not a design question. See gap G1.

The proposal is one shape for every type: a ready line, a common tier of at most five settings, an advanced tier, a check, and a connect snippet. Recipes grow to cover every type and carry their evidence.

---

## 1. The generic path, shared by every type

### What happens today

| Step | Who decides | What happens | Evidence |
| --- | --- | --- | --- |
| Find | User | Discover searches all of Hugging Face. No suggested list. Filters by type, engine, hardware fit, size | `docs/guide/models.md:8-45` |
| Classify the repository | Juiced | Task comes from the file header first, then repository tags | `svc/library.rs:680-690`, `svc/library/listing.rs:240-270` |
| Pick a quant | Juiced, user may override | Highest precision at or below about 8.5 bits per weight whose size plus a 15% context reserve fits the GPU, or system memory without one. Plain build before an MTP build. Smallest when nothing fits | `svc/library/resolve.rs:869-880` |
| Pick companions | Juiced, user may override | Vision projector, drafter nearest in precision, n-gram table, voice pack, VAE and text encoders | `docs/guide/models.md:119-149`, `svc/library/known_layouts.json:4-17`, `svc/engines/models.rs:873-886` |
| Pick engine and build | Juiced | The hardware recommendation for that engine, or the best ranked build that is published for this host | `svc/engines.rs:187-215` |
| Loading policy | User | Disabled, On demand or Hot. On demand is the default | `docs/guide/models.md:150-151` |
| Download | Juiced | Installs the engine first when it is missing. A finished download is a model. No extra step | `docs/guide/models.md:190-198` |
| Launch defaults | Juiced | For llama.cpp: context 32K or the trained size if smaller, one slot, all layers on the GPU, `--jinja`, prompt batch 2048 on a GPU, 1024 MiB prompt cache, then recipe and family defaults | `svc/engines/memory.rs:14-19`, `svc/engines/memory.rs:1059`, `svc/engines/models.rs:1047-1076` |
| Check | Juiced | Chat models only: a chat reply, a tool call, the thinking switch, an image, and decode speed. Runs by itself after a chat model starts with new settings | `svc/barista/tools/check.rs:1-3`, `docs/guide/settings.md:92-98` |
| Try | User | Test services has panels for chat, embeddings, speech to text, text to speech, images, audio and 3D | `ui/ServiceTest.tsx:16-25` |

So the user makes two decisions today: which model, and the loading policy. Everything else has a default they can override. That matches the product goal.

### What the user sees when something does not fit or fails

| Situation | Today | Evidence |
| --- | --- | --- |
| Quant too big for this machine | Row offers **View** instead of **Download**. Fit dot and a line such as **Runs on the CPU** | `docs/guide/models.md:80-90` |
| No engine runs the file | Says so, cannot download | `docs/guide/models.md:90-93` |
| Gated repository | Needs `HF_TOKEN` or `hf auth login` on the server | `docs/guide/models.md:257-261` |
| No usable GPU for vLLM or TheNoise | Downloads, then the Downloads row reports `no_usable_backend` | `docs/guide/models.md:254-255` |
| Engine build too old for the model | Notice names the build and architecture, offers **Update**, other engines, **Try anyway**, and the engine's log line | `ui/LoadProblem.tsx:15-40`, `docs/guide/runtimes.md:86-117` |
| Load would exceed the memory budget | Refused with **Load anyway** | `ui/modelErrors.ts:24`, `docs/guide/troubleshooting.md:45-50` |
| Setting change would not fit | **Save** is unavailable | `docs/guide/models.md:355-357` |

The fit shown in Discover compares file size with memory and leaves out context and engine buffers. See `docs/guide/models.md:159-161`. The real reservation is worked out later in Settings. A model can look fine in Discover and then need a smaller context.

### Proposal: one setup shape for every type

Each installed model's page gets the same five parts, whatever its type.

1. **Ready line.** One sentence in plain words. "Chat with images. 32K context, 1 slot, on the GPU. Thinking: model default." or "Speech to text. English and 13 more. Up to 35 s per clip."
2. **Common settings.** At most five rows. Each row shows the value, who picked it, and one line on what changing it does.
3. **Advanced.** Behind the existing switch, which already lives in the browser's local storage, so it stays per client. See `ui/Models.tsx:315`.
4. **Check.** One button, a pass or fail line per feature. Proposed for every type, not only chat.
5. **Connect.** The endpoint, the exact model ID and a copyable request for this type.

Rules for the common tier:

- A setting is common only if a normal user changes it for a reason that Juiced cannot know. "How much text do I send" is such a reason. "Which KV cache type is faster on this GPU" is not. Juiced or Tune should answer that.
- Every common setting has a working default. An empty common tier is a good result.
- On a phone the common tier is one column with no horizontal scroll.

To make this possible the service should describe settings, not the console. Today llama.cpp launch fields, image defaults and asr4all options are hardcoded in the console at `ui/modelSettings.ts:8-23`, `ui/modelSettings.ts:169-178` and `ui/modelSettings.ts:179-183`. Other engines send a schema from `svc/engine_settings.rs:800`. **Proposal:** every setting comes from the service schema with three added fields: `tier` with values `common` or `advanced`, `source`, and `effect`. The schema's `advanced: bool` at `svc/engine_settings.rs:49` is the starting point.

### Proposal: fit that counts context before download

Discover's fit should use the same reservation the Settings tab uses, at the default context, once the header is read. Until then keep today's estimate and mark it as an estimate. This removes the "fits, then doesn't" surprise. Size: medium. The estimate code exists in `svc/engines/memory.rs` and `svc/supervisor/fit.rs`.

---

## 2. Each type

### 2.1 Chat and completions, with vision, thinking and tools

**What the user wants.** Send text, sometimes images, and get a correct finished answer fast. For agents: reliable tool calls and enough context for long sessions. The measure is time from prompt to finished answer plus quality, not tokens per second.

**Engines.** llama.cpp runs GGUF. ik_llama.cpp, mistral.rs and Strata are alternatives the operator picks. vLLM and SGLang run safetensors folders. ExLlamaV3 runs EXL3 folders. FastFlowLM runs on the NPU. DwarfStar4 runs its own DeepSeek V4 files. See `svc/engines/catalog/llm.rs:332-504`, `docs/guide/runtimes.md:119-133`.

**Extra files.**

| File | When | Juiced does today | Evidence |
| --- | --- | --- | --- |
| Vision projector | Model reads images | Downloads with the model. User may pick another or none. Switch **Image input** off later | `docs/guide/models.md:119-120`, `svc/engine_settings.rs:264-272` |
| Drafter | Repository publishes MTP, DFlash or EAGLE-3 files | Preselects the one nearest in precision. Sits out when more than one slot runs | `docs/guide/models.md:141-149`, `docs/guide/settings.md:183-190` |
| N-gram table | Two-part models | Paired by header. Read from disk, no GPU memory | `docs/guide/models.md:120-133` |
| LoRA adapter | User attaches | Architecture must match. Scale -4 to 4 | `docs/guide/models.md:170-188` |

**Common tier today** is everything shown before Advanced: Context, Slots, Run on, KV cache, Flash attention, Prompt batch, Draft ahead, six generation defaults, Prompt cache memory and Image input. See `docs/guide/settings.md:9-59`, `ui/ContextInspector.tsx:155-171`. That is about 14 rows. Too many for a phone, and half of them need research to answer.

**Common tier, proposed.**

| Setting | Default today | How Juiced picks it | Effect in plain words | Why common |
| --- | --- | --- | --- | --- |
| Context per request | 32K, or the trained size if smaller | `DEFAULT_CONTEXT_CAP` at `svc/engines/memory.rs:19`. **Auto** fills the largest that fits | How much conversation and files one request can hold. Bigger reserves more memory even when unused | Agents need 64K to 128K. Only the user knows their workload |
| Slots | 1 | `svc/engines/models.rs:1053` | How many requests run at once. Each slot holds its own context | Two agents at once need two slots. Juiced cannot know |
| Thinking | Model's own default | **Proposal.** Choices come from `thinking.effort_levels`. Today only a reasoning budget exists, `ui/modelSettings.ts:14` | How long the model reasons before it answers when the client does not say. Lower is faster and can be less accurate | Largest single lever on time to done. Glimmer at its default `xhigh` used about 15000 tokens where `low` used 4700 for the same tasks. `.agents/archive/muse-glimmer.md` |
| Temperature | Model file, then family default, then engine | `svc/engines/memory.rs:1076-1079`, `res/architecture_defaults.json` | Lower repeats itself more exactly. Higher varies more | The one sampler people do change. The others move to Advanced |
| Image input | On when a projector is attached | `svc/engine_settings.rs:264-272` | Off frees the projector's memory | Shown only for vision models |

Loading policy stays on Overview as it is.

**What moves to Advanced, and why.**

- **KV cache precision.** It is a fit lever, not a taste. Proposal: when the wanted context does not fit, the context row offers "Fits at 8-bit KV cache" as a one-tap action. The measured cost differs by model. The Qwen4 recipe note says a `q8_0` KV cache was slower on the Radeon 890M. See `svc/model_recipes.json:18`. The settings guide says 8-bit matched 16-bit quality on Qwen4 35B. See `docs/guide/settings.md:42-45`.
- **Flash attention, Prompt batch, Draft ahead.** Tune already measures these and keeps only wins that keep answers right. See `docs/guide/settings.md:112-127`. The user should not need to.
- **Run on, Devices.** Juiced picks. Keep Devices visible when more than one GPU exists, as today.
- **Top P, Top K, Min P, repetition penalty, reasoning budget.** Rarely changed. Recipes and model files set them.
- **Prompt cache memory.** Default 1024 MiB, `svc/engines/memory.rs:14`.

**Advanced tier.** Threads, GPU layers, prompt threads, batch limit, separate K and V cache types, draft method, extra arguments, cache reuse chunk, context checkpoints, engine choice, and each alternative engine's own fields. All exist today. See `docs/guide/settings.md:9-13`, `svc/engine_settings.rs:274-322`.

**Thinking, in detail.**

- Today a request's `reasoning_effort` is fitted to the nearest level the loaded model has, with a warning header. See `svc/model_discovery.rs:356`, `svc/http.rs:2208`, `docs/api/openai.md:37-55`.
- Today there is no per-model default level. I searched for one and found only the per-request path. A client that sends nothing gets the template's default.
- **Proposal.** The Thinking row saves a default level per model. Juiced adds it to a request only when the request sets neither a level nor a thinking switch. It applies at request time, so no reload. Requests under a protected profile are left alone, as they are today for thinking fields. See `docs/api/openai.md:34-35`.

**Sampling by thinking mode.**

- Today sampler defaults are launch flags, one set per model. See `svc/engines/memory.rs:860-873`, `res/architecture_defaults.json:4-21`. I found no code that changes sampling by thinking state. `presence_penalty` appears only in allow lists at `svc/engines/memory.rs:925` and `svc/runtime_arguments.rs:1370`. It is also not a typed option in the console, `ui/modelSettings.ts:8-23`.
- A public Qwen4-35B-A3B setup uses temperature 1.0, top_p 0.95, top_k 20 with thinking, and 0.7, 0.80, 20 with presence_penalty 1.5 without. Source given by the requester: github.com/ChrisTitusTech/qwen4-intelb70-setup. I did not open it.
- **Proposal.** A recipe may hold two sampler sets, `thinking` and `no_thinking`. Juiced fills in sampler fields a request leaves out, by the request's resolved thinking state. This has to happen at request time because launch flags cannot vary per request. A user's saved temperature still wins in both modes.

**Tools.** Nothing to set. Juiced always starts llama.cpp with `--jinja`, `svc/engines/models.rs:1074`, and the check tests tool-call parsing, `svc/barista/tools/check.rs:12`. Keep it that way.

**Verify.** The check, then **Try a model** and **Compare**. Compare already shows first token, total and speed. See `docs/guide/testing.md:87-97`. **Proposal:** show total time first, since that is the agreed measure.

**Connect.** OpenAI `POST /v1/chat/completions`, `/v1/completions`, `/v1/responses`. Anthropic `POST /v1/messages`. Ollama `/api/*`. MCP `POST /mcp`. Clients read `context_length`, `vision`, `thinking` and `tool_calls` from `GET /v1/models`. See `docs/api/openai.md:107-112`.

### 2.2 Embeddings

**What the user wants.** Turn text into vectors for search, usually behind a tool that only needs a URL and a model name.

**Today.**

- Discover recognizes embedding repositories by architecture and tags. See `svc/library/listing.rs:147`, `svc/library/listing.rs:255-264`. The llama.cpp catalog row lists `chat` and `embeddings`, `svc/engines/catalog/llm.rs:341`.
- When a GGUF becomes a model, registration writes the operations `chat/completions`, `completions`, `responses`, or `audio/transcriptions` for a transcriber. See `svc/engines/models.rs:1047-1086`. I found no branch that writes `embeddings` or adds `--embeddings` or `--pooling`. The integration test for embeddings passes `--embedding --pooling mean` and `"operations":["embeddings"]` in a hand-written config. See `juiced/rewrite/rust-tests/tests/real_engine.rs:180`.
- So an embedding GGUF added from Discover looks like it registers as a chat model and cannot serve `/v1/embeddings`. **Unverified on a live host.** Confirm before acting. This is gap G1.

**Setup needed.** The model file only. Juiced must launch llama.cpp in embedding mode. Pooling should come from the file header. Whether llama.cpp reads the pooling type from the GGUF by itself on the pinned build is **unverified**.

**Common tier, proposed.** None. An embedding model has nothing a normal user should tune. The ready line carries the facts a client needs: vector size and maximum input tokens.

One warning belongs on the page, not in settings: vectors from one model or quant cannot be mixed with another's. Changing the model means re-indexing.

**Advanced tier, proposed.** Parallel requests, batch size, pooling override, threads. Some models expect a prefix on queries or documents. That is the client's job. Juiced can show the model card's instruction beside the connect snippet. **Unverified** which families need which prefix.

**Verify.** The Embeddings panel compares cosine similarity of a few lines, `docs/guide/testing.md:74-78`. **Proposal:** a check that embeds two near-identical sentences and one unrelated, and passes when the pair scores higher.

**Connect.** `POST /v1/embeddings`, Ollama `/api/embeddings`, MCP `lemonade_embed`. See `svc/http.rs:331`, `svc/protocols.rs:1594`.

### 2.3 Rerank

**What the user wants.** Reorder search results by relevance to a query.

**Today.** The route exists under `/rerank`, `/reranking` and `/reranker`, and needs a `query` string and a `documents` array. See `svc/http.rs:378-380`, `svc/llama_routes.rs:86-101`. Discover refuses to add a reranker GGUF. See `docs/guide/models.md:99-101`. The open follow-ups say the same: `.agents/work/open-follow-ups.md`, "GGUF rerankers not registered for reranking". The integration test launches one with `--reranking` in a hand-written config, `juiced/rewrite/rust-tests/tests/llama_routes.rs:462`. The console has no rerank panel, `ui/ServiceTest.tsx:16-25`, though it knows the service name, `ui/domain.ts:148`.

So rerank works only for someone who writes the config by hand. Gap G2.

**Setup needed.** The model file. Juiced launches with `--reranking` and registers the `rerank` operation. Detection can use the header: an encoder whose attention is not causal, which Juiced already reads at `svc/profiles.rs:1438-1440`, plus the repository task.

**Common tier.** None. **Advanced.** Parallel requests, threads.

**Verify, proposed.** A panel and a check: one query, three documents, the relevant one ranks first.

**Connect.** `POST /v1/rerank` with `model`, `query`, `documents`.

### 2.4 Classification

**What the user wants.** Label a text, for example phishing or not.

**Today.** ONNX Runtime serves a folder with `model.onnx`, `tokenizer.json` and `config.json`. See `svc/engines/models.rs:289-305`, `docs/guide/runtimes.md:181-187`. `POST /v1/classify` takes `model`, `input` or `text`, and optional `top_k`. See `svc/classify.rs:31-63`. The engine has no adjustable settings, `svc/engine_settings.rs:746-760`. No console panel, `ui/ServiceTest.tsx:16-25`.

**Common tier.** None. **Advanced.** None today. Threads would be the first if needed.

**Verify, proposed.** A panel that shows label scores for a typed text. The check sends one text and passes when scores come back for every label the config declares.

**Connect.** `POST /v1/classify`.

### 2.5 Speech to text

**What the user wants.** Dictation, meeting audio, or short voice commands for a home assistant. For commands, latency matters most.

**Engines today.** whisper.cpp, Parakeet, Moonshine, FUTO transcribe which is English only, and llama.cpp for Cohere Transcribe 2. See `svc/engines/catalog/media.rs:91-188`, `docs/guide/runtimes.md:334-341`.

**Extra files.** Moonshine needs its encoder, decoder, adapter and config files, which Juiced knows as a set, `svc/library/known_layouts.json:22-60`. Cohere Transcribe 2 on llama.cpp is a model plus an audio projector. See `.agents/archive/cohere-transcribe-nano.md`.

**Limits a user will hit.** 8 MiB per upload, `svc/speech.rs:17`. Cohere Transcribe 2 takes at most 35 seconds per request and returns 413 `transcription_too_long` past that, with `json` or `text` only and no `prompt`. See `docs/api/openai.md:136-139`.

**Settings today.** whisper.cpp shows Threads and Beam size, with Flash attention and Best of under Advanced. Parakeet shows Parallel requests and Threads. FUTO shows Threads, Commit, Right context. See `svc/engine_settings.rs:323-377`, `ui/modelSettings.ts:179-183`. Language, prompt and temperature are per request, `svc/speech.rs:61-69`. No per-model default language exists.

**Common tier, proposed.**

| Setting | Default | How Juiced picks it | Effect | Why common |
| --- | --- | --- | --- | --- |
| Default language | Auto detect | Wyoming and realtime already fall back to `auto`, `svc/voice.rs:28-39` | Pinning a language stops wrong guesses on very short clips. **Unverified by measurement here** | The user knows what language their household speaks |
| Keep ready | Follows loading policy | Suggest Hot when Wyoming or realtime uses the model | First command after idle does not wait for a load | Voice feels broken with a cold start |

Threads and Beam size move to Advanced. Nobody should have to choose a beam size to transcribe a clip.

**Advanced tier.** Threads, beam size, best of, flash attention, Parakeet parallel requests, FUTO commit and right context, a default vocabulary prompt.

**Verify.** The Transcription panel records or uploads audio. See `docs/guide/testing.md:41-50`. **Proposal:** a check that transcribes a short known clip and compares words. The clip source is an open decision, see D6.

**Connect.** `POST /v1/audio/transcriptions`, the realtime WebSocket, and Wyoming. See 2.7.

### 2.6 Text to speech, voices and cloning

**What the user wants.** A pleasant voice reading text, with one chosen voice that stays the same across clients.

**Engines today.** Kokoro on CPU with an ONNX model and a voices pack. OpenMOSS on CUDA or Vulkan with GGUF sets. MOSS-TTS needs a 16 GB GPU. See `svc/engines/catalog/media.rs:128-140`, `svc/engines/catalog/media.rs:241-253`, `docs/guide/runtimes.md:342-343`.

**Extra files.** Kokoro's voice pack is a companion with role `voice`, `svc/library/known_layouts.json:5-16`. OpenMOSS models come with an `extras` file, and the registry pairs MOSS-TTS with VoiceGen files, `res/server_models.json:2421`.

**Voices today.**

- Kokoro voices are listed from the retained voice pack without starting a worker. See `svc/supervisor/voices.rs:7-9`. Only Kokoro models are accepted there, `svc/supervisor/voices.rs:13-19`.
- A Kokoro request must name a voice: "A voice is required." `svc/media.rs:1158-1159`. A blend such as `af_sarah.4+af_nicole.6` is accepted, `svc/media.rs:1160-1164`.
- The default voice is `af_heart` when the pack has it, used by Wyoming, `svc/voice.rs:168-176`. The HTTP route has no per-model default.
- Speed is 0.25 to 4, formats are wav, mp3, opus, pcm, input up to 16 KiB. See `svc/media.rs:1186`, `svc/media.rs:1169`, `svc/media.rs:14`.
- OpenMOSS returns wav or pcm, accepts `instructions`, and with MOSS-VoiceGen takes a plain description as `voice`. See `svc/generation.rs:920-940`, `docs/api/openai.md:157-160`.

**Cloning today.** None by reference audio. The OpenMOSS request fields have no audio input, `svc/generation.rs:932-940`. Voice design by description is the closest thing, and only on VoiceGen.

**Common tier, proposed.**

| Setting | Default | How Juiced picks it | Effect | Why common |
| --- | --- | --- | --- | --- |
| Default voice | `af_heart` for Kokoro | The rule at `svc/voice.rs:168-176`, saved per model | Used when a client sends no voice. Today such a request fails | Choosing a voice is the whole point of TTS setup |
| Keep ready | Follows loading policy | Suggest Hot when Wyoming uses the model | No load wait on the first reply | Same reason as speech to text |

**Advanced tier.** Default speed, default format, voice blends, threads, OpenMOSS `instructions` default.

**Proposal: saved voices.** A saved voice is a name stored on the server that maps to a pack voice, a blend, or a VoiceGen description. Clients send the name. It lives in the service config because every client should get the same voice. Reference-audio cloning waits on two things: proof that a pinned engine accepts a reference clip, which is **unverified**, and the user's decision D2.

**Verify.** The Speak panel plays the result, `docs/guide/testing.md:52-61`. **Proposal:** a check that synthesizes one sentence and passes when the audio is not silent and has a plausible length. When a speech-to-text model is enabled, feed the audio back and compare words.

**Connect.** `POST /v1/audio/speech`, `GET /v1/audio/voices?model=ID`, Wyoming.

### 2.7 Realtime and the voice pipeline, with Wyoming

**What the user wants.** Talk to a home assistant and hear an answer. That is three models: speech to text, a chat model, text to speech.

**Boundary.** Juiced serves each model. It does not chain them. Home Assistant's conversation integration owns the chat turn and the tools. See `docs/integrations/home-assistant.md`, "Connect a conversation model separately". This follows the models-not-agents decision.

**Realtime today.** `GET /v1/realtime` is a WebSocket for transcription sessions only. See `svc/realtime.rs:1`, `svc/http.rs:364`. Input is 24 kHz PCM, `svc/realtime.rs:18`. Server voice detection defaults to threshold 0.5, 500 ms of silence, 300 ms of padding, `svc/realtime.rs:96-100`. At most 16 sessions, `svc/realtime.rs:20`. The session sets model, language and prompt, `svc/realtime.rs:179-214`. There is no speech-to-speech session.

**Wyoming today.**

- Off by default. Listens on `0.0.0.0:10300`. Settings are `enabled`, `listen`, `stt_model`, `tts_model`, `tts_voice`. See `svc/wyoming.rs:23`, `svc/wyoming.rs:34-45`.
- No authentication. HTTP keys do not protect it. See `docs/integrations/home-assistant.md`, `docs/guide/access.md:128-130`.
- With `stt_model` unset, every enabled speech model is advertised and a request that names none gets the first. See `svc/wyoming.rs:316-319`, `svc/wyoming.rs:800-812`. Enabling another model can switch Home Assistant without anyone noticing. Recorded as open in `.agents/archive/cohere-transcribe-nano.md`.
- Only English is advertised, whatever the model supports, `svc/wyoming.rs:269`.
- Text to speech is Kokoro only, since voices come from `svc/voice.rs:154-166`.

**Common tier, proposed.** One "Voice pipeline" group under Connect, not per model.

| Setting | Default | Effect | Why common |
| --- | --- | --- | --- |
| Speech to text model | Pinned to the model enabled when Wyoming was turned on | The model Home Assistant gets | Removes the silent switch |
| Text to speech model and voice | First voice model, its default voice | The voice Home Assistant speaks with | The user picks a voice once |
| Language | From the pinned model | What Home Assistant is told is supported | English-only today is wrong for other households |

**Advanced tier.** Listen address, realtime voice detection defaults, session limits.

**Verify, proposed.** A "Test voice turn" button that sends a recorded phrase through the Wyoming listener and plays the reply, with each stage's time. Measured reference: one command end to end through Wyoming on mage took 0.28 to 0.33 s with Cohere Nano and 0.84 s with whisper-large-v3-turbo. `.agents/archive/cohere-transcribe-nano.md`.

**Connect.** Home Assistant's Wyoming integration with host and port 10300. Realtime clients use `/v1/realtime`.

### 2.8 Image generation and editing

**What the user wants.** A picture from a prompt, or an edit of a picture, at a size and speed their GPU can manage.

**Engines today.** sd.cpp on CPU, Vulkan, CUDA, ROCm for GGUF and safetensors. TheNoise on ROCm for split safetensors folders, with no edits or variations. See `svc/engines/catalog/media.rs:107-124`, `svc/engines/catalog/media.rs:257-269`, `docs/api/openai.md:173-175`.

**Extra files.** This is the type where files confuse people most. A modern image model is three or more files.

| File | sd.cpp flag | Evidence |
| --- | --- | --- |
| Diffusion model | `--model` when standalone, else `--diffusion-model` | `svc/engines/models.rs:1101-1106` |
| VAE | `--vae` | `svc/engines/models.rs:873` |
| Fast preview decoder | `--taesd` | `svc/engines/models.rs:874` |
| Text encoders | `--clip_l`, `--clip_g`, `--t5xxl`, `--llm` | `svc/engines/models.rs:878-886` |

Juiced reads tensor names to tell a denoiser from a VAE or text encoder, `svc/engines/models.rs:273-286`. Discover still lists some untyped text encoders as sd.cpp builds. See `.agents/work/open-follow-ups.md`.

**Settings today.** Image defaults: steps, CFG scale, width, height, sampler, scheduler, flow shift, seed. See `ui/modelSettings.ts:169-178`, `docs/guide/settings.md:280-300`. Every one is empty for a model added from Discover, because registration writes no options, `svc/engines/models.rs:1127`. The old registry carried per-model values, for example SD-Turbo at 4 steps and CFG 1.0, `res/server_models.json:2158`. A turbo model at the engine's own default steps and CFG gives slow or poor images. What sd-server's defaults are on the pinned build is **unverified**. This is gap G6.

On Vulkan Juiced adds `--vae-tiling --diffusion-fa`, `svc/engines/models.rs:1119`.

**Common tier, proposed.**

| Setting | Default | How Juiced picks it | Effect | Why common |
| --- | --- | --- | --- | --- |
| Default size | From the family recipe | Recipe by architecture, see section 3 | Bigger takes longer and more memory | People want portrait, landscape, or smaller for speed |
| Steps | From the family recipe | Same | More steps is slower. Turbo models need few | The usual speed and quality lever |

CFG, sampler, scheduler and flow shift move to Advanced. They are model properties that a recipe should set. A user who knows what CFG is can find it there.

**Advanced tier.** CFG scale, sampler, scheduler, flow shift, seed, VAE tiling, offload to CPU, threads, which VAE and text encoder files are bound.

**Editing.** `POST /v1/images/edits` takes one image or up to 8 references, an optional mask, and the same sampling fields. See `docs/api/openai.md:180-198`. Only some models edit well. The registry marks those with an `edit` label, for example Flux-2-Klein-4B at `res/server_models.json:2237`. **Proposal:** the ready line says "Generates and edits" or "Generates only", from the recipe.

**Upscaling.** `POST /v1/images/upscale` validates the body but no model can serve it. See `docs/api/openai.md:105`, `docs/api/openai.md:204-206`. Leave it out of setup until a model exists.

**Verify.** The Images panel, `docs/guide/testing.md:63-72`. **Proposal:** a check that makes one 256 pixel image at the recipe's steps and passes when the image is not a flat color.

**Connect.** `POST /v1/images/generations`, `/v1/images/edits`, `/v1/images/variations`, and AUTOMATIC1111 `/sdapi/v1/*`.

### 2.9 Audio: music and sound effects

**What the user wants.** A music clip from a style and lyrics, or a sound effect from a description.

**Engines today.** ACE-Step for music. ThinkSound and MOSS-SoundEffect for effects. CUDA or Vulkan. See `svc/engines/catalog/media.rs:192-221`, `docs/guide/runtimes.md:343-345`. Each model is a set of files that Juiced downloads together, `docs/guide/runtimes.md:361-366`.

**Request fields.** `prompt`, `lyrics`, `vocal_language`, `duration` up to 600 s, `steps` 1 to 200, `cfg` 0 to 50, `seed`, `description`, `negative_prompt`. See `svc/generation.rs:125-153`, `svc/generation.rs:26-28`, `docs/api/lemonade.md`, "POST /v1/audio/generations". ThinkSound clamps to 1 to 30 s. ThinkSound and MOSS use a fixed seed unless one is sent.

**Settings today.** None. "This engine has no adjustable launch settings." `ui/ContextInspector.tsx:154`.

**Common tier, proposed.** None per model. Length, lyrics and seed are per request and belong in the try panel and the client. One fact goes in the ready line: the longest clip this model makes.

**Advanced tier, proposed.** Default steps and guidance, random seed by default for ThinkSound and MOSS so repeated requests differ. Whether the fixed seed should change is a small decision the user may want. Low priority.

**Verify.** The Audio panel, `docs/guide/testing.md:80-85`. A check is cheap for effects, about 2 s of audio, and slow for music. **Proposal:** check effects automatically, music only on request.

**Connect.** `POST /v1/audio/generations`, reply is WAV.

### 2.10 3D

**What the user wants.** A mesh from one photo of an object.

**Today.** TRELLIS on CUDA, Vulkan, or ROCm gfx1150. Input is one image. Options are `resolution` 512, 1024 or 1536, `bg_removal`, `uv`, `seed`. Juiced registers 512. See `svc/generation.rs:350-369`, `docs/api/lemonade.md`, "POST /v1/3d/generations". Requests take minutes, with a 30 minute deadline, `svc/generation.rs:35`.

**Common tier, proposed.**

| Setting | Default | Effect | Why common |
| --- | --- | --- | --- |
| Default resolution | 512 | Higher is sharper, slower, and needs more GPU memory | The only real quality lever |

**Advanced tier.** Background removal method, UV method.

**Verify.** The 3D panel. No automatic check, it is too slow.

**Connect.** `POST /v1/3d/generations`, reply is a `.glb` file.

### 2.11 Other operations Juiced serves

| Operation | Notes | Evidence |
| --- | --- | --- |
| Tokenize, detokenize, token count | Served by the chat model. No setup | `svc/http.rs:381-382`, `svc/config.rs:217-218` |
| Slots | llama.cpp slot inspection | `svc/http.rs:383-384` |
| NPU chat with FastFlowLM | Own catalog of model families and sizes. Downloads do not resume after a restart | `docs/guide/models.md:215-231` |
| Safetensors chat on vLLM, SGLang | About 10 GB environment. Context defaults to 8192 or less | `docs/guide/runtimes.md:140-143`, `svc/engines/models.rs:18`, `svc/vllm.rs:352-356` |
| Speech-recognition GGUF language models such as Qwen3-ASR | Run as chat with audio input. The transcription endpoint does not use them | `docs/guide/models.md:94-99` |
| Aliases | A stable name that points at a model. Useful so clients survive a model swap | `svc/http.rs:346-347` |

Aliases deserve a place in the connect part of every type: "Clients use `voice-stt`. It points at this model."

---

## 3. Recipes

### What a recipe is today

A recipe is a list of llama.cpp launch flags for one model, with a reason. The file is `svc/model_recipes.json`, schema version 1, four entries. Family sampler defaults live in a second file, `res/architecture_defaults.json`, six architectures. Image defaults live in a third place, the old registry `res/server_models.json`, and only reach models adopted from it.

**Matching today.** By the GGUF `general.basename`, or `general.name` when there is none, case-insensitive. Otherwise by `general.architecture`. First match wins. See `svc/engines/memory.rs:1080-1089`. A recipe cannot match on repository, quant, engine, engine build or hardware.

**Precedence today**, highest first. An earlier source wins for the same flag. See `svc/engines/memory.rs:1146-1207`, `svc/engines/memory.rs:1212-1225`.

1. The request's own value, for per-request fields
2. The user's saved settings and extra arguments
3. Tune's result for this machine
4. The attached drafter's `--spec-type`
5. The recipe
6. An MTP head in the model file
7. Juiced's baseline: `--metrics`, and `--ubatch-size 2048` on a GPU
8. Family defaults from `architecture_defaults.json`
9. The engine's own default

Two more rules. When the model file carries the publisher's sampler in `general.sampling.*`, family sampler flags are dropped so the file's values apply. See `svc/engines/memory.rs:1076-1079`, `svc/profiles.rs:1834-1835`. And models adopted from the old registry skip all of this, `svc/launch_plan.rs:324`.

**Staleness today.** Tune results are marked stale when the engine build changes, `svc/supervisor/fit.rs:1487`. Recipes are not. The Inkling-2-Mini recipe was measured on ROCm at b12870 and says its DSpark drafter gained nothing, `svc/model_recipes.json:13`. The later run at b13741 found Vulkan with DSpark depth 2 best, and the ledger notes that recipes cannot select an engine. `.agents/work/inkling-2-mini.md`.

**What works well and should stay.** The user can turn Juiced defaults off per model. Every applied argument shows its source in Launch command. A release that adds an argument tells the user once. See `docs/guide/settings.md:100-110`, `docs/guide/settings.md:206-225`.

### Proposal: recipe schema version 2

One file, every type, three kinds of content kept apart.

```json
{
  "id": "qwen4-35b-a3b",
  "match": { "basename": "Qwen4-35B-A3B", "task": "chat", "engine": "llama.cpp" },
  "model": {
    "sampling": {
      "thinking":    { "temperature": 1.0, "top_p": 0.95, "top_k": 20 },
      "no_thinking": { "temperature": 0.7, "top_p": 0.80, "top_k": 20, "presence_penalty": 1.5 }
    }
  },
  "speed": [
    {
      "when": { "backend": "rocm" },
      "launch": ["--spec-type", "draft-mtp", "--spec-draft-n-max", "2"],
      "evidence": { "kind": "measured", "host": "Radeon 890M", "build": "b13032", "quant": "UD-IQ4_XS", "source": "svc/model_recipes.json:18" }
    }
  ],
  "load": { "launch": ["--load-mode", "mmap", "--lazy-mode", "on", "-ot", "per_layer_token_embd=CPU"] },
  "evidence": { "kind": "community", "source": "github.com/ChrisTitusTech/qwen4-intelb70-setup", "checked": null }
}
```

**How a recipe is matched.**

| Key | Meaning | Order |
| --- | --- | --- |
| `repo` plus file | Exact repository and file | Most specific, wins first |
| `basename` | GGUF `general.basename` or `general.name` | Second |
| `architecture` | GGUF `general.architecture`, or the checkpoint's architecture | Third |
| `task`, `engine` | Narrow the match. A recipe written for llama.cpp must not apply on ik_llama.cpp | Filters |
| `when.backend`, `when.gpu_family`, `when.min_build` | Narrow one `speed` block | Filters inside the recipe |

Quant is deliberately not a match key for `model` content. A model's sampler does not change with its quant. Quant is recorded as evidence for `speed` content.

**What a recipe may set.**

| Block | Holds | Applies | Why separate |
| --- | --- | --- | --- |
| `model` | Sampler sets by thinking mode, template arguments, image steps, CFG, sampler, size, flow shift, default voice, whether an image model edits | Everywhere the model runs | These are facts about the model |
| `speed` | Prompt batch, draft type and depth, KV cache type | Only where `when` matches | Measured facts about one machine class. Qwen4 at prompt batch 2048 on the RTX 5080 passed 5 of 10 tasks against 15 of 15 at 512, though the ledger calls those counts noisy. `.agents/archive/muse-glimmer.md` |
| `load` | Mapping and tensor placement that do not change answers | Everywhere | Load time only |

A recipe may not set paths, ports, devices, context, slots, or anything in the user's common tier except as the default the user then owns. A recipe never picks the engine or the quant. Those stay with Juiced's hardware logic.

**Precedence, proposed.** Same order as today with two inserts.

1. Request value
2. User's saved setting
3. Tune result for this machine
4. Attached drafter's type
5. Recipe `speed` block whose `when` matches
6. Recipe `model` and `load` blocks
7. Publisher's sampler in the model file
8. MTP head in the file
9. Juiced baseline
10. Family defaults
11. Engine default

The change from today is line 7. Today a recipe's sampler and the file's sampler are not compared, because no recipe sets one. A reviewed recipe should beat the file. A family default should not.

**Evidence and staleness.**

- Every block names its evidence kind: `measured` by this project, `publisher` from the model card, or `community`. The console already has a label for recipes, **Tested recipe**. A `community` or `publisher` block shows as **Suggested by the model card** or **Community setup** so "tested" stays true.
- `measured` evidence records host, engine build, quant and the ledger path.
- A `speed` block older than the running engine's build by a minor version shows "Measured on b13032. This machine runs b13800." It still applies. Tune is offered beside it.
- Recipes with `speed` blocks go in `.agents/UPKEEP.md` with the build they were measured on, so a release check can list which to remeasure.
- A recipe with no `when` match on this machine contributes its `model` block only, and the page says "No speed recipe for this hardware. Run Tune."

**Sampling by mode needs a request-time step.** Launch flags are one set per process. Juiced would fill in missing sampler fields on each chat request by thinking state, the same place it fits `reasoning_effort` today, `svc/http.rs:2208`. That is a behavior change in how Juiced touches request bodies. See decision D3.

### Worked recipes

Each row is a recipe that exists or can be written from material already in the repository. Values not marked otherwise are observed.

| Model or engine | Recipe content | Source | State |
| --- | --- | --- | --- |
| Qwen4-35B-A3B, llama.cpp | `--spec-type draft-mtp --spec-draft-n-max 2 --load-mode mmap --lazy-mode on -ot per_layer_token_embd=CPU`. Depth 2 wrote fresh code at 27.4 tok/s against 23.5 at the default depth and 22.4 without drafting. q8_0 KV, prompt batch 1024 and Vulkan were slower | `svc/model_recipes.json:16-18`, measured on Radeon 890M, ROCm, b13032, UD-IQ4_XS | Exists. Applies on every backend today |
| Qwen4-35B-A3B, sampling | Thinking: 1.0, 0.95, 20. No thinking: 0.7, 0.80, 20, presence_penalty 1.5 | github.com/ChrisTitusTech/qwen4-intelb70-setup, not opened by me | **Proposal, community evidence.** Its template has `low`, `high`, `xhigh` and no `medium`, `.agents/work/inkling-2-mini.md` |
| Muse Glimmer, llama.cpp | `--spec-draft-n-max 7 --ubatch-size 512`. Depth 7 wrote code at 13.8 tok/s against 12.6 at depth 5. Prompt batch 512 read at 164 tok/s against 132 at 2048 | `svc/model_recipes.json:21-23`, Radeon 890M, ROCm, b13741, UD-Q4_K_XL with DFlash | Exists, matched by architecture |
| Muse Glimmer, thinking default | Default is `xhigh`. On mage `low` finished five tasks in 561 and 883 s with 13 of 13 right, `medium` in 1000 s, `xhigh` in 2542 s | `.agents/archive/muse-glimmer.md` | **Proposal** to carry a default level. See D1 |
| Inkling-2-Mini, llama.cpp | `--spec-type ngram-mod --cache-type-k q8_0 --cache-type-v q8_0 --ubatch-size 1024` | `svc/model_recipes.json:11-13`, Radeon 890M, ROCm, b12870 | Exists and is stale. b13741 found Vulkan, prompt batch 2048, DSpark depth 2 best: read 309, 289, 260 and write 17.8, 17.2, 15.9 tok/s at 4K, 16K, 32K. `.agents/work/inkling-2-mini.md` |
| Qwen3-Coder-Next, llama.cpp | `--spec-type ngram-simple`. File rewrites 22.8 to 48.9 tok/s, chat unchanged | `svc/model_recipes.json:6-8`, Radeon 890M | Exists |
| qwen35, qwen35moe family | `--temp 1.0 --top-p 0.95 --top-k 20 --min-p 0.00 --repeat-penalty 1.0`, template `preserve_thinking: true` | `res/architecture_defaults.json:16-21` | Exists as a family default. Would become `model` blocks |
| gemma4 family | `--temp 1.0 --top-p 0.95 --top-k 64` | `res/architecture_defaults.json:4-6` | Exists |
| Cohere Transcribe 2 Nano, llama.cpp | Model plus audio projector, build b13729 or newer, 35 s per request, `json` or `text`. On mage 12.1% WER at 75 ms against whisper-large-v3-turbo's 14.0% at 668 ms on 60 commands | `.agents/archive/cohere-transcribe-nano.md`, `docs/guide/runtimes.md:336` | Runs today. A recipe would hold the limits for the ready line. English only was tested |
| Kokoro v1 | `kokoro-v1.0.onnx` with `voices-v1.0.bin`, default voice `af_heart` | `svc/library/known_layouts.json:5-16`, `svc/voice.rs:169` | Exists in two places. Would become one recipe |
| SD-Turbo, SDXL-Turbo | 4 steps, CFG 1.0, 512 by 512 | `res/server_models.json:2158` | Registry only. **Proposal** as an image recipe |
| SD 1.5, SDXL Base | 20 steps, CFG 7.5, 512 and 1024 square | `res/server_models.json:2205`, `res/server_models.json:2221` | Registry only |
| Flux.2 Klein 4B | 4 steps, CFG 1, 1024 square, text encoder `qwen_3_4b`, VAE `flux2-vae`, edits | `res/server_models.json:2237` | Registry only |
| Qwen-Image | 20 steps, CFG 2.5, sampler euler, flow shift 3.0, `--diffusion-fa --offload-to-cpu` | `res/server_models.json:2279` | Registry only |
| Z-Image Turbo | 9 steps on sd.cpp, CFG 1, 1024 square | `res/server_models.json:2329` | Registry only |
| Anima Base and Turbo on TheNoise | 30 steps CFG 4, and 8 steps CFG 1.0 | `res/server_models.json:2490`, `res/server_models.json:2530` | Registry only |
| llama.cpp engine baseline | Context 32K cap, 1 slot, `--jinja`, `--slots`, prompt batch 2048 on GPU, prompt cache 1024 MiB against the engine's 8192 | `svc/engines/memory.rs:9-19`, `svc/engines/memory.rs:1059`, `svc/engines/models.rs:1047-1076` | Exists in code |
| sd.cpp on Vulkan | `--vae-tiling --diffusion-fa` | `svc/engines/models.rs:1119` | Exists in code |
| mistral.rs on CUDA | KV cache size set to Juiced's estimate so the engine does not claim the whole GPU | `docs/guide/settings.md:340-343` | Exists in code |
| ExLlamaV3 | Cache sized to one full context | `docs/guide/settings.md:356-357` | Exists in code |

The image rows show the problem plainly. The knowledge exists but is tied to named registry entries. A Flux.2 Klein from any other repository gets none of it.

One caution on image recipes. Telling a turbo model from its base by file name would break the 2026-12-10 decision that evidence comes from headers before names. Match image recipes by exact repository plus header architecture. Where the header cannot tell turbo from base, leave the defaults empty and show the model card's values, as **The model card suggests** already does for llama.cpp flags. See `svc/library/card.rs:1-11`.

---

## 4. Gaps, plan and decisions

### Gap table

Size: S is under a day, M is a few days, L is a week or more. Priority: P0 is broken behavior, P1 is the core of this design, P2 can wait.

| # | Today | Missing or badly placed | Proposed change | Size | Pri |
| --- | --- | --- | --- | --- | --- |
| G1 | GGUF registration writes chat operations for every non-transcriber file, `svc/engines/models.rs:1047-1086`. Test config adds `--embedding --pooling mean` by hand, `rust-tests/tests/real_engine.rs:180` | Embedding GGUFs from Discover likely cannot serve `/v1/embeddings`. Unverified live | Confirm on a host. Register embedding files with the `embeddings` operation and embedding launch flags | M | P0 |
| G2 | Rerank route exists, `svc/http.rs:378-380`. Discover cannot add a reranker, `docs/guide/models.md:99-101` | No way to set up rerank without a hand-written config | Detect by header, register with `rerank` and `--reranking` | M | P0 |
| G3 | Wyoming with `stt_model` unset uses the first enabled model, `svc/wyoming.rs:800-812` | Enabling a model can switch Home Assistant silently | Pin the model when Wyoming is turned on. Warn when unset and more than one exists | S | P0 |
| G4 | About 14 chat settings before Advanced, `ui/ContextInspector.tsx:155-171` | Common tier is not small. KV cache, flash attention, prompt batch need research | Common tier of five. Move the rest to Advanced. Offer 8-bit KV from the context row when it would make the context fit | M | P1 |
| G5 | Per-request effort fitting only, `svc/model_discovery.rs:356` | No per-model default thinking level | Thinking row saved per model, applied when a request sets none | M | P1 |
| G6 | Discover-added image models get no defaults, `svc/engines/models.rs:1127`. Values exist per registry entry, `res/server_models.json:2158` | Turbo models run at engine defaults | Image recipes by repository and architecture | M | P1 |
| G7 | Recipes match basename or architecture only, `svc/engines/memory.rs:1080-1089` | No engine, backend or build condition. Speed flags measured on ROCm apply on CUDA | Schema version 2 with `model`, `speed`, `load` blocks and `when` | L | P1 |
| G8 | One sampler set per model, `res/architecture_defaults.json` | No sampling by thinking mode. `presence_penalty` is not a typed option, `ui/modelSettings.ts:8-23` | Two sampler sets in recipes, filled in at request time | M | P1 |
| G9 | Check covers chat only, `svc/barista/tools/check.rs:1-3` | No automatic proof for other types | A check per type, section 2 | L | P1 |
| G10 | No rerank or classify panel, `ui/ServiceTest.tsx:16-25` | Cannot try them in the console. Already listed as G8 in `.agents/work/engine-refresh.md` | Two small panels | S | P1 |
| G11 | Settings fields hardcoded in the console for llama.cpp, images and asr4all, `ui/modelSettings.ts:8-23`, `169-183` | Two sources of truth. No tier field | Service schema carries every setting with `tier`, `source`, `effect` | L | P1 |
| G12 | Kokoro requires a voice per request, `svc/media.rs:1158-1159` | No per-model default voice on HTTP. No saved voices | Default voice per model. Saved voices in service config | M | P2 |
| G13 | Recipes carry no build or date, `svc/model_recipes.json` | Stale recipes look current. Inkling is the example | Evidence fields, a console note, an UPKEEP entry | S | P2 |
| G14 | Wyoming advertises `en` only, `svc/wyoming.rs:269`. TTS is Kokoro only, `svc/voice.rs:154-166` | Wrong for other languages. OpenMOSS cannot serve Wyoming | Advertise the pinned model's languages. Allow OpenMOSS | M | P2 |
| G15 | Discover fit leaves out context and buffers, `docs/guide/models.md:159-161` | A model can fit in Discover and not in Settings | Use the Settings reservation at the default context once the header is read | M | P2 |
| G16 | No per-model default language for speech to text, `svc/speech.rs:61-69` | Short clips rely on detection | Default language row | S | P2 |
| G17 | Three recipe stores: `svc/model_recipes.json`, `res/architecture_defaults.json`, `res/server_models.json` image defaults, plus `known_layouts.json` for file sets | Knowledge about one model is split | Fold the first three into schema version 2. Leave file layouts where they are | M | P2 |
| G18 | No reference-audio voice cloning, `svc/generation.rs:932-940` | Asked for in the request | Wait for D2 and an engine check | L | P2 |

### Phased plan

**Phase A, fix what is broken.** G1, G2, G3. Start by confirming G1 on a live host with one embedding GGUF. No console design work, so no design review needed.

**Phase B, the common tier.** G4, G5, G10, G16, and the ready line and connect snippet for every type. This is a moderate console change, so it goes through the Fable design review before release, per the 2026-12-11 decision. Console work is for core maintainers.

**Phase C, recipes version 2.** G7, G8, G6, G13, G17. Ship the schema and migrate the four existing recipes and six family defaults first, with no behavior change. Then add `when` to the speed flags. Then image recipes. Then sampling by mode, after D3.

**Phase D, checks and schema.** G9, G11. The checks can land one type at a time. Embeddings and rerank checks are cheapest and prove Phase A.

**Phase E, voice.** G12, G14, the voice pipeline group, G18 if approved.

G15 fits anywhere after Phase B.

### Decisions only the user can make

| # | Question | Recommendation | Why |
| --- | --- | --- | --- |
| D1 | May a recipe set a model's default thinking level? | Yes, but only with measured time-to-done evidence, shown as a tested recipe and changeable in the Thinking row | Glimmer at `xhigh` took about four times as long as `low` with no measured gain on those tasks. Leaving the model default makes the user research it. But pass counts in the ledgers are noisy, so the bar for evidence should be stated |
| D2 | Is reference-audio voice cloning in scope? | Not yet. Ship default voices and saved voices by name or description first | No pinned engine is shown to accept a reference clip. Cloning a real person's voice also needs their consent, so it should be an operator action with the clip stored on the server |
| D3 | May Juiced fill in sampler fields on a request by thinking mode? | Yes, only for fields the request leaves out, never under a protected profile, and visible in request history | It is the only way to get two sampler sets. Juiced already rewrites thinking fields in the same place |
| D4 | Move KV cache, flash attention, prompt batch and draft ahead out of the common tier? | Yes | They need research to answer. Tune and recipes answer them. The context row can still offer 8-bit KV when it helps |
| D5 | Should speed flags measured on one backend apply on another? | No. Apply `model` and `load` blocks everywhere, `speed` blocks only where `when` matches, and offer Tune elsewhere | The Qwen4 recipe was measured on ROCm only. Prompt batch results differed between mage and kdesk |
| D6 | Where does the speech-to-text check's clip come from? | Generate it with an enabled text-to-speech model when there is one. Otherwise skip the check and say why | Shipping a recorded clip in the repository is a licensing choice that is yours |
| D7 | Match image recipes by file name to tell turbo from base? | No. Exact repository plus header architecture only | Keeps the evidence-over-filenames decision. Coverage will be narrower |
| D8 | Should community setups such as the Qwen4 one ship as recipes without a measurement here? | Ship them labeled as community, not tested, and measure Qwen4's two sampler sets on mage before calling it tested | The recipe file's own rule says to add a recipe only with a measurement behind it, `svc/model_recipes.json:2` |

### What I am unsure of

- **G1 is read from code, not run.** A path I did not find could register embedding models correctly. It needs one live test.
- **The Qwen4 sampler values** come from the requester's note. I did not open the repository, and I do not know Qwen4's GGUF architecture name, so I cannot say whether the `qwen35moe` family default already gives it the thinking values.
- **sd-server's default steps and CFG** on the pinned build are not checked, so the size of G6 is an inference from the registry carrying explicit values.
- **llama.cpp pooling from the GGUF header** is not checked on the pinned build.
- **Whether moss-tts-server accepts reference audio** is not checked.
- **The claim that a pinned language helps short clips** is general knowledge about speech models, not a measurement from this project.
- Line numbers were read on `main` at 028861dc while another agent was editing code in the same checkout. A few may have shifted.
