# Change model settings

Every model works without setup. Its page starts with one line on what it does
as it is set up now, for example **Chat with images. 32K context per request,
2 requests at once.** **Settings** shows what people often change, and
**Advanced** the rest.

## Edit a model

1. Open the model and select **Settings**.
2. Change what you need. The line under each setting says what it does and
   whether you, Juiced or the model chose its value. The (i) says more.
3. Select **Save**. A loaded model shows **Save and reload** and restarts with
   the new settings.

| Model | Settings | With **Advanced** on |
|---|---|---|
| Chat on llama.cpp | Context per request, slots, thinking, temperature, image input | Run on, speed and memory, other generation defaults, runtime, extra arguments |
| Speech to text on whisper.cpp or llama.cpp | Language | Threads, beam size and the engine's other options |
| Text to speech | Voice, saved voices | The engine's settings, if it has any |
| Images | Width, height, steps | CFG scale, sampler, scheduler, flow shift, seed |
| Chat on another engine | Context, parallel requests, KV cache size, temperature | The rest of that engine's settings |
| Embeddings, rerank, audio, 3D | Nothing to set up | The engine's settings, if it has any |

When a setting that only Advanced shows was saved for the model, Settings names
it under **Also set for this model**. **Show advanced** opens it.

**Context per request** is the most tokens one request can use. New models
start at 32K, or the trained size when that is smaller. **Auto** fills in the
largest context that fits the memory budget at the current slot count, and
**Max** the size the model was trained for. The line below the field shows the
maximum, and how much fits when that is less. A larger context reserves more
memory whether or not a request uses it.

**Slots** is how many requests the model serves at once. Each slot holds its own
context, so two coding-agent threads never take room from each other. Changing
Slots keeps the context per request and updates the memory estimate; the line
beside the field shows how many slots fit at that context. Empty uses the slots
in the model's launch arguments. A request that finds every slot busy waits up
to 5 minutes for one to free up. With `--kv-unified` in **Extra arguments**, the
slots share one context instead.

When the model's engine sees more than one device, such as two GPUs, Settings
shows **Devices**. Clear a device to keep the model off it,
for example to leave a second GPU for another model; llama.cpp splits the model
across the devices left, by their free memory. Each device shows its free
memory, and the memory estimate lists what each device holds. A machine with
one GPU doesn't show the choice.

**Thinking** is the level a chat model uses when a request doesn't choose one.
**Off** makes it answer directly. A model lists its own levels once it is
loaded. A request that sends a level or its own thinking switch keeps it, so
clients can still choose. Only llama.cpp and ik_llama.cpp models have it.

