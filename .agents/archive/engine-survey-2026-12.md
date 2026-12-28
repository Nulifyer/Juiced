# Inference engine survey for a Juiced-owned engine

Status: complete
Closing note (2026-12-28): research input; its choices are in work/engine-refresh.md.

Date: 2026-12-06. Scope: groundwork survey only, with no code changes.

## How to read this report

- A claim with a link was checked against that source in this session. Most
  sources are project READMEs, release pages, vendor blogs or news articles.
  Independent benchmarks are rare, so vendor and author speed figures are
  marked as claims.
- **‡** marks facts from my own knowledge of project documentation up to about
  mid-2026. I did not re-check them in this session. Treat them as likely but
  unverified, especially version numbers and licenses.
- **(unverified)** marks conflicting sources, or a single secondary source.
- "Juiced today" refers to `juiced/BACKENDS.md` and `docs/guide/runtimes.md` in
  `/home/kyle/Projects/juiced-qwen4`.

## Summary

1. No single existing engine covers every format and every device. Every engine
   is good at one of three things:
   - **Breadth:** llama.cpp/ggml runs on every device with one format (GGUF).
   - **Throughput and day-0 architectures:** vLLM and SGLang lead on
     server-class CUDA and ROCm.
   - **One target:** some engines tune hard for one device or model family, such
     as FastFlowLM (XDNA2), ExLlamaV3 (CUDA, EXL3), MLX (Apple), Basalt
     (Blackwell sm_120) and DwarfStar4 (DeepSeek V4).
