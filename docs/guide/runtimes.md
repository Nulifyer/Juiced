# Choose runtimes and hardware

Each model runs on one installed engine build, such as llama.cpp Vulkan or
llama.cpp CPU. Juiced picks the build when you add a model. You can install
other builds and switch a model to one of them.

## Inspect the host

1. Open **Engines & hardware**. The **Engines** tab opens.
2. Check the machine summary at the top. It lists the CPU, memory, GPUs and NPUs
   that Juiced detected. **No access** means the container cannot open that
   device, so builds for it will not run.
3. Find the engine in the list. Each build is a chip:
   - ★ marks the build Juiced picks for new models on this machine.
   - Select a build with a download icon to install it. Its progress shows on the
     chip and under **Models → Downloads**.
   - ✓ marks an installed build, with the number of models that use it.
   - **Update** followed by the build name installs a newer release.
4. Turn on **Show all** to list builds this host cannot install. Hover a build
   to see why.

A detected device, an installed engine, and a compatible model are separate
requirements. Complete an inference test after all three are available.

## Update an engine

Engines update with Juiced. Each Juiced release names one build of every engine,
and the [release notes](https://github.com/Nulifyer/Juiced/releases) list the
engines it changed. Juiced never fetches a newer engine than its release names.

Update the Juiced container and restart it. Once your Hot models have loaded on
their current build, Juiced:

1. Downloads the new build of each engine you have installed and checks it against
   the digest pinned in the release.
2. Moves the models to it. A loaded or Hot model restarts on the new build. A model
   that is serving a request moves when it is idle. A model that does not start on the
   new build goes back to the one before.
3. Removes older builds that no model uses. The build a model ran on before the
   update stays, so you can move back.

**Engines & hardware** shows the download, and the engine's details then name any
model that went back or stayed. If a download fails, Juiced tries it again twice, five
minutes apart, and the build then shows **Update** so you can start it yourself. The next
start finishes anything that was left. An engine you installed from a later release than the one Juiced
names stays as it is.

If a new build misbehaves, return a model to the build it ran on before with **Roll
back to previous**, as under [Switch a model's engine](#switch-a-models-engine). Keep the new
build installed: Juiced does not repeat an update it already has, so the model stays
where you put it until the next Juiced update that brings a newer build.

The Python engines (vLLM, SGLang, KTransformers and ExLlamaV3) do not update on their own, because their
models cannot be moved between environments. Select **Update** to install the new
environment, then remove the models that use the old one and add them again. Remove the
old environment once nothing uses it.

To stop an install, select **Cancel** beside its progress, in the engine's details or
under **Models > Downloads**. Juiced deletes what it downloaded. Once it is saving the
finished build, the install can no longer be cancelled.

To delete an older build, select the engine, then **Remove** on that build. When models
can still go back to it, Juiced names them and asks first. They keep running on their
current build. Python environments no model uses are also listed under
[Reclaim space](storage.md#reclaim-space).

Set `JUICED_ENGINE_UPDATES=manual` to start every engine update yourself: builds
then show **Update** and nothing downloads until you select it. The offline artifact
source policy also stops engine downloads.

### Where engines come from

A new Juiced release follows within a day of new engine builds, once its tests
pass. When they changed, llama.cpp, ik_llama.cpp, whisper.cpp and
stable-diffusion.cpp answer a real request on a CPU first. GPU and NPU builds do
not run on their device before the release.

Most binary engines come from
[engine-builds](https://github.com/Nulifyer/engine-builds). Within a day of each
upstream release, it either builds the release from source or copies upstream's
own files unchanged. Each GPU build targets one CUDA architecture or ROCm GPU
family, so downloads stay small.
The family builds hold code for gfx1030, gfx1031, gfx1032, gfx1034, gfx1100,
gfx1101, gfx1102, gfx1200 and gfx1201. Radeon iGPUs such as the 780M (gfx1103)
and the 680M (gfx1035) have no ROCm build, so they use Vulkan.
FUTO transcribe comes from its own repository,
[futo-transcribe](https://github.com/Nulifyer/futo-transcribe), which builds
each new FUTO commit the same way. vLLM, SGLang and KTransformers come from PyPI and ExLlamaV3
from its project's release wheel, each with every package pinned by its hash.

Strata and the Python engines change less often: a person moves them, because no
automatic test runs them.

## When an engine build can't run a model

A new model family often needs a newer engine build than the one installed.
When a llama.cpp, ik_llama.cpp or mistral.rs worker exits during a load, Juiced
reads the worker's log. It names the reason if the engine says it does not know
the model's architecture, a tensor type, a metadata key, a tensor, the tokenizer
or a launch flag. The model's **Overview** tab then shows, for example, "This
llama.cpp build (version b13046) can't run qwen9", with the engine's own log line
under **Engine log**.

- If this version of Juiced comes with a newer build than the one installed, select
  **Update llama.cpp to b13146** to install it in place. Load the model again once
  the update finishes.
- If you already have that build, the notice names the other installed or
  installable engines that read the same files. Select **Open** to go to that
  engine, then add the model again with it. A later Juiced release may bring a
  build that runs the model.
- **Try anyway** starts the load again without the warning.

Juiced remembers the refusal in `engine-support.json` in the configuration
folder, so a load that will fail does not unload other models first. What it
covers depends on the reason:

- An unknown architecture covers that build and architecture. Another model of
  the same architecture on the same build shows the warning before it loads.
- An unknown tensor type, metadata key, tensor, tokenizer or launch flag covers
  only that model as it was set up. Other models of the same architecture load
  as usual. Changing the model's settings or files clears the warning.

Updating the engine's backend clears what Juiced remembered for it, and so does a
successful **Try anyway**. Only the log text is used. Juiced keeps no list of
supported architectures.

## Text engines

| Engine | Backends | Runs | Needs |
|--------|----------|------|-------|
| llama.cpp | CPU, Vulkan, CUDA, ROCm | GGUF | The matching GPU and driver |
| llama.cpp HRX | HRX | GGUF | Radeon gfx1100 or gfx1151 (Linux) |
| vLLM | CUDA, ROCm | Transformers checkpoint folders (safetensors) | NVIDIA sm_75 or newer; Radeon gfx110X, gfx1150, gfx1151, gfx120X |
| SGLang | CUDA | Transformers checkpoint folders, chosen in place of vLLM | NVIDIA sm_80 or newer |
| KTransformers | CUDA | Mixture-of-experts checkpoint folders larger than the GPU, chosen in place of vLLM | NVIDIA sm_86, sm_89 or sm_120; a CPU with AVX2; RAM for the whole model |
| DwarfStar4 | ROCm | Its own DeepSeek V4 GGUFs | Radeon gfx1151 |
| ik_llama.cpp | CPU, CUDA | GGUF chat models, chosen in place of llama.cpp | An x86_64 CPU with AVX2; NVIDIA sm_75 or newer |
| mistral.rs | CPU, CUDA | GGUF chat models, chosen in place of llama.cpp | Any x86_64 CPU; NVIDIA sm_80 or newer |
| Strata | CUDA | Qwen3.6-35B-A3B GGUFs, chosen in place of llama.cpp | NVIDIA sm_75 or newer, driver 580.65 or newer |
| ExLlamaV3 | CUDA, ROCm | EXL3-quantized checkpoint folders | NVIDIA sm_75 or newer; Radeon gfx1150, gfx1151 |
| FastFlowLM | NPU | FLM checkpoints | XDNA2 NPU |
| ONNX Runtime | CPU | Exported encoder classifiers | Any x86_64 or arm64 CPU |

With **Show all** on, **Engines & hardware** lists every build. A build this host
cannot run shows the reason, such as a missing GPU or an unsupported GPU target.
Ryzen AI LLM and Metal builds exist only for Windows and macOS, so the container
shows them as unsupported.

Engines install into the data volume, never into the image. vLLM installs as a
Python environment of about 10 GB and needs that much free space before the
download starts. Its CUDA build comes from hash-pinned wheels. Its ROCm build is
the portable environment the native release used.

## Run an original checkpoint on vLLM

1. Download the checkpoint from **Models → Discover**: search for the repository,
   select the row that reads **Checkpoint · vLLM** and **Download**. See
   [download an original checkpoint](models.md#download-an-original-checkpoint).
   A folder already on disk that holds `config.json` and the `.safetensors` files,
   such as a Hugging Face cache snapshot under an import root, can be added in
   place instead.
2. Select **Install**. Juiced installs vLLM on its CUDA or ROCm backend first
   when it is missing.
3. Load the model. The first start compiles kernels and can take several
   minutes; later starts reuse the compile cache.

Juiced sizes the KV cache for the registered context and caps
`--gpu-memory-utilization` to its estimate. Requests that ask for more output
tokens than the context leaves are reduced to fit.

Adding a model also picks vLLM's reasoning and tool-call parsers from the
checkpoint's architecture, so replies carry `reasoning_content` and parsed
`tool_calls` instead of raw tags:

| Family | Reasoning parser | Tool-call parser |
| --- | --- | --- |
| Qwen3, Qwen3 MoE, Qwen3-Next | `qwen3` | `hermes` |
| Qwen3.5 and later, Qwen3-Coder | `qwen3` (not Coder) | `qwen3_coder` |
| Qwen2.5 | none (`deepseek_r1` for QwQ) | `hermes` |
| gpt-oss | `openai_gptoss` | `openai` |
| GLM-4.5, GLM-4.6, GLM-4.7 | `glm45` | `glm45`, or `glm47` for 4.7 |
| MiniMax-M2 | `minimax_m2_append_think` | `minimax_m2` |
| Seed-OSS | `seed_oss` | `seed_oss` |
| Gemma 4 | `gemma4` | `gemma4` |
| Llama 4, Llama 3.x | none | `llama4_pythonic`, `llama3_json` |

Other families start without parsers. Models added before this release keep the
arguments they were added with; remove and add them again to pick up the parsers.

## Classify text

Download a text classifier from **Models → Discover** with the **Classify** task
(for example `lemonade-sdk/phishing-email-detection-distilbert-ONNX`) and add it,
or add a folder with `model.onnx`, `tokenizer.json` and `config.json` (an
`optimum-cli export onnx` classifier). Juiced installs ONNX Runtime if needed. Send
`POST /v1/classify` with `model` and `input`; the reply lists label scores.

## Switch a model's engine

1. Install the build you want under **Engines & hardware**.
2. Open the model under **Models** and unload it.
3. On the **Settings** tab, turn on **Advanced**.
4. Under **Engine**, choose the build in **Switch to**, then select **Switch engine**.
5. Load the model and test a request.

The previous build stays available. Select **Roll back to previous** to return to
it. Switching does not change the weights, settings or loading policy.
Saved conversations restore only with the engine build that made them, so an engine
update starts them again from the full prompt.

To keep a llama.cpp model on its GPU build but run it on the processor, select
**CPU only** under **Run on** in **Launch settings**. **GPU** offloads every layer.

## Reuse a GGUF

The llama.cpp CPU, Vulkan, ROCm and CUDA builds can all run the same GGUF file.
The host must support the selected build.

Other engines need their own architecture, tokenizer and file support.
A successful llama.cpp load does not mean the same file works on vLLM or
FastFlowLM. vLLM runs original checkpoint folders, not GGUF. DwarfStar4 runs only
its own GGUFs. Choose it with the `engine` field of `POST /v1/juiced/models/add`.

## Run a checkpoint on SGLang

SGLang is a second engine for Transformers checkpoint folders. Juiced never picks
it on its own. It keeps finished requests in a radix-tree prefix cache, so a
shared system prompt or an earlier turn is not read again, and it can move
evicted prefixes to host memory instead of dropping them. Upstream publishes no
ROCm wheels, so SGLang runs on NVIDIA GPUs only.

1. Download the checkpoint from **Models → Discover**, or pick a checkpoint
   folder's `config.json` on the server, as for vLLM.
2. Under **Engine**, select **SGLang**.
3. Select **Download** or **Install**. Juiced offers to install SGLang when it is
   missing.

SGLang installs as a Python environment of about 11 GB. The first load compiles
its kernels for the GPU and can take several minutes; later loads reuse the
compiled kernels. On an RTX 5080 with an 8-core CPU, the first load of
Qwen3-0.6B took about 3 minutes and later loads under a minute. From a script, send `"engine": "sglang"` to
`POST /v1/juiced/models/add`.

Juiced sizes the KV cache to one full context, shared by up to 4 parallel
requests, and picks the same reasoning and tool-call parsers as for vLLM, under
SGLang's names. SGLang models show **Prefix caching**, **Host memory cache**, the
KV cache size and precision, and sampling defaults. Extra arguments accept
reviewed `launch_server` flags, such as `--schedule-policy` and
`--speculative-algorithm`.

## Run a large MoE checkpoint on KTransformers

KTransformers runs a mixture-of-experts checkpoint that is too big for the GPU. The
attention, the KV cache and as many experts as fit stay on the GPU. The CPU computes
the other experts from RAM, in the precision the checkpoint was published in. Juiced
never picks it on its own.

You need:

- An NVIDIA RTX 30, 40 or 50 series GPU, or another with sm_86, sm_89 or sm_120.
- A CPU with AVX2. AVX-512 is faster, and GLM-5.3-Flash needs it.
- GCC 15 or older when you run Juiced without its container, which has its own.
- About as much free RAM as the model is large:

| Checkpoint | Size |
|------------|------|
| `Qwen/Qwen3-30B-A3B-GPTQ-Int4` | 17 GB |
| `Qwen/Qwen3.5-35B-A3B-FP8` | 38 GB |
| `Qwen/Qwen3-Coder-Next-FP8` | 80 GB |
| GLM-5.3-Flash FP8 | 330 GB |

It also runs GLM-4.7, MiniMax-M2 and DeepSeek V3 checkpoints. The weights must be
BF16, FP8 or GPTQ 4-bit. Models that run Python code from the checkpoint, such as
Qwen4 and Kimi K2 on this engine, are not offered, because Juiced never runs a
model's own code. Run their GGUFs on llama.cpp.

1. Download the checkpoint from **Models → Discover**, or pick a checkpoint
   folder's `config.json` on the server, as for vLLM.
2. Under **Engine**, select **KTransformers**.
3. Select **Download** or **Install**. Juiced offers to install KTransformers when
   it is missing. It takes about 12 GB.

The first load compiles kernels, and so does the first reply. On an RTX 5080 with an
8-core CPU, the first load of `Qwen/Qwen3-30B-A3B-GPTQ-Int4` took 13 minutes and the
first reply two more. Later starts reuse the compiled kernels.

At each start, Juiced picks how many experts go on the GPU from the memory that is
free then. It uses about nine tenths of the physical cores. Change both with
**Experts on the GPU** and **CPU threads** in the model's settings.

## Run a GGUF on ik_llama.cpp

ik_llama.cpp is a llama.cpp fork that is often faster on the CPU and when a large
MoE model is split between the CPU and the GPU. It also runs its own IQ_K
quantizations. Juiced never picks it on its own. AMD hosts get its CPU build
only, which needs a CPU with AVX2.

1. In **Models → Discover**, select a GGUF chat quant, or pick a `.gguf` file from
   the server or this computer.
2. Under **Engine**, select **ik_llama.cpp**.
3. Select **Download** or **Install**. Juiced offers to install the ik_llama.cpp
   build for this machine when it is missing.

The CUDA build downloads about 750 MB, because it includes the CUDA runtime and
cuBLAS. Each one is built for one GPU generation. From a script, send
`"engine": "ik_llama.cpp"` to `POST /v1/juiced/models/add`.

ik_llama.cpp models show the llama.cpp settings except **Cache reuse chunk**,
plus **Repack weights at load** and, with **Advanced** on, **MLA mode** and
**Attention batch limit**. Extra arguments accept its own flags, such as `-ser`
and `-ot`, and refuse llama.cpp flags it does not have.

## Run a GGUF on mistral.rs

mistral.rs is a second engine for GGUF chat models. Juiced never picks it on its
own. On NVIDIA it uses paged attention, which shares one KV cache across
parallel requests. AMD hosts get its CPU build only, because upstream publishes
no ROCm or Vulkan build.

1. In **Models → Discover**, select a GGUF chat quant, or pick a `.gguf` file from
   the server or this computer.
2. Under **Engine**, select **mistral.rs**.
3. Select **Download** or **Install**. Juiced offers to install the mistral.rs
   build for this machine when it is missing.

The same file can be added again under another name on llama.cpp. From a script,
send `"engine": "mistralrs"` to `POST /v1/juiced/models/add` or in the `then`
object of `POST /v1/juiced/library/pull`. mistral.rs loads one GGUF file, so
split GGUFs stay on llama.cpp.

Use [published variants](variants.md) when another format or quant is needed.

## Run Qwen3.6-35B-A3B on Strata

Strata runs one model family, Qwen3.6-35B-A3B and fine-tunes of it such as
Ornith-1.5-35B-A3B, from GGUF files that carry the MTP layer. It keeps the
experts that do not fit in VRAM in RAM and uses the MTP layer to draft tokens.
The 4-bit file is about 23 GB, so plan for that much RAM beside the GPU. Juiced
never picks Strata on its own, and Discover hides it for GGUFs of other
architectures. Adding another GGUF on Strata is refused. It chats in text only:
a vision projector downloaded with the model stays unused, and images need
llama.cpp.

1. In **Models → Discover**, search for `Qwen3.6-35B-A3B-MTP-GGUF` and select a
   quant, or pick a `.gguf` file from the server.
2. Under **Engine**, select **Strata**.
3. Select **Download** or **Install**. Juiced offers to install Strata when it is
   missing.

Strata installs from two GitHub release assets: its CUDA engine package and its
Control bundle, which carries its own Python and the server that drives the
engine. The first load reads the whole file; on an RTX 5080 with 32 GB of RAM,
Qwen3.6-35B-A3B UD-Q4_K_XL loaded in about 2 minutes and decoded at about
100 tokens per second. A request that sets no temperature runs greedy, so the
MTP drafts can be used. From a script, send `"engine": "strata"` to
`POST /v1/juiced/models/add`.

## Run an EXL3 model on ExLlamaV3

ExLlamaV3 runs EXL3 quants: checkpoint folders whose `config.json` names the
`exl3` quantization method. Juiced serves them through TabbyAPI, which is part of
the ExLlamaV3 engine. It installs as a Python environment: about 9 GB on NVIDIA
and 7 GB on Radeon gfx1150 or gfx1151. Its ROCm port is new upstream, so
expect rough edges on Radeon.

1. In **Models → Discover**, set **Any engine** to **ExLlamaV3** and search for
   a model, such as `Qwen3 exl3`.
2. Pick a bitrate. Some publishers keep each bitrate on its own branch, such as
   `4.0bpw` or `6.0bpw`. Discover lists each branch as its own choice.
3. Select **Download**. Juiced offers to install ExLlamaV3 when it is missing.

An EXL3 folder already on the server is added like any checkpoint folder: pick
its `config.json`. vLLM cannot run EXL3 folders, so Juiced always chooses
ExLlamaV3 for them. The first load compiles kernels and can take a few minutes.

## Speech, audio, image and 3D engines

Install these from **Engines & hardware**. Juiced picks the build for your
hardware and lists builds your machine can't run, with the reason, under
**Show all**. Each engine downloads a pinned release that is checked against its
published SHA-256.

| Engine | Used for | Linux builds | Notes |
| --- | --- | --- | --- |
| llama.cpp | Speech to text with Cohere Transcribe 2 | CPU, Vulkan, CUDA, ROCm | Up to 35 seconds of audio per request. Needs build b13729 or newer. |
| whisper.cpp | Speech to text | CPU, Vulkan, ROCm | NPU and Metal builds need Windows or macOS. |
| Parakeet | Speech to text | CPU | |
| Moonshine | Speech to text | CPU | |
| FUTO transcribe | Speech to text | CPU | English only. |
| Kokoro | Text to speech | CPU | Metal needs macOS. |
| OpenMOSS | Text to speech, sound effects | CUDA, Vulkan | Needs a GPU with 16 GB for MOSS-TTS. |
| ACE-Step | Music | CUDA, Vulkan | |
| ThinkSound | Sound effects | CUDA, Vulkan | |
| sd.cpp | Images, video | CPU, Vulkan, CUDA, ROCm | |
| TheNoise | Images, video | ROCm (gfx1150, gfx1151, gfx1152) | |
| TRELLIS | Image to 3D mesh | CUDA, Vulkan, ROCm (gfx1150) | |

- **CUDA builds** of OpenMOSS, ACE-Step, ThinkSound and TRELLIS bundle CUDA 13, so
  they need NVIDIA driver 580 or newer. TRELLIS needs an RTX 30-series GPU or newer.
  The OpenMOSS CUDA build also needs a CPU with AVX-512; on other CPUs Juiced
  offers only its Vulkan build.
- **AMD GPUs** run OpenMOSS, ACE-Step and ThinkSound with their Vulkan builds. Their
  ROCm releases are built for other GPU targets against a ROCm version Juiced
  doesn't pin.
- **TheNoise** bundles Python, PyTorch and ROCm, so its install is about 1.8 GB to
  download and 6 GB on disk. Its first image after loading is slow while PyTorch
  compiles kernels. The gfx103X, gfx110X and gfx120X bundles are not offered,
  because they ship as split archives.

### Add a generation model

1. Open **Models**, then **Discover**, and pick the **Audio** or **3D** task.
2. Download the model. ACE-Step, ThinkSound, TRELLIS and OpenMOSS models come as a
   set of files, and Juiced downloads all of them.
3. The model is under **Installed** when the download finishes. Juiced installs
   its engine first when it is missing.
4. Try it in **Test services → Try a model**. An audio model makes a clip from a
   prompt and optional lyrics. A 3D model turns an object photo into a `.glb` file.

ACE-Step 1.5 Turbo is the smallest music set (about 3.3 GB). TRELLIS.2 Q4 is the
smallest 3D set (about 6.5 GB with BiRefNet). Generation models load only when a
request arrives if their policy is On demand, and loading can take a minute.

### Parakeet models from an earlier Juiced

If your v0.9.2 volume had a Disabled Parakeet model, adoption waits for its
engine. Install the Parakeet CPU build in **Engines & hardware**. Juiced then
registers the model, still Disabled. Enable it in **Loading policy**.

For tuning a model's launch settings, see [model settings](settings.md).