**Temperature** applies when a request doesn't send one. Where a
[recipe](#recipes) has sampler values for the model, saving a temperature turns
them off.

If the context you type doesn't fit but would with an 8-bit KV cache, Settings
offers **Use 8-bit**.

**Language** is what a speech-to-text model expects when a request doesn't name
one. **Detect** lets the model decide, which can go wrong on short clips.

**Voice** is who a text-to-speech model speaks as when a request doesn't name a
voice. Home Assistant hears it too, unless it names another voice itself or you
chose one under **Connect → Wyoming**. Try voices in [Test services](testing.md#test-speech).

**Saved voices** gives a voice a name of your own that any client can send:

1. Select **New voice** and type a name.
2. On a Kokoro model, choose a voice, and a second one under **Mix with** to
   blend the two. On an OpenMOSS model, describe the voice in words. How closely
   the model follows a description depends on the model; MOSS-VoiceGen is made
   for it.
3. Select **Listen** to hear it before you save. This loads the model.
4. Select **Save voice**. It now appears under **Voice**.

**Edit** changes a saved voice and keeps its name. When you remove a voice,
requests that send its name stop working, and Home Assistant hears the model's
default instead. **Undo** puts it back for a few seconds.

**Image input** lets a chat model with a vision projector read images. Turn it
off to run it as text only and save the projector's memory. It saves as soon as
you change it and restarts a loaded model.

**Thinking**, **Language** and voices save as soon as you choose them and apply
from the next request, without a reload. The other settings wait for **Save**. A
Juiced version without one of these settings can't start with a configuration that
has it saved. Before you go back to an older version, set them to their first
choice and remove saved voices.

**Speed and memory**, with **Advanced** on, holds the settings that change speed
and memory most, for llama.cpp models:

- **KV cache**: **16-bit**, **8-bit** or **4-bit** for the memory that holds
  each request's context. 8-bit halves it and 4-bit quarters it, so more context
  or slots fit. On Qwen4 35B, 8-bit measured the same quality as 16-bit and
  4-bit lost a little. Advanced sets the key and value caches separately.
- **Flash attention**: **Auto**, **On** or **Off**. It computes attention
  exactly, in less memory and usually faster, and doesn't change replies. A
  quantized V cache needs it, so Settings refuses 8-bit or 4-bit with **Off**.
- **Prompt batch**: prompt tokens read at once (`--ubatch-size`). Juiced uses
  2048 on a GPU, which read prompts about 11% faster than llama.cpp's 512
  without pausing other requests for longer. Juiced uses 512 when that keeps
  the whole model on the GPU, or when 2048 would move more than two more layers
  of experts to system memory. It can't exceed the batch limit (`--batch-size`,
  2048 by default).
- **Draft ahead**: shown when the model drafts tokens by default, from an MTP
  head in its file or an attached drafter. It guesses several tokens and checks
  them in one step, so chat is often a third faster with the same replies; the
  line below shows how many drafts were accepted. Turn it off to save a little
  memory.

Each line says where its value comes from, such as **From engine default** or
**From model file**. A value you set shows **Set for this model**; **Use
default** goes back to what Juiced or the engine picks.

An empty field shows what applies instead. Under **Advanced**, `0.9 (profile)` is a value the
profile already passes to the engine, and `Default 0.8` is llama.cpp's default.
Clients read the tokens one request can use from `context.per_request_tokens` in the model catalog, see
[Juiced management](../api/juiced.md#discover-models-for-a-client).

Generation defaults (temperature, top P, top K, min P, repetition penalty and
reasoning budget) apply when a request does not set its own value. A reasoning
budget of `0` turns thinking off; `-1` is unlimited.

**Extra arguments** are passed to llama-server after Juiced's own, for example
`--chat-template-kwargs '{"enable_thinking":false}'`. Quote values that contain
spaces. Flags that have their own field, and the host, port, model, projector
and cache paths, are refused. The speculative type (`--spec-type`) has its own
field under Advanced; its `--spec-ngram-*` sizes and `--spec-draft-n-max` /
`--spec-draft-n-min` go here. A separate draft model (`--spec-draft-model`,
`-md` and the other `--spec-draft-*` flags) is refused. Download a drafter with
the model in Discover instead; a speculative type you set still wins over the
drafter's own.

Models adopted from Juiced 0.9 keep their `llamacpp_args`: typed flags such as
`--temp` show as the profile value, the rest appear under **Extra arguments**.
Per-backend arguments (`llamacpp.rocm_args`, `vulkan_args`, `cpu_args`, and the
same for sd-cpp and whisper.cpp) are used for the backend the host runs, unless
the model saved its own arguments.

## Check a model

**Check** on a model's Overview sends the model short real requests. Each line
passes, fails or is skipped with a short reason; hover it for the full text.

A chat model is asked for a reply, and for a tool call, the thinking switch and
an image when it declares them. The check also shows its decode speed, and the
chat line shows how long the reply took.

Other models get one request with a known answer:

| Type | Passes when |
|---|---|
| Embeddings | Two similar sentences score closer than an unrelated one |
| Rerank | The document with the answer comes first |
| Transcription | It hears at least half the words of a short English clip |
| Speech | One sentence comes back audible and not too short or long |
| Images, music, sound, 3D and classifiers | The request succeeds |

Juiced runs the check by itself after a chat, embedding, rerank, transcription
or speech model starts with new settings or a new engine. The other types take
longer, so they wait for you. **Run check** runs it again, and **Load and
check** loads an On demand model first.

## Juiced defaults

**Juiced defaults** in Settings lists what Juiced adds when the model starts and
where each argument comes from: a recipe for that model, something its file
declares (such as an MTP head for faster decoding), or native Juiced's default for
its model family. Juiced works these out at every start, so a newer release
improves existing models on their next load. When a later release adds an
argument this browser has not seen for the model, Settings says so once, with
**OK** and **Turn off**. The first time you open the model nothing is shown. Your own settings and
extra arguments always win. Turn the switch off to start the model with only your
settings; a loaded model restarts.

### Recipes

A recipe holds what is known about one model. Select (i) beside a value for the
reason and where it comes from:

| Label | Meaning |
|---|---|
| **Tested recipe** | Measured by the Juiced project. The note names the hardware, engine build and quant, and says when this machine runs another build |
| **Model card** | The publisher's own advice |
| **Community setup, not tested** | Someone else's setup that Juiced hasn't measured |

Speed settings apply only on the engine and GPU backend they were measured on,
such as llama.cpp with ROCm. On another setup, Settings says so and **Tune for this machine** finds the
best values instead.

Some recipes also fill in values per request, without a restart:

- **Sampler values.** Qwen, for example, publishes one set for when the model
  thinks and another for when it answers right away. Juiced adds the matching set
  to a request that sets no sampler value at all. A request that sets even one,
  such as the temperature, is left alone. So is a model with a sampler value
  saved in its settings.
- **Thinking level.** Where tests showed a lower level finishes the same work
  sooner, **Thinking** offers it as the default, for example
  **Tested default (Low)**. Choose any other level to replace it.

**Diagnostics → Requests** shows what Juiced added to each request. Turn
**Juiced defaults** off to stop all of it.

An image model downloaded from a repository Juiced knows starts with that
model's steps, CFG scale and size. They are ordinary settings you can change.

### Tune

**Tune for this machine** tries a larger prompt batch, flash attention and
speculative decoding, measuring prompt, chat and code-rewrite speed, and keeps a
change only when it is clearly faster. A model with more than one slot is also
measured with every slot busy at once (**All slots**), the way several coding
agents use it; a change that slows that down is not kept, even when one request
alone gets faster. Speculative decoding most often does this. Tune also checks the answers: it asks the
same questions at temperature 0 with every setting, and a change that gets one
wrong that the current settings got right is not kept, however fast it is. The
results table marks those answers. If a kept change writes noticeably different
text, Tune says so when it finishes. It reloads the model several times and
takes a few minutes. It never changes your saved settings, and it skips any
option you have set yourself. Tune needs Juiced defaults turned on, because its
results apply through them. Kept changes show as **Measured here**; **Clear tuned**
removes them. Results apply only to the engine version Tune measured. After an
engine change, Settings says so and the model starts without them until you
tune again.

Empty generation fields show the value that applies, such as `1 (model file)`
for a model whose file names its publisher's temperature.

### From a script

Thinking, language and voices have their own route, which needs the admin key when
access keys are on. It changes only the keys you send, and `null` clears one:

```bash
curl --fail-with-body http://localhost:8080/v1/models/your-model-id/request-defaults \
  -H 'Content-Type: application/json' \
  -d '{"thinking":"low"}'
```

The other settings:

```bash
curl --fail-with-body http://localhost:8080/v1/models/your-model-id/options
curl --fail-with-body http://localhost:8080/v1/models/your-model-id/options \
  -H 'Content-Type: application/json' \
  -d '{"expected_revision":7,"options":{"context_tokens":32768,"temperature":0.6,"top_k":20,"flash_attention":"on","cache_type_k":"q8_0","cache_type_v":"q8_0","speculative":"none"},"extra_args":["--jinja"]}'
```

`GET` returns `saved` (the options you set), `effective_launch` (what the engine
starts with, including values from the profile's arguments), `defaults`
(llama.cpp's own) and `extra_args`. `options` replaces all typed options, so send
the full set; `extra_args` is optional and replaces the extra arguments. Option
keys: `context_tokens`, `threads`, `gpu_layers`, `parallel_slots`, `batch_size`,
`ubatch_size`, `batch_threads`, `flash_attention` (`auto`, `on`, `off`),
`cache_type_k` and `cache_type_v` (`f16`, `bf16`, `f32`, `q8_0`, `q5_1`, `q5_0`,
`q4_1`, `q4_0`, `iq4_nl`), `speculative` (`none` turns drafting off, or a
llama.cpp `--spec-type` such as `draft-mtp`; several may be joined with
commas), `temperature`, `top_k`, `top_p`, `min_p`,
`repeat_penalty`, `reasoning_budget` and `devices` (llama.cpp device names
separated by commas, such as `CUDA0,CUDA1`, or `none` for the CPU). Add `"apply":"reload"` to restart a
loaded model. With access keys on, `POST` needs the admin key.

Settings of models adopted into a native settings store edit only the context.

### Prompt caching

With **Advanced** on, llama.cpp models show **Prompt caching** below the launch
settings, saved with its own **Save** button:

- **Prompt cache memory** (MiB) keeps recent prompts' KV cache in memory, so a
  returning conversation doesn't re-read its start. `0` turns it off. Empty uses
  Juiced's default of 1024 MiB.
- **Cache reuse chunk** reuses cached pieces of at least
  that many tokens after earlier text changed, and **Context checkpoints** sets
  how many snapshots sliding-window and hybrid models keep per request.

These flags have their own settings, so **Extra arguments** refuses them. Scripts
send them as `engine_settings`, for example
`{"expected_revision":7,"engine_settings":{"cache_ram_mib":2048,"cache_reuse":256}}`.
**Other quants** doesn't copy them.

### Companions and image input

**Companions** lists the files that run beside a llama.cpp model, each with its
size. Select (i) beside **Companions** for what each one does.

- **Vision projector** lets the model read images. Turn **Image input** off to
  run a vision model as text only: Juiced leaves the projector out of the
  launch and its memory out of the reservation. The projector stays on disk.
  Scripts send `{"engine_settings":{"vision":false}}`.
- **Drafter** guesses the next few tokens for the model to check. Juiced starts
  llama.cpp with `-md` and the drafter's `--spec-type` (`draft-mtp`,
  `draft-dflash` or `draft-eagle3`). The drafter sits out, with the reason
  shown, while more than one slot runs, when **Extra arguments** choose a
  `--spec-type` without a draft model, or on an engine other than llama.cpp. A
  llama.cpp build older than b11393 shows **Needs an engine update**. The
  reservation adds the drafter's weights, its own context and a work buffer.
  Tune or a recipe sets `--spec-draft-n-max`. **Detach** removes the drafter from
  the model. See [Add a drafter](models.md#add-a-drafter-later).
- **Adapter** shows the attached LoRA adapter. Change **Scale** and select
  **Save scale**, or **Detach** it. See
  [Attach an adapter](models.md#attach-an-adapter).

A change applies when the engine next starts.

### Copy settings to other quants

**Other quants** in **Settings** copies context, threads, GPU layers, slots,
batching, attention and KV cache, generation defaults and extra arguments to the
quants you tick. A setting that doesn't fit a quant stays as it is. Scripts can
limit the copy with `fields` (`context_tokens`, `threads`, `gpu_layers`,
`parallel_slots`, `batching`, `attention`, `sampling`, `extra_args`) on
`POST /v1/models/{model}/variants`.

## See the launch command

**Launch command** in Settings lists every argument the engine starts with, for
every engine Juiced starts. Select **Launch command** to open the list. A loaded
model shows the command it is running; otherwise the list is what the next load
would use. Each argument names where it came from; select (i) beside it for why:

| Label | Source |
|---|---|
| **Your setting** | A launch setting, engine setting or extra argument you saved |
| **Model file** | Something the model's file declares, such as its trained context |
| **Model repository** | A companion file Juiced chose from the repository, such as a projector or drafter |
| **Tested recipe** | A [recipe](#recipes) measured for this model |
| **Model family** | Native Juiced's default for the model's family |
| **Measured here** | A Tune result for this machine |
| **This machine** | A placement Juiced worked out for the memory free now |
| **Juiced** | How Juiced starts and reaches the engine: port, host, model path, alias and cache |

When one source replaces another, the replaced value shows underneath, for
example **Model file said 131072** under a context you set to 8192.

A drafter shows as `-md` from **Model repository**, with the `--spec-type` its
kind needs. If your settings or Tune set `--spec-type` instead, the drafter's
kind shows underneath. An adapter you attached shows as `--lora` or
`--lora-scaled` from **Your setting**. With **Image input** off, `--no-mmproj`
shows as **Your setting** with the projector it leaves out underneath.

Models added before this release don't have a record of what Juiced chose when
it added them. Their arguments show as **Your setting** with a note that some
may be Juiced's own.

### Models that don't fit on the GPU

A model that doesn't fit in GPU memory runs partly from system memory. A
mixture-of-experts model (a model file with experts) keeps some of its experts
there, and any other model keeps some of its layers there. Before starting a
model on a GPU build of llama.cpp, Juiced runs the engine's `llama-fit-params`
with the model's launch settings and passes its placement explicitly: `-ngl` for
the layers on the GPU, `-ot` for the expert weights kept in system memory, `-ts`
for a split across GPUs, and `--fit off` so the engine keeps that placement at
load. **Launch command** shows a **This machine** row for each of these and a
line above the list, such as **Split with system memory**.

- A model that fits keeps every layer on the GPU. For a model without experts,
  256 MiB to spare is enough, because each layer in system memory slows every
  reply.
- GPU layers, a tensor split or `--n-cpu-moe` from your settings, a recipe or
  Tune win, and Juiced leaves the placement to them. A recipe's own `-ot`
  patterns, such as keeping token embeddings on the CPU, are kept alongside
  Juiced's.
- If `llama-fit-params` is missing or fails, the model starts with every layer
  on the GPU as before, and the line above the list says why.
- The placement depends on the memory free when the model starts, so it can
  differ from one load to the next. Juiced measures again at each start. **Launch
  command** and the memory estimate reuse a measurement for up to 30 seconds.
- ik_llama.cpp has no `llama-fit-params`. On its GPU builds Juiced passes `--fit`,
  and the engine places the experts or layers itself while it loads. `--fit-margin`
  is the memory it leaves free, including what the projector needs. The same
  settings that win over Juiced's placement on llama.cpp turn this off.
- mistral.rs places layers itself, but not while it has a fixed KV cache. When the
  model doesn't fit, Juiced leaves out the **KV cache size** it chose. A size you
  set stays.
- `llama-fit-params` sizes the model alone. Juiced widens the memory it leaves
  free on each GPU (`--fit-target`) by the drafter, the adapter and, unless
  **Image input** is off, the projector, so they fit beside the placement.
- A per-layer table given with `--ple` is passed to `llama-fit-params` too, so it
  measures the files the model starts with. llama.cpp keeps that table in system
  memory either way, so a recipe's `-ot per_layer_token_embd=CPU` is left out of
  the measurement, which refuses any `-ot`, and stays in the launch.

The memory estimate above the settings uses the same placement.

### What the model card suggests

For a llama.cpp model whose Hugging Face repository Juiced knows, **The model
card suggests** lists the flags from the `llama-server`, `llama-cli` and
`llama-mtmd-cli` commands in the repository's README. Paths, hosts, ports, model
names, prompts and flags llama.cpp doesn't know are left out. Each flag is marked
**Juiced passes the same**, **Juiced passes** with Juiced's value and its source
when they differ, or **Juiced doesn't pass this**. Juiced never applies these
flags; to try one, add it under **Extra arguments**. Discover shows the same
suggestions in a quant's detail panel.

## Set image defaults

An image model's **Settings** tab has **Image defaults**: width, height and
steps, and with **Advanced** on CFG scale, sampler, scheduler, flow shift and
seed. They apply to every image
request that leaves the field unset, from any client. They are the image worker's
launch settings, so they take effect on the next load. A loaded model shows
**Save and reload**.

```bash
curl --fail-with-body http://localhost:8080/v1/models/your-image-model-id/options
curl --fail-with-body http://localhost:8080/v1/models/your-image-model-id/options \
  -H 'Content-Type: application/json' \
  -d '{"expected_revision":7,"image_defaults":{"steps":8,"width":1024,"height":1024,"cfg_scale":null},"apply":"reload"}'
```

`GET` returns `image_defaults` with `steps`, `cfg_scale`, `width`, `height`,
`sampling_method`, `scheduler`, `flow_shift` and `seed`; `null` means the engine
default. `POST` changes only the keys you send, and `null` clears one. Use the
`revision` from `GET` as `expected_revision`. Without `"apply":"reload"`, unload
the model first. With access keys on, `POST` needs the admin key. Models adopted from Juiced 0.9 keep their `image_defaults` and
recipe options here.

## Set speech options

**Language** is described under [Edit a model](#edit-a-model). The rest needs
**Advanced** on.

asr4all (FUTO) models have **Threads**, **Commit** and **Right context**. From a script, send `asr_options` the same way as `image_defaults`:
`{"expected_revision":7,"asr_options":{"threads":4,"commit":null}}`.

whisper.cpp models show **Threads**, **Flash attention**, **Beam size** and
**Best of**. Parakeet models show **Parallel requests** and **Threads**. Scripts
send these as `engine_settings`, like the vLLM settings below.

ds4 models show **Context** and, with **Advanced** on, **Threads** and
**Prefill chunk**.

## Set launch settings for other engines

The sections below list every setting an engine has. Without **Advanced**,
Settings shows its context, parallel requests, KV cache size and temperature.

## Set ik_llama.cpp launch settings

ik_llama.cpp models show llama.cpp's settings without **Cache reuse chunk**, and:

- **Repack weights at load:** rearranges weights for faster CPU math. The model
  then loads into RAM instead of being mapped from disk.
- **MLA mode**: `1` to `3` for DeepSeek models, trading KV
  cache size against speed. Other models ignore it.
- **Attention batch limit**: MiB the attention step may
  use at once, which caps its buffer on long contexts.

Scripts send `engine_settings` such as `{"run_time_repack":true,"mla":3}`.

## Set mistral.rs launch settings

mistral.rs models show:

- **Context and requests:** **Context** and **Parallel requests**.
- **KV cache:** **Paged attention** (Auto turns it on for CUDA builds),
  **KV cache size** in GiB, and **KV cache precision** (`f8e4m3` halves its
  memory). The size applies only with paged attention, so leave it empty on
  the CPU build.
- **Prompt caching:** **Cached prefixes**, the number of earlier prompts whose
  KV cache is kept for reuse. `0` turns prefix caching off.
- **Batching**: **Batch tokens** and **Prefill chunk**.

On CUDA, Juiced sets the KV cache size to its memory estimate when the model is
added, so the engine does not claim the rest of the GPU. Changing **KV cache
size** moves the model's memory reservation by the same amount. Scripts send
`engine_settings` such as `{"kv_cache_bytes":1073741824,"kv_cache_type":"f8e4m3"}`.

## Set ExLlamaV3 launch settings

ExLlamaV3 models show:

- **Context and requests:** **Context** and **Parallel requests**. Parallel
  requests share one cache.
- **KV cache:** **KV cache size** in tokens and **KV cache precision**. The size
  must be a multiple of 256 and at least the context. `Q8` halves cache memory;
  `Q6` and `Q4` save more.
- **Batching**: **Prefill chunk**.

Juiced sizes the cache to one full context when the model is added. Changing the
cache size or precision moves the model's memory reservation with it. Scripts
send `engine_settings` such as `{"kv_cache_tokens":16384,"kv_cache_type":"Q8"}`.

## Set SGLang launch settings

SGLang models show:

- **Context and requests:** **Context** and **Parallel requests**. Parallel
  requests share one KV cache.
- **KV cache:** **KV cache size** in tokens, at least the context, and **KV cache
  precision** (`fp8_e4m3` and `fp8_e5m2` halve its memory).
- **Prompt caching:** **Prefix caching**, on by default, keeps finished requests'
  KV cache for reuse; turn it off to free that memory for running requests.
  **Host memory cache** moves prefixes evicted from GPU memory to host memory;
  with **Advanced** on, **Host memory cache size** sets its GiB.
- **Batching** and **Execution**: prefill chunk, mixing
  prefill with decoding, eager mode and torch compile.
- **Sampling defaults:** temperature, top P, top K (`-1` for no limit), min P
  and repetition penalty, for requests that don't set their own.

Changing the KV cache size or precision moves the model's memory reservation
with it. Scripts send `engine_settings` such as
`{"kv_cache_tokens":32768,"kv_cache_type":"fp8_e4m3","hierarchical_cache":true}`.

## Set KTransformers launch settings

KTransformers models show SGLang's settings and:

- **Experts on the GPU:** experts of each layer kept in GPU memory. Lower it when
  the GPU runs out of memory; raise it when memory is free.
- **CPU threads:** threads that compute the other experts.
- **Read long prompts on the GPU:** with **Advanced** on, the prompt length from
  which experts pass through the GPU one layer at a time. `0` turns it off.

## Set Strata launch settings

Strata models show:

- **Context and requests:** **Context**, whose KV cache the engine reserves at
  start, and **Parallel requests**. Empty decodes one request at a time; 2 to 8
  decode together, each with its own KV cache in VRAM.
- **KV cache:** **KV cache precision**. `fp16`, `fp8` and `fp4` leave more VRAM
  for experts; empty keeps FP32.
- **Prompt caching:** **Prompt checkpoints**, conversation checkpoints of about
  118 MB of RAM each that save re-reading a follow-up turn (`0` turns them off).
  With **Advanced** on, **Parked conversations** sets the MiB of RAM that keep
  conversations another request displaced.
- **Decoding**: **MTP drafts**, the tokens the MTP layer
  drafts per step. Empty starts without the MTP layer.

Scripts send `engine_settings` such as
`{"context_tokens":16384,"kv_cache_type":"fp8","prefix_cache_count":2}`.

## Set vLLM launch settings

vLLM models show their launch settings in groups:

- **Context and requests:** **Context** (longest prompt plus reply) and
  **Parallel requests**.
- **KV cache:** **KV cache size** in GiB and **KV cache precision** (`fp8`
  halves its memory).
- **Prompt caching:** **Prefix caching** reuses the cache of a shared prompt
  start such as a system prompt.
- **Batching** and **Execution**: batch tokens, chunked
  prefill and eager mode.
- **Sampling defaults:** temperature, top P, top K, min P and repetition
  penalty, for requests that don't set their own.

A switch's **Default** leaves the choice to vLLM. Changing the KV cache size
changes the model's memory reservation, and Juiced refuses a size that would
exceed the resident budget. From a script, send `engine_settings` the same way as
`image_defaults`:

```json
{"expected_revision":7,"engine_settings":{"kv_cache_type":"fp8","prefix_caching":true,"kv_cache_bytes":4294967296}}
```

`GET` returns `engine_settings` with a `schema` (groups and fields, with limits
and choices) and the current `values`.

## Return to defaults

Empty a field and save. An empty field is different from entering zero.

## Verify a change

With **Advanced** on, **Setting sources** lists each setting's **Saved** and
**Running** value and where it came from. **restart** marks a saved value that the
running engine does not use yet.

Send a small representative request through **Test services** or your client.
Check the model's state, any error, and the output. Compare one change at a time
if you are investigating quality or speed.

The [conversation cache](cache.md) controls prompt reuse separately from these
settings. [Runtimes and hardware](runtimes.md) covers the engine choice.