2. New architectures ship faster than anyone can write kernels for them.
   Qwen4-35B-A3B (Dec 4 2026) combines Gated DeltaNet, a new sparse attention
   (QSA), hashed n-gram embeddings, 4-stream gated residuals, an MTP head, and a
   KV cache trained for NVFP4
   ([vLLM blog](https://vllm.ai/blog/2026-12-04-qwen4-35b-a3b)). vLLM supported
   it on day 0. llama.cpp merged initial support on Dec 3
   ([tproger](https://tproger.ru/news/v-llama-cpp-dobavili-podderzhku-modelej-novogo-semejstva-qwen4)).
   Small engines (Strata, Basalt) had it within days, but only for one hardware
   class
   ([menetray](https://menetray.com/en/blog/qwen4-came-out-today-i-tested-it-basalt-vllm-and-strata-and-its-all-beta)).
3. **Recommendation.** Build the Juiced engine as a *planner and normalization
   layer* over existing engines, then own kernels only where nobody else is
   optimizing. For this user that means gfx1150 plus XDNA2. Building an "any
   format, any hardware" runtime from scratch would take dozens of
   engineer-years, plus permanent work to keep up with new architectures.
4. **On the user's HX 370:**
   - Memory bandwidth limits speed (about 90–120 GB/s, depending on RAM type).
   - The best engine today is llama.cpp Vulkan for decode, ideally running MoE
     models with about 3B active parameters, with speculative decoding.
   - The NPU suits FastFlowLM for small or background models, and NPU prefill
     offload in the hybrid build.
   - vLLM ROCm is officially supported on gfx1150. It is the day-0 fallback for
     new architectures, not the fastest path.

---

## Part 1: Engine catalog

Each entry lists the fields the brief asks for: formats, hardware, distinctive
techniques, license and language, maturity, and how quickly it adds new
architectures.

### 1.1 LLM engines: portable / local-first

#### llama.cpp (ggml-org)
- **Formats:** GGUF only. The GGUF quant types are:
  - K-quants (Q2_K to Q6_K)
  - I-quants (IQ1_S to IQ4_XS)
  - Q4_0 and Q8_0
  - MXFP4 (gpt-oss)
  - F16 and BF16

  Conversion scripts turn HF safetensors into GGUF ‡.
- **Hardware:**
  - CPU: x86 with AVX2, AVX-512 and AMX; ARM with NEON and SVE.
  - GPU: CUDA, HIP/ROCm, Vulkan, Metal, SYCL, OpenCL (Adreno), MUSA and CANN.
  - Other backends: Hexagon, an OpenVINO backend for Intel CPU, GPU and NPU
    ([OpenVINO blog](https://medium.com/openvino-toolkit/openvino-lands-in-llama-cpp-run-gguf-models-on-intel-cpu-gpu-and-npu-d6fca1d633e8)),
    and RPC for multiple hosts.
  - ggml v0.23 added Apple RDMA as an RPC transport
    ([v0.4.0 release](https://newreleases.io/project/github/ggml-org/llama.cpp/release/v0.4.0)).
  - Upstream has no XDNA NPU backend. AMD's own docs say llama.cpp supports
    only the iGPU
    ([search summary of ryzenai.docs.amd.com](https://ryzenai.docs.amd.com/_/downloads/en/latest/epub/)).
- **Techniques:**
  - `llama-server` with parallel slots, continuous batching, prompt and prefix
    cache reuse, and slot save/restore ‡.
  - Flash attention, and sparse flash attention from ggml 0.23.
  - KV cache quantization (q8_0, q4_0 and others) ‡.
  - Tensor overrides (`-ot`, `--cpu-moe`, `--n-cpu-moe`) to keep MoE experts in
    RAM
    ([HF guide](https://huggingface.co/blog/Doctor-Shotgun/llamacpp-moe-offload-guide)).
  - Speculative decoding with a draft model, n-gram lookup and DFlash2
    ([v0.4.0](https://newreleases.io/project/github/ggml-org/llama.cpp/release/v0.4.0)).
  - Grammar-constrained output (GBNF and JSON Schema), Jinja chat templates,
    and per-family tool-call parsers ‡.
  - Multimodal input through `mtmd`, including video arguments in v0.4.0.
  - Lazy tensor loading (`--lazy-mode`).
  - LoRA hot-swap ‡.
- **License and language:** MIT; C and C++.
- **Maturity:** the most widely deployed local engine. Releases ship several
  times a day (bNNNNN builds), now alongside semver tags such as v0.4.0.
- **New architectures:** fast, usually within days, through community and
  vendor contributors. A new architecture often lands without its optimizations
  at first. For example, `qwen4exp` had tensor-split disabled initially
  ([semanticdiff](https://app.semanticdiff.com/gh/ggerganov/llama.cpp/commit/36b10154383b60eb15baac2c7a40d2a5f784faa7)).
  Qwen4 PR #33626 was merged Dec 3 2026. Which numbered release includes it is
  unverified.

#### ik_llama.cpp (Iwan Kawrakow fork)
- **Formats:** GGUF, plus its own quant types:
  - IQK: IQ2_K to IQ6_K, IQ4_KS and IQ2_KL.
  - Trellis types: IQx_KT.
  - Row-interleaved `_R4` repacks.

  Some published GGUFs run only on this fork
  ([mintlify docs](https://mintlify.wiki/ikawrakow/ik_llama.cpp/introduction),
  [ubergarm GGUFs](https://huggingface.co/ubergarm/Kimi-K2.6-GGUF)).
- **Hardware:** per its own docs, only CPU (AVX2+ or NEON) and CUDA (Turing+)
  are "fully functional and performant". Vulkan, ROCm and Metal lag behind.
- **Techniques:**
  - Best-in-class quality per bit.
  - Faster CPU prefill.
  - MLA and FlashMLA for DeepSeek on CPU ‡.
  - Fused MoE ops ‡.
  - `--cpu-moe` / `--n-cpu-moe`.
  - A GPU-offload threshold for prompt batches.
- **License:** MIT. **Maturity:** one main author, used by enthusiasts for very
  large MoE models. **New architectures:** fairly fast for MoE families.
- **Value for Juiced:** its quant formats and CPU kernels, as a source of ideas.

#### llamafile (Mozilla.ai)
- **What it is:** a single executable (APE/cosmopolitan) that bundles
  llama.cpp, a model and a web UI.
- **History:**
  - 0.10.0 (Mar 20 2026) rebuilt the core to track llama.cpp and added GPU
    support
    ([Help Net Security](https://www.helpnetsecurity.com/2026/03/20/llamafile-0-10-0-released/)).
  - 0.10.4 added Transcribefile, built on transcribe.cpp
    ([Phoronix](https://phoronix.com/news/Llamafile-0.10.4)).
  - 0.10.5 is from Aug 2026.
- **License:** Apache 2.0 ‡.
- **Value for Juiced:** a model of distribution, plus tinyBLAS CPU kernels ‡.

#### Ollama
- **What it is:** a Go server with its own model registry.
- **Engines:**
  - GGUF runs on llama.cpp/ggml, with Ollama's own Go model definitions on top
    of ggml for some architectures ‡.
  - On Apple Silicon, safetensors models run on an MLX engine (from 0.19).
  - 0.30 strengthened the llama.cpp path and added Vulkan
    ([Ollama blog](https://ollama.com/blog/improved-performance-and-model-support-with-gguf),
    [MLX blog](https://registry.ollama.ai/blog/mlx-performance)).
- **License and language:** MIT; Go.
- **Value for Juiced:** the closest product analogue. Ollama shows that "pick
  the engine by format" works as a routing rule.

#### LM Studio / KoboldCpp / LocalAI (brief)
- **LM Studio:** a proprietary app that switches between a llama.cpp runtime
  and an MLX runtime ‡.
- **KoboldCpp:** AGPL. A llama.cpp fork that also bundles sd.cpp, whisper and
  TTS ‡.
- **LocalAI:** MIT, Go. Routes across many backends, including llama.cpp,
  vLLM, diffusers and whisper ‡.
- Like Lemonade, all three are prior art for the "router over engines" design.

#### Lemonade (AMD, the Juiced upstream)
- **What it is:** a C++ router over several backends:
  - llama.cpp Vulkan, ROCm and HRX
  - FastFlowLM on the NPU (Linux and Windows)
  - ryzenai-llm (Windows only)
  - whisper.cpp, sd.cpp and Kokoro
  - experimental vLLM ROCm (Strix Halo)
- **Recent features:**
  - Hybrid mode: NPU prefill plus GPU decode. AMD claims 2.3x faster time to
    first token; this is unverified.
  - llamacpp-hrx in 11.9: experimental, gfx1100 and gfx1151 only.
  - An HRX "Loom" backend and video generation in 2026.49
  - Sources:
    [releases](https://github.com/lemonade-sdk/lemonade/releases),
    [Phoronix 11.9](https://phoronix.com/news/Lemonade-11.9-ROCm-HRX),
    [Phoronix 2026.49](https://www.phoronix.com/news/Lemonade-2026.49).
- **License:** Apache 2.0 ‡.

#### AMD HRX (llama.cpp backend)
- **What it is:** "minimal runtime components providing an alternative
  implementation of HIP", co-developed with a dedicated `ggml-hrx` llama.cpp
  backend. AMD intends to ship it in ROCm eventually.
- **Status:** experimental in H2 2026.
- **Targets:** CI runs on gfx1151 and gfx1201. Lemonade enables gfx1100 and
  gfx1151. gfx1150 is not listed
  ([Phoronix](https://phoronix.com/news/Lemonade-11.9-ROCm-HRX),
  [AMD-Ecosystem PR](https://github.com/AMD-Ecosystem/llama.cpp/pull/22)).

#### DwarfStar4 / ds4 (antirez)
- **What it is:** a "small native inference engine optimized first for DeepSeek
  V4 Flash".
- **Models:** only its own DeepSeek V4 and GLM 5.2 GGUFs.
- **Hardware:** Metal on the main branch. ROCm support is a community-rebased
  `rocm` branch for Strix Halo.
- **Status:** beta
  ([fork README](https://github.com/539hex/ds4),
  [DwarfStar](https://github.com/stefandsl/DwarfStar)).
- **License:** unverified.
- **Value for Juiced:** proof that one person can build a narrowly targeted
  engine that beats general engines on one model and one device.

#### Strata
- **What it is:** a Tauri desktop app, a CLI and Docker images.
- **Formats:** its own `.strata` format (Compact, Balanced and Ultra tiers),
  plus GGUF (including Unsloth UD) and safetensors.
- **Hardware:** CUDA (Pascal and newer, CUDA 12.9 and 13), HIP (RX 6000, 7000
  and 9000, and Strix Halo), SYCL (Arc, Linux) and Metal.
- **Techniques:**
  - Keeps whatever fits on the GPU; the rest is read from RAM or disk.
  - An elastic KV cache that grows through CUDA virtual memory.
  - MTP draft files and a DFlash 2 drafter.
  - An optional "Loop" re-reasoning add-on.
- **Models and releases:** v0.2.26 (Dec 4 2026) added Qwen4-35B-A3B; v0.2.28 is
  from Dec 5.
- **License:** MIT
  ([releases](https://github.com/Niko1221/Strata/releases)).
- **Language:** not stated.

#### Basalt (Strata fork)
- **What it is:** an MIT engine for NVIDIA Blackwell only (sm_120 and sm_121:
  RTX 50, DGX Spark/GB10).
- **Format:** a single `.basalt` file. NVFP4 is used for experts, and Q6_K or
  Q8_0 elsewhere.
- **Techniques:**
  - KV cache in int8.
  - "resident-experts" in system RAM.
  - Peer multi-GPU.
  - Drafters: MTP, DFlash 2, DSpark, DFly2 and an assistant model.
- **API:** speaks the OpenAI and Anthropic APIs. It credits ggml/llama.cpp and
  kernels adapted from Infernix and NInfer
  ([README](https://github.com/jesdga95/basalt)).
- **Benchmark (one author, RTX PRO 6000):** on Qwen4-35B-A3B, Basalt decoded at
  343 tok/s against vLLM's 193 and Strata's 175. vLLM prefilled about 2–3x
  faster, and it led by 36% in total throughput at 16 concurrent requests
  ([menetray](https://menetray.com/en/blog/qwen4-came-out-today-i-tested-it-basalt-vllm-and-strata-and-its-all-beta)).
- **Lesson:** a single-user engine tuned for one device can double decode speed
  over vLLM, while vLLM still wins prefill and concurrency.

#### mistral.rs
- **What it is:** a Rust engine built on candle.
- **Formats:** HF safetensors, GGUF, GPTQ, AWQ, HQQ, FP8 and MXFP4 (through
  ISQ) ‡.
- **Techniques:**
  - In-situ quantization (ISQ) of any HF model at load time.
  - PagedAttention and prefix caching on CUDA and Metal. PagedAttention is off
    by default on Metal.
  - LoRA and X-LoRA ‡, and an MCP client ‡.
- **Hardware:** CUDA, Metal, MKL and Accelerate. No Vulkan or ROCm was found.
- **Release:** v0.9.1 in Aug 2026 (aggregator date, unverified)
  ([GitHub](https://github.com/EricLBuehler/mistral.rs),
  [docs](https://ericlbuehler.github.io/mistral.rs/index.html)).
- **License:** MIT.
- **Value for Juiced:** a Rust reference, since Juiced's service is Rust.

#### candle (Hugging Face)
- **What it is:** a Rust ML framework with CPU, CUDA, Metal and WASM support ‡.
- **License:** MIT/Apache 2.0 ‡.
- **Value for Juiced:** a substrate, not a server. It is relevant if Juiced
  writes a Rust-native engine.

#### MLC-LLM / WebLLM
- **What it is:** an engine compiled with TVM.
- **Hardware:** CUDA, ROCm, Vulkan, Metal, OpenCL and WebGPU
  ([SourceForge mirror](https://sourceforge.net/projects/mlc-llm.mirror/)).
- **Techniques:** compiler-generated kernels per target, and paged KV ‡.
- **License:** Apache 2.0.
- **New architectures:** slow lately. 2026 release activity is unclear
  (unverified).
- **Value for Juiced:** the main proof that one compiler stack can serve many
  devices, including Vulkan and WebGPU.

#### MLX / mlx-lm (Apple)
- **Hardware:** Metal on Apple Silicon. A CUDA backend exists and is
  experimental ‡, unverified for 2026.
- **Formats:** MLX safetensors with affine 4- and 8-bit quantization, plus
  newer MXFP4 and NVFP4 modes ‡.
- **License:** MIT.
- **Value for Juiced:** the best engine on Macs; Ollama uses it. Not relevant to
  the user's hardware.

### 1.2 LLM engines: server / throughput

#### vLLM
- **Formats:**
  - HF safetensors in BF16 and FP16.
  - FP8, NVFP4 and MXFP4.
  - AWQ, GPTQ and Marlin kernels, compressed-tensors and bitsandbytes.
  - GGUF (experimental and limited) ‡.
- **Hardware:**
  - CUDA.
  - ROCm on Instinct and on Radeon.
  - CPU, TPU, Intel XPU, and plugins for Gaudi, Ascend and T-Head ‡.
  - ROCm 7.14.1 (2026-09-02) lists vLLM 0.23.0 for gfx950, gfx942, gfx1200,
    gfx1201, gfx1100/1101/1102, gfx1152, gfx1151 and **gfx1150**
    ([ROCm 7.14.1 notes](https://rocm.docs.amd.com/en/docs-7.14.1/about/release-notes.html)).
- **Techniques:**
  - PagedAttention, continuous batching, automatic prefix caching and chunked
    prefill.
  - torch.compile with CUDA graphs.
  - Model Runner V2 (the standard path since v0.25)
    ([releases](https://github.com/vllm-project/vllm/releases)).
  - Speculative decoding: EAGLE and EAGLE-3, MTP, n-gram and DFlash (core
    support from v0.20.1 per
    [z-lab](https://docsearch.algolia.com/mcp/docs/repo/z-lab/dflash)).
  - Structured output through xgrammar and guidance ‡.
  - Per-family tool-call and reasoning parsers.
  - KV cache in FP8 and NVFP4.
  - Disaggregated prefill, multi-LoRA, and a Rust frontend
    (`VLLM_USE_RUST_FRONTEND=1`)
    ([Qwen4 blog](https://vllm.ai/blog/2026-12-04-qwen4-35b-a3b)).
- **License and language:** Apache 2.0; Python, C++, CUDA and Triton.
- **Maturity:** the de facto standard. TGI's maintainers now point users to it.
- **New architectures:** day 0 for major labs (Qwen4, Qwen3.8)
  ([Qwen3.8 blog](https://vllm.ai/blog/2026-08-12-qwen3.8)).
- **Companion project:** vLLM-Omni covers TTS, full-duplex speech and diffusion
  ([GitHub](https://github.com/vllm-project/vllm-omni),
  [TTS blog](https://vllm.ai/blog/2026-06-23-vllm-omni-tts)).

#### SGLang
- **Techniques:**
  - RadixAttention, a radix-tree prefix cache.
  - A zero-overhead overlapped scheduler ‡.
  - Fast constrained decoding through compressed FSM and xgrammar ‡.
  - HiCache: hierarchical GPU, host and file KV storage
    ([v0.5.23](https://newreleases.io/project/github/sgl-project/sglang/release/v0.5.23)).
  - EAGLE and MTP, plus DFlash through `--speculative-algorithm DFLASH`
    ([DFlash paper](https://arxiv.org/abs/2602.06036)).
  - Prefill/decode disaggregation.
  - KTransformers CPU/GPU hybrid MoE
    ([LMSYS](https://lmsys.org/blog/2025-10-22-KTransformers)).
- **Hardware:** CUDA, and AMD Instinct through ATOM/AITER
  ([ROCm blog](https://rocm.blogs.amd.com/software-tools-optimization/atom-sglang-inference/README.html)).
  The ROCm docs mention Radeon, but consumer RDNA support is thin.
- **License:** Apache 2.0.
- **New architectures:** day 0 for major labs.

#### TensorRT-LLM (NVIDIA)
- **Hardware:** NVIDIA only.
- **Formats:** FP8, NVFP4 and INT4-AWQ ‡.
- **Techniques:** in-flight batching, paged KV, EAGLE-3 and MTP, and
  disaggregated serving. The PyTorch backend became the default from 1.0 ‡.
- **License:** Apache 2.0. Dynamo 1.5 pairs it with TRT-LLM 1.3
  ([Dynamo docs](https://docs.nvidia.com/dynamo/v1.5.0/knowledge-base/modular-components/backends/tensor-rt-llm/overview)).

#### NVIDIA Dynamo
- **What it is:** a Rust and Python orchestration layer over vLLM, SGLang and
  TRT-LLM.
- **Techniques:**
  - KV-aware routing.
  - Disaggregated prefill/decode.
  - NIXL transfers and a KV block manager that offloads to host and disk ‡.
- **License:** Apache 2.0.
- **Value for Juiced:** not an engine. It is the clearest reference design for
  Juiced's routing layer.

#### Text Generation Inference (Hugging Face)
- **Status:** in maintenance mode since Dec 11 2025
  ([HF docs](https://huggingface.co/docs/text-generation-inference/index)).
  Reports that the repo was archived in March 2026 are unverified. Do not adopt.

#### LMDeploy (InternLM)
- **Engines:** TurboMind (C++ and CUDA) and a PyTorch engine.
- **Techniques:** persistent batching, AWQ W4A16 and int4/int8 KV ‡.
- **Hardware:** CUDA and Ascend.
- A TurboMind paper was accepted at EuroSys 2027
  ([README](https://raw.githubusercontent.com/InternLM/lmdeploy/main/README.md)).
  2026 version numbers conflict (unverified).
- **License:** Apache 2.0.

#### Aphrodite Engine, now "Sonar"
- **What it is:** a vLLM fork by PygmalionAI and dphnAI, renamed Sonar
  ([README](https://raw.githubusercontent.com/dphnAI/sonar/main/README.md)).
- **Formats:** many quant formats, including GGUF, EXL2, AQLM and others ‡.
- **Samplers:** DRY, XTC, mirostat and others ‡.
- **License:** AGPL-3.0 ‡.
- **Value for Juiced:** a sampler zoo worth copying.

#### ExLlamaV2 / ExLlamaV3 (turboderp)
- **ExLlamaV2:** EXL2 format, CUDA and ROCm; now in maintenance ‡.
- **ExLlamaV3:**
  - Format: EXL3, a trellis/QTIP-style quant. It is the best quality at 2–4
    bpw on consumer CUDA ‡.
  - Parallelism: tensor and expert parallel across consumer GPUs.
  - ROCm is still on the to-do list
    ([README](https://raw.githubusercontent.com/turboderp-org/exllamav3/master/README.md)).
  - Served through TabbyAPI ‡.
- **License:** MIT.

#### KTransformers (kvcache-ai)
- **What it is:** CPU/GPU heterogeneous MoE.
- **Techniques:**
  - Hot experts run on the GPU and cold experts on the CPU.
  - `kt-kernel` uses AMX (INT4/INT8), AVX-512 or AVX2, detected automatically.
  - Upstreamed into SGLang (SOSP '25)
    ([PyPI](https://pypi.org/project/kt-kernel/),
    [SGLang issue](https://github.com/sgl-project/sglang/issues/11425)).
- **License:** Apache 2.0.
- **Fit:** server CPUs with a discrete GPU. Weak fit for unified-memory APUs.

#### PowerInfer / SmallThinker (SJTU IPADS)
- **Technique:** the hot/cold *neuron* split (GPU vs CPU), and an SSD tier for
  experts in SmallThinker
  ([PowerInfer](https://arxiv.org/html/2312.12456v2),
  [SmallThinker](https://arxiv.org/html/2507.20984v2)).
- **Status:** no 2026 activity found; likely dormant (unverified).
- **License:** MIT ‡.

#### DeepSpeed-FastGen / MII (Microsoft)
- **Technique:** Dynamic SplitFuse, chunked prefill fused with decode ‡.
- **Status:** largely dormant since 2024 ‡. Not a candidate.

#### Research engines worth watching (Nov 2026 arXiv, no independent replication)
- **Ostinato:**
  - Approach: a static cross-layer GPU expert pool. Cold routes run on the CPU
    during decode and short tool turns, so no experts are copied per turn.
    Uploads are deduplicated on long prefills.
  - Claims: 2.5–6.6x lower median tool-turn wait than llama.cpp and
    KTransformers on agent sessions.
  - Source: [arXiv 2611.11533](https://arxiv.org/pdf/2611.11533).
- **StrataFlux:** "memory-hierarchy-native" low-bit inference. Only tables were
  visible; one row shows 90 vs 72 tok/s at 4-bit on an RTX 5090. The method is
  unverified ([arXiv 2611.08363](https://arxiv.org/pdf/2611.08363)).
- **OSDI '26 "Cloud-grade SLOs for local MoE"**
  ([USENIX](https://www.usenix.org/conference/osdi26/presentation/wang-wenxin)),
  **DALI** ([arXiv 2602.03495](https://arxiv.org/html/2602.03495v1)) and
  **Fiddler** ([arXiv 2402.07033](https://arxiv.org/pdf/2402.07033)) cover the
  same CPU/GPU MoE theme.

### 1.3 Vendor SDK engines (NPU and Intel)

#### FastFlowLM (now AMD ROCm/FastFlowLM)
- **Hardware:** XDNA2 NPU only. That covers Strix Point (HX 370), Strix Halo,
  Krackan, Gorgon and Z2 Extreme. XDNA1 is not supported
  ([Lemonade guide](https://lemonade-server.ai/flm_npu_linux.html)).
- **Formats:** its own FLM checkpoints. GGUF does not work on it.
- **Kernels:** built with IRON and AIE-MLIR.
- **License:** the orchestration and CLI are MIT. The NPU kernels are free
  binaries; older text capped free commercial use at $10M revenue, and the
  ROCm-era text has no cap (unverified).
- **History:**
  - Linux support from Mar 11 2026.
  - 1.0 on Aug 11 2026, moved under ROCm after AMD brought in the team on Jul 17
    ([AMD blog](https://www.amd.com/en/blogs/2026/fastflowlm-joins-amd-to-advance-ai-inference.html),
    [newreleases](https://newreleases.io/project/github/ROCm/FastFlowLM/release/v1.0.0)).
  - AMD also describes a "FastFlow" GPU flow and the FastFlow-SDK
    ([AMD](https://www.amd.com/en/developer/resources/technical-articles/2026/introducing-fastflow-sdk.html)).
    I could not fetch the details.
- **New architectures:** slow. Each model must be ported to the NPU.

#### Ryzen AI Software / ryzenai-llm (OGA hybrid)
- **What it is:** ONNX Runtime GenAI with the VitisAI EP. It runs AWQ ONNX
  models on the NPU alone or as NPU+iGPU hybrid.
- **Platform:** Windows only for LLMs. Ryzen AI 1.7.1 references OGA v0.9.2
  ([Ryzen AI docs](https://ryzenai.docs.amd.com/_/downloads/en/1.7/pdf/)).

#### ONNX Runtime GenAI (Microsoft)
- **Formats:** ONNX graphs from the model builder, int4 RTN and AWQ ‡.
- **Hardware:** CPU, CUDA, DirectML, QNN, OpenVINO, VitisAI and WebGPU EPs.
- **Release:** 0.15.0 on Jul 30 2026
  ([index](https://simple-repository.app.cern.ch/project/onnxruntime-genai-cuda)).
- **License:** MIT.
- **Value for Juiced:** the widest *NPU* coverage across vendors, but every
  model needs an export step.

#### OpenVINO / OpenVINO GenAI (Intel)
- **Hardware:** Intel CPU, GPU and NPU. 2026.0 added speculative decoding on
  NPUs ([Phoronix](https://phoronix.com/news/intel-openvino-2026.0-released)).
- **License:** Apache 2.0.

#### IPEX-LLM (Intel)
- **Status:** archived Jan 28 2026; replaced by PyTorch XPU
  ([GitHub](https://github.com/intel/ipex-llm)). Do not adopt.

### 1.4 Diffusion engines (brief)

| Engine | Notes |
|---|---|
| **stable-diffusion.cpp** (MIT, ggml) | Covers SD1.x through 3.5, FLUX.1 and FLUX.2, Qwen-Image 2.1 (day 0, Sep 2026), Wan 2.1/2.2 video, LTX-2.5 and more. Runs on CPU, CUDA, ROCm, Vulkan and Metal. The API changes often ([README](https://github.com/leejet/stable-diffusion.cpp/blob/master/README.md)). The natural ggml sibling. |
| **diffusers** (Apache 2.0, PyTorch) | Reference implementations. Every new model lands here first ‡. |
| **ComfyUI** (GPL-3.0) | Graph runtime and the de facto community standard. Runs on PyTorch CUDA, ROCm and others ‡. |
| **Nunchaku / SVDQuant** (Apache 2.0) | 4-bit (INT4/NVFP4) diffusion kernels for CUDA only ‡. |
| **xDiT** | Parallel DiT inference for multiple GPUs ‡. |
| **vLLM-Omni** | Diffusion and TTS serving inside the vLLM ecosystem ([report](https://arxiv.org/pdf/2610.09307)). |
| **TheNoise** (in Juiced) | PyTorch ROCm images for gfx1150, gfx1151 and gfx1152 (Juiced docs). |

### 1.5 Speech engines (brief)

| Engine | Notes |
|---|---|
| **whisper.cpp** (MIT, ggml) | ASR on CPU, CUDA, Vulkan, ROCm, Metal and CoreML/ANE. Lemonade has a Windows NPU build ‡. |
| **faster-whisper / CTranslate2** (MIT) | int8 Whisper on CPU and CUDA ‡. |
| **sherpa-onnx** (Apache 2.0) | ONNX ASR, TTS, VAD and KWS on many devices, including NPUs ‡. |
| **Parakeet / Moonshine / FUTO** | Already supervised by Juiced on CPU. |
| **transcribe.cpp** (Mozilla.ai) | New in 2026, powers Transcribefile ([Phoronix](https://phoronix.com/news/Llamafile-0.10.4)). |
| **Kokoro** (koko, kokoro-onnx) | Small TTS. Already in Juiced. |
| **vLLM-Omni TTS** | Qwen3-TTS, VoxCPM2, Fish Speech S2 Pro and Higgs Audio V3 with streaming `/v1/audio/speech` ([blog](https://vllm.ai/blog/2026-06-23-vllm-omni-tts)). |

---

## Part 2: Capability matrix

Legend:
- **Y** = supported and good.
- **~** = partial, experimental or community-only.
- **–** = not supported.

Mostly from the entries above; cells without a link in Part 1 are ‡.

| Engine | Main formats | CUDA | ROCm dGPU | ROCm gfx1150 | Vulkan | Metal | Intel (SYCL/XPU) | NPU | CPU | Cont. batching | Prefix cache | Spec decode | MoE expert offload | KV quant | Structured out | Tool parsing | License | Lang |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| llama.cpp | GGUF | Y | Y | ~ (works; slow decode) | Y | Y | Y | ~ (OpenVINO for Intel; none for AMD upstream) | Y | Y | Y | Y (draft, ngram, DFlash2) | Y (`-ot`) | Y | Y (GBNF) | Y | MIT | C++ |
| ik_llama.cpp | GGUF + IQK/KT | Y | ~ | ~ | ~ | ~ | – | – | Y+ | Y | Y | ~ | Y+ | Y | Y | ~ | MIT | C++ |
| Ollama | GGUF, safetensors (MLX) | Y | Y | ~ | Y | Y (MLX) | ~ | – | Y | ~ | ~ | ~ | ~ | Y | Y | Y | MIT | Go |
| Lemonade | GGUF, FLM, ONNX | Y | Y | Y | Y | Y | – | Y (FLM, OGA) | Y | via engine | via engine | via engine | via engine | – | via engine | Y | Apache | C++ |
| Strata | .strata, GGUF | Y | Y (incl. Strix Halo) | ? | – | Y | Y (Arc) | – | ~ | ~ (stalls ≥4 req) | ? | Y (MTP, DFlash2) | Y | Y | ? | ? | MIT | ? |
| Basalt | .basalt (NVFP4) | Y (sm_120/121 only) | – | – | – | – | – | – | offload only | ~ | ? | Y (MTP, DFlash2, DSpark) | Y | Y (int8) | ? | Y | MIT | C++/CUDA |
| ds4 | own GGUF | – | ~ (gfx1151 branch) | – | – | Y | – | – | ~ | – | ? | ? | – | ? | – | ? | ? | C |
| mistral.rs | safetensors, GGUF, GPTQ, AWQ, HQQ, FP8 | Y | – | – | – | Y | – | – | Y | Y | Y | Y | ~ | Y | Y | Y | MIT | Rust |
| MLC-LLM | TVM-compiled | Y | Y | ~ | Y | Y | ~ | – | ~ | Y | Y | ~ | – | ~ | Y | ~ | Apache | C++/Py |
| MLX | MLX safetensors | ~ | – | – | – | Y | – | – | ~ | ~ | Y | Y | – | Y | ~ | ~ | MIT | C++/Py |
| vLLM | safetensors, FP8, NVFP4, MXFP4, AWQ, GPTQ, (GGUF~) | Y | Y | Y (ROCm 7.14.1) | – | – | Y | – | ~ | Y | Y | Y (EAGLE3, MTP, DFlash) | ~ | Y (FP8, NVFP4) | Y | Y | Apache | Py/C++ |
| SGLang | same as vLLM | Y | Y (Instinct) | ? | – | – | ~ | – | ~ | Y | Y+ (radix, HiCache) | Y | Y (KT) | Y | Y+ | Y | Apache | Py |
| TensorRT-LLM | FP8, NVFP4, INT4 | Y+ | – | – | – | – | – | – | – | Y | Y | Y | – | Y | Y | Y | Apache | Py/C++ |
| LMDeploy | safetensors, AWQ | Y | – | – | – | – | – | Ascend | – | Y | Y | ~ | – | Y | Y | Y | Apache | C++/Py |
| Sonar (Aphrodite) | very many | Y | Y | ? | – | – | ~ | – | ~ | Y | Y | Y | – | Y | Y | Y | AGPL | Py |
| ExLlamaV3 | EXL3 | Y | – | – | – | – | – | – | – | Y | Y | Y | – | Y | Y | via TabbyAPI | MIT | Py/C++ |
| KTransformers | GGUF, safetensors | Y | ~ | – | – | – | – | – | Y+ (AMX) | via SGLang | via SGLang | via SGLang | Y+ | – | – | – | Apache | Py/C++ |
| FastFlowLM | FLM | – | – | – | – | – | – | Y (XDNA2) | – | ~ | ? | ? | – | ? | ? | Y | MIT + binary kernels | C++ |
| ORT GenAI | ONNX | Y | ~ | ~ | – | – | Y (OV EP) | Y (QNN, VitisAI, OV) | Y | ~ | ~ | ~ | – | ~ | Y | ~ | MIT | C++ |
| OpenVINO GenAI | OpenVINO IR | – | – | – | – | – | Y | Y (Intel) | Y | Y | Y | Y | – | Y | Y | ~ | Apache | C++ |

Diffusion and speech engines are left out of the matrix, because their
techniques differ in kind (DiT caching, VAE tiling, streaming ASR chunking).

---

## Part 3: Ideas worth combining ("what makes it good")

These are grouped by the layer they belong to. **[P]** means Juiced can adopt
the idea in a pragmatic router layer. **[E]** means the idea needs ownership
of the engine internals.

### Scheduling and memory
1. **Paged KV blocks plus continuous batching** (vLLM) [E]. This is the
   baseline for serving more than one user.
2. **A radix-tree prefix cache** (SGLang), **with a hierarchical spill to host
   RAM and then disk** (SGLang HiCache, Dynamo KVBM) [E].
   - Agent workloads reuse very long system prompts and tool schemas.
   - llama.cpp slot save/restore is the cheap version, and Juiced can drive it
     [P].
3. **KV-aware routing** (Dynamo) [P]. When several workers or engines hold the
   same model, send each request to the one with the warmest prefix.
4. **Chunked prefill fused with decode** (DeepSpeed SplitFuse, vLLM) [E].
   Keeps decode latency flat while long prompts arrive.
5. **An elastic KV cache that grows through virtual memory** (Strata) [E].
   Avoids reserving the full context up front. This matters for Juiced's
   KV-sizing heuristics.
6. **KV quantization trained into the model** [E]. Qwen4's KV cache is trained
   for NVFP4, which makes KV format part of the model contract.

### Weights and formats
7. **One container format with many quant types** (GGUF) [P/E]. Combine it
   with:
   - **in-situ quantization at load time** (mistral.rs ISQ)
   - **state-of-the-art trellis quants** (ik_llama.cpp KT, ExLlamaV3 EXL3)
   - **mixed per-tensor precision** (Basalt: NVFP4 experts with Q6_K/Q8_0
     elsewhere; Unsloth dynamic quants)
8. **Model-specific packing** (.strata, .basalt, FLM) [E]. Pre-laying weights
   for the target device beats generic formats. Juiced could own one
   "compiled" format per device class.

### MoE and heterogeneous memory
9. **Expert placement:**
   - tensor overrides (llama.cpp)
   - hot/cold experts (KTransformers, PowerInfer)
   - a static cross-layer GPU expert pool (Ostinato)
   - an SSD tier for experts (SmallThinker)

   [E] for the kernels, [P] for choosing flags. On unified-memory APUs most of
   this collapses into a single pool, and only the NPU/GPU split matters.
10. **NPU prefill plus GPU decode** (Lemonade hybrid, Juiced `hybrid-rocm`) [E].
    Prefill is compute-bound and suits the NPU's GEMM tiles. Decode is
    bandwidth-bound and stays on the GPU.

### Decoding
11. **Speculation without a separate model:**
    - MTP heads (Qwen4, DeepSeek)
    - n-gram lookup (llama.cpp)
    - block-diffusion drafting (DFlash): the authors claim over 6x and up to
      2.5x over EAGLE-3
      ([paper](https://arxiv.org/abs/2602.06036)), and NVIDIA claims up to 15x
      on Blackwell
      ([NVIDIA](https://developer.nvidia.com/blog/boost-inference-performance-up-to-15x-on-nvidia-blackwell-using-dflash-speculative-decoding/)).
      Both are author and vendor claims.

    [E]. On a bandwidth-bound iGPU, speculation is the single biggest decode
    lever; see Part 5.
12. **Constrained decoding** (xgrammar / GBNF / compressed FSM), *triggered
    lazily* when a tool-call tag appears [E]. The [P] part is that Juiced can
    pass JSON Schema down to the engine consistently.
13. **A full set of sampling options** (DRY, XTC, min-p, mirostat in Sonar and
    llama.cpp) [P/E].

### API and product
14. **Tool-call and reasoning parsers in one registry, keyed by chat-template
    family** [P]. vLLM ships many; llama.cpp has its own. Juiced already maps
    vLLM parsers per family (`runtimes.md`). Owning the parsers outside the
    engines gives identical output whichever engine runs the model.
15. **Choosing the engine by format** (Ollama: GGUF→llama.cpp,
    safetensors→MLX) and **by capability** (Lemonade) [P].
16. **Compile caches, warm-start images and lazy tensor loading** (vLLM compile
    cache, llama.cpp `--lazy-mode`) [P/E]. Faster cold starts for loading on
    demand.
17. **A single-file distribution** (llamafile) [P]. Useful for portable engine
    bundles.

---

## Part 4: Architecture sketch for a "Juiced engine"

### 4.1 Pragmatic path: a planner and normalization layer over existing engines (recommended first)

Juiced already supervises engines as subprocesses (`engines/catalog/*.rs`,
`BACKENDS.md`), so this path extends what exists. The layers:

```
 Clients (OpenAI / Anthropic / Ollama / A1111 / MCP)
        │
 ┌──────▼──────────────────────────────────────────────┐
 │ API normalization (Rust, Juiced-owned)              │
 │  - chat template rendering (optional, for engines   │
 │    run in raw-completion mode)                      │
 │  - tool-call + reasoning parser registry            │
 │  - sampling param mapping + "unsupported" reporting │
 │  - structured-output → engine constraint (JSON      │
 │    schema → xgrammar / GBNF / none)                 │
 └──────┬──────────────────────────────────────────────┘
        │
 ┌──────▼──────────────────────────────────────────────┐
 │ Planner                                             │
 │  inputs: model descriptor (arch, params, active     │
 │  params, formats available, KV layout), host        │
 │  descriptor (devices, gfx target, mem pool, BW),    │
 │  workload (single-user latency vs concurrency,      │
 │  context), engine capability manifests              │
 │  output: engine build + flags (offload, KV dtype,   │
 │  spec-decode method, batch, ctx), or "convert first"│
 │  feedback: per-host micro-benchmarks persisted      │
 └──────┬──────────────────────────────────────────────┘
        │
 ┌──────▼──────────────────────────────────────────────┐
 │ Engine adapters (one per engine, existing pattern)  │
 │  capability manifest │ launch/health/unload │       │
 │  metrics scrape │ KV/slot save-restore │ prefix-    │
 │  aware routing hints                                │
 └──────┬──────────────────────────────────────────────┘
        │ subprocess HTTP (invariant: never in-process)
   llama.cpp(Vulkan/ROCm/HRX/hybrid) · vLLM · FLM · ds4 · sd.cpp · whisper ...
```

Concrete work items:

1. **Capability manifests.** Each engine adapter declares the formats,
   architecture strings, devices and gfx targets, features and parsers it
   supports. Juiced has most of this as metadata already. The work is to make
   it machine-checkable and to generate it from probes; for example, read
   `llama-server --version` and the list of supported architectures.
2. **Planner with benchmarks.** On first load, run a short benchmark (prefill
   512, decode 128) for each candidate engine on this host, store the result,
   and choose. This replaces static ★ defaults with measured ones. It is the
   cheapest way to "combine the best engines".
3. **A conversion pipeline.** When no GGUF exists for a new architecture, fall
   back to vLLM on the safetensors checkpoint (day-0 path). Convert and quantize
   to GGUF once llama.cpp supports the architecture, then let the planner switch
   engines with a measured comparison.
4. **A parser registry owned by Juiced.** Run engines with their own tool and
   reasoning parsers off where possible, then parse in Rust. This is the main
   design trade-off:
   - Engine-side constrained decoding (vLLM structural tags, llama.cpp lazy
     grammars) improves tool-call validity.
   - So the recommendation is: Juiced parses the output, and *also* passes the
     constraint down when the engine supports it.
5. **Sampling normalization.** Keep one Juiced sampling schema. Map it to each
   engine, and return a header listing parameters that were ignored.
6. **Routing that knows the KV cache.** Use slot save/restore for llama.cpp,
   and pick the worker by prefix hash. This matters most for agent sessions.
7. **An observability contract.** Common metrics: TTFT, tokens per second,
   draft acceptance, and KV use per engine.

**Effort and risk:** about 2–4 engineer-months for the core, mostly reusing
existing Juiced code. This is low risk. The ongoing cost is tracking engine CLI
and flag churn, at roughly 1–2 days per engine bump. It cannot beat each
engine's own kernel speed, but it captures most of the "best engine per model
and hardware" value.

### 4.2 Middle path: own the engine *on top of ggml* for the user's hardware class

- **Approach:**
  - Fork or extend llama.cpp the way Juiced already does with the
    `hybrid-rocm` XDNA2 plugin.
  - Add a Juiced scheduler: paged KV, radix prefix cache and MTP/DFlash
    drafting.
  - Use ggml's Vulkan and HIP kernels, and IRON/AIE-MLIR kernels for the NPU.
- **Precedents:**
  - Basalt and Strata credit ggml.
  - ds4 is a single-author engine.

  Both show a 1–3 person team can make a fast, narrowly targeted engine in
  months.
- **Effort:** about 6–12 engineer-months to reach parity with llama.cpp on
  gfx1150 + XDNA2 for 3–5 architecture families, plus about 1–3 engineer-weeks
  per new architecture.
- **Risks:**
  - Upstream ggml churn; plan to send patches upstream.
  - XDNA2 toolchain maturity, and FastFlowLM's binary kernels.
  - Small wins on a bandwidth-bound iGPU. Speculative decoding and NPU prefill
    are where the gains come from, not new matmul kernels.

### 4.3 From-scratch path: own runtime and kernels, "any format on any hardware"

- **Scope:** a tensor runtime, a graph and model definitions for each
  architecture, and quantized GEMM/GEMV and attention kernels. These are needed
  for every combination of CUDA (sm_75 to sm_121), ROCm (gfx90a to gfx1250,
  RDNA2–4), Vulkan, Metal, SYCL, NPUs and CPU ISAs, and for every quant format.
  On top of that come the scheduler, KV management, speculation, constrained
  decoding and multimodal encoders.
- **Reference scale:** llama.cpp/ggml and vLLM each have hundreds to thousands
  of contributors ‡. MLC-LLM is the closest attempt at "compile to every
  device", and has a large team behind it. Even so, it has fallen behind on new
  architectures.
- **Architecture churn:** in the twelve months to Dec 2026, mainstream models
  added these, which each need new kernels on every backend:
  - Gated DeltaNet and other linear attention
  - QSA and other sparse attention
  - MLA
  - hashed n-gram embeddings
  - multi-stream residuals
  - MTP heads
- **Estimate:** dozens of engineer-years to reach parity, plus a permanent team
  just to keep supporting new architectures. Risk is very high. **Not
  recommended.**
- **The exception:** a compiler approach (TVM/MLIR/Triton-style), generating
  kernels per target from one model definition. It is the only from-scratch
  design that scales to "any hardware". It is still a research-grade bet.

### 4.4 Recommended sequencing
1. Make the planner, manifests, parser registry and benchmark-based selection
   real (4.1).
2. Use the speculative-decoding switches the engines already have, and expose
   them as planner-chosen flags.
3. Own a gfx1150/XDNA2 engine path on ggml (4.2), starting from the existing
   hybrid plugin, and send patches upstream where possible.
4. Revisit from-scratch only if a compiler stack matures, such as HRX/Loom or
   IREE-class compilers for AMD.

---

## Part 5: The user's hardware (Ryzen AI 9 HX 370, Radeon 890M gfx1150, XDNA2, about 107 GB)

### Constraints

- **Memory bandwidth limits decode.**
  - DDR5-5600 SO-DIMMs give about 89.6 GB/s theoretical, as measured on a
    Framework 13 HX 370
    ([msf blog](https://msf.github.io/blogpost/local-llm-performance-framework13.html)).
  - LPDDR5X-7500 would give about 120 GB/s.
  - The user's exact RAM type is unknown. About 107 GB visible suggests 128 GB
    installed with an iGPU carve-out (unverified).
  - The decode ceiling is about bandwidth ÷ bytes read per token. A model with
    about 3B active parameters at about 4.5 bits per weight gives roughly 40–60
    tok/s theoretical, and about half of that in practice (estimate).
- **No FP8 or FP4 hardware on RDNA3.5.** FP8 and NVFP4 checkpoints get no
  speed benefit. Community gfx1151 vLLM builds keep FP8/FP4 and MLA turned off
  for this reason
  ([softab KB](https://whylucian.github.io/softab/KNOWLEDGE_BASE.html)).
  MXFP4 in llama.cpp is a dequantize-in-kernel format and works fine.
- **gfx1150 support in ROCm:** official in ROCm 7.14.1, which also lists vLLM
  0.23.0 for gfx1150
  ([release notes](https://rocm.docs.amd.com/en/docs-7.14.1/about/release-notes.html)).
  HRX is not enabled for gfx1150. ds4's ROCm branch targets gfx1151.
- **Measured on the 890M** (llama.cpp, Feb 2026 builds,
  [msf blog](https://msf.github.io/blogpost/local-llm-performance-framework13.html)):

  | Model | Backend | Profile | Prefill (pp512) | Decode (tg128) |
  |---|---|---|---|---|
  | Qwen3-8B Q4_K_M | Vulkan | power-saver | 146 | 9.9 |
  | Qwen3-8B Q4_K_M | ROCm | power-saver | 207 | 4.8 |
  | Qwen3-8B Q4_K_M | CPU | power-saver | 132 | 2.6 |
  | gpt-oss-20B MXFP4 | Vulkan | AC, performance | 390 | 23.4 |
  | Qwen3-8B, with a Qwen3-0.6B draft model | Vulkan | performance | – | 12.9 → 23.5 |

  - Vulkan wins decode by about 2x over ROCm. ROCm wins prefill.
  - The draft-model speedup is 1.8x.
  - Phoronix reports 18–23% iGPU AI gains from AMD PerfOpt in Linux 7.4
    ([Phoronix](https://www.phoronix.com/review/amd-perfopt/3)). The backend is
    unspecified.

### Best engines on this machine, by role

| Role | Engine | Why |
|---|---|---|
| Default chat and agent LLM | **llama.cpp Vulkan**, with GGUF MoE models of about 3B active (gpt-oss-20B, Qwen3.x-30B/35B-A3B, Qwen4-35B-A3B once a release includes PR #33626) | Best measured decode. 107 GB fits large MoE models at Q4. |
| Decode speedup | llama.cpp speculation: draft model, n-gram, and MTP/DFlash2 where the model has them | Measured 1.8x on this iGPU with a draft model. Decode is bandwidth-bound, so drafting is the biggest lever. |
| Long-prompt agent sessions | **llama.cpp hybrid-rocm** (NPU prefill, ROCm decode), *if* measured faster than Vulkan, plus slot or prefix caching | ROCm and the NPU help prefill. ROCm decode is slower, so this must be measured per model, as Juiced's docs already warn. |
| Background, small or always-on models (summaries, classifiers, small ASR) | **FastFlowLM on XDNA2** | Runs at the same time as the iGPU at low power. Needs FLM checkpoints. |
| Day-0 new architectures before GGUF exists | **vLLM ROCm** (gfx1150 officially supported) with a BF16, AWQ or GPTQ checkpoint | Correct output first, speed second. Avoid FP8 and NVFP4 here. |
| Images, video, speech | sd.cpp Vulkan/ROCm, TheNoise (ROCm gfx1150), whisper.cpp Vulkan, Kokoro on CPU | As in Juiced today. |
| Not worth it here | SGLang, TRT-LLM, ExLlamaV3, KTransformers, Basalt, HRX (not gfx1150), ds4 (gfx1151), ik_llama.cpp (Vulkan/ROCm lag) | Need CUDA, server CPUs, discrete-GPU PCIe splits, or other gfx targets. |

### Host tuning to check (unverified for this machine)
- **GPU-mappable memory:** make sure the iGPU can address most of the 107 GB.
  On Strix-class APUs the common settings are the TTM / GTT size kernel
  parameters ‡.
- **Kernel version:** the Linux 7.4 PerfOpt changes above.
- **Power profile:** the Framework data shows about 1.4–2x between power-saver
  and performance profiles.

---

## Gaps and things not verified

- **Not fetched:** Phoronix pages returned 403, so HRX and FastFlowLM details
  come from search snippets. The AMD FastFlow GPU article timed out.
- **No current release notes found** for SGLang (consumer AMD), MLX (CUDA),
  MLC-LLM (2026), TensorRT-LLM (NVFP4 specifics), Sonar or DeepSpeed.
- **Licenses not verified** for ds4, Strata internals or FastFlowLM kernels;
  check before bundling.
- **No independent benchmarks** found for Qwen4 on gfx1150, Strata on AMD, or
  FastFlowLM against the iGPU on an HX 370. These are the first numbers to
  measure on the user's machine.
