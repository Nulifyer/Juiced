# New Linux engines: packaging and integration paths (December 2026)

Status: complete
Closing note (2026-12-28): research input for work/engine-refresh.md.

Research date: 2026-12-06. Scope: how Juiced could install and supervise seven
engines on Linux x86_64, using the existing catalog shapes in
`juiced/rewrite/service/src/engines/catalog/llm.rs`:

- **Prebuilt asset:** a pinned GitHub release asset with byte size and sha256
  (`linux(...)`, like llama.cpp and FastFlowLM).
- **uv environment:** `EnvironmentSource::Uv` with a hash-locked requirements
  file (like vLLM CUDA).
- **Parts environment:** a relocatable environment tarball split into parts
  (`EnvironmentSource::Parts`, like vLLM ROCm).
- **Juiced-built binary:** built by `.github/workflows/juiced-engine-release.yml`
  and published as a `Nulifyer/Juiced` release (like FUTO).

Digests below are GitHub's `digest` field or PyPI's sha256 unless marked
otherwise. "Unverified" means I read it in docs or inferred it but did not run it.
Nothing here was run on hardware.

Juiced constraint to keep in mind: `engines/environments.rs::uv` always passes
`--torch-backend <torch_backend>` and resolves from PyPI. Any engine that needs
AMD's ROCm pip index (`stable.repo.amd.com`) or direct-URL wheels needs a small
change: let the lock carry its index lines, or make `torch_backend` optional.
Whether uv honors `--extra-index-url` lines inside a `-r` file while
`--torch-backend` is set is unverified.

## Summary

| Engine | Latest release | Linux artifacts | gfx1150 (890M) | XDNA2 | Cheapest path | Main blocker |
|---|---|---|---|---|---|---|
| ik_llama.cpp | none (only tag `t0002`, 2025); main `d4d74c52` 2026-12-06 | none; GHCR Docker images only | no (ROCm/Vulkan "not functional and performant") | no | juiced-built CPU (AVX2 + AVX-512) and CUDA binaries | no releases, so Juiced owns the version identity; upstream images use `GGML_NATIVE=ON` |
| Ryzen AI OGA / ryzenai-server | v1.9.0 (2026-11-11, prerelease, Windows zip only) | none for Linux; AMD SDK 1.9.0 has a Linux NPU-only flow | n/a | Linux NPU-only flow, no hybrid | do not integrate now; if forced, juiced-built `ryzenai-server` plus AMD runtime downloaded at install | AMD EULA, 2.4–12.9 GB SDK, Ubuntu 24.04 XRT 2.26 plus out-of-tree amdxdna, conflicts with FLM's driver stack |
| SGLang | v1.0.0 (2026-12-04) | PyPI wheels (CUDA); ROCm only as Docker images | no image; code treats gfx115x as one family | no | uv environment (CUDA 13, same shape as vLLM) | ROCm: no wheels; gfx1151 nightly image is 13.7 GB; gfx1150 needs a self-built env |
| mistral.rs | v0.9.5 (2026-10-19) | prebuilt CPU and CUDA tarballs | CPU only | no | prebuilt asset | no ROCm or Vulkan; `/health` does not report model load |
| ExLlamaV3 + TabbyAPI | v1.7.0 (2026-12-04); TabbyAPI has no releases (main `5a9afb16`, 2026-12-04) | wheels on GitHub releases (CUDA 12.8/13.2, ROCm 10.0) | yes in principle: ROCm wheel built for `gfx11-generic`; AMD publishes gfx1150 torch device wheels. Untested | no | uv environment (CUDA and ROCm) plus TabbyAPI source pinned by commit | `uv()` needs AMD index support; TabbyAPI is AGPL-3.0 and unreleased; ROCm port is young |
| KTransformers / kt-kernel | v0.7.2 (2026-10-15) | PyPI wheels: `ktransformers`, `kt-kernel`, `sglang-kt` 0.7.2 | no (ROCm only in `archive/`) | no | uv environment, CUDA only | its own SGLang fork and torch 2.9.1; per-model CPU weight conversion; server CPU fit |
| Strata | v0.2.28 (2026-12-05) | prebuilt Control bundle and per-model-family engine packages | partly: some family engines include gfx1150; main Qwen engines do not; "unvalidated target" | no | prebuilt assets (Control plus engine package) | model-family-specific engines; gfx1150 needs a juiced-built engine; daily releases |

## 1. ik_llama.cpp

Source: [ikawrakow/ik_llama.cpp](https://github.com/ikawrakow/ik_llama.cpp), MIT.

**Releases.** None usable. The only release is `t0002` (2025-07-22, prerelease,
no assets) and the only tag is `t0002`. `main` is at
`d4d74c52acccec14581266c0f63c75b8b567f17f` (2026-12-06, "CUDA: one warp per row
for short MMVQ rows (#3108)").

**Prebuilt artifacts.** Upstream publishes container images only, through a
manually triggered `build-container.yml`:
`ghcr.io/ikawrakow/ik-llama-cpp:{cpu,cu12,cu13}-{server,swap,full}[-<build>]`.
The newest tags are `cpu-server-5325`, `cu12-server-5325`, `cu13-server-5325`
(243 tags in total). The build number is `git rev-list --count HEAD`. The CPU
image builds with `GGML_NATIVE=ON` on the GitHub runner, so its CPU code targets
whatever CPU built it and is not portable. The CUDA image uses
`CUDA_DOCKER_ARCH="75-virtual;80-virtual;86-real;89-real"`, CUDA 12.6.2 or 13.1.1.

**Build from source.** CMake, same layout as llama.cpp:

```sh
# Portable AVX2 CPU
cmake -B build -DGGML_NATIVE=OFF -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DLLAMA_CURL=OFF
# AVX-512 CPU (Zen 4/5, Sapphire Rapids+). These flags turn on HAVE_FANCY_SIMD,
# the fast IQK quantized GEMM path (docs/build.md "CPU build flags for AVX-512").
cmake -B build -DGGML_NATIVE=OFF -DGGML_AVX512=ON -DGGML_AVX512_VNNI=ON \
  -DGGML_AVX512_VBMI=ON -DGGML_AVX512_BF16=ON
# CUDA
cmake -B build -DGGML_NATIVE=OFF -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES="75;80;86;89;90;100;120"
cmake --build build --config Release -j --target llama-server
```

The fork has no `GGML_CPU_ALL_VARIANTS` or `GGML_BACKEND_DL` option
(`ggml/CMakeLists.txt`), so each CPU instruction set is a separate build.

**Hardware.** README: "The only fully functional and performant compute backends
are CPU (AVX2 or better, ARM_NEON or better) and CUDA (Turing or newer)". ROCm,
Vulkan and Metal issues "will not get resolved". `GGML_HIPBLAS` and
`GGML_VULKAN` options still exist.

- **gfx1150:** not a supported path.
- **XDNA2:** none.
- **The HX 370 CPU (Zen 5) has AVX-512 with VNNI, BF16 and VBMI,** so the
  AVX-512 CPU build is the relevant one for mage. This is my inference from the
  documented flag gating; it is not measured.

**Server.** `llama-server`, the same CLI as upstream llama.cpp:

```sh
llama-server -m /models/x.gguf --host 127.0.0.1 --port 8080 -c 32768 -ngl 999 --jinja
```

- `GET /health`, `POST /v1/chat/completions`, `/v1/completions`, `/v1/models`.
- Tool calls need `--jinja`, and sometimes `--chat-template-file`.
- Fork-specific flags: `-rtr`, `-fmoe`, `-ot`, `--cpu-moe`/`--n-cpu-moe`,
  `-mla`, `--moe-cache-cpu-share`, `-cuda graphs=0`.
- The README warns against `-rtr` with partial GPU offload.

**Formats.** GGUF, including the fork-only IQK (`IQ2_K`…`IQ6_K`, `IQ4_KS`,
`IQ2_KL`), trellis `IQx_KT`, `_R4`/`_R8` repacks, `Q2_0`/`PQ2_0` and
NVFP4. Some GGUFs (for example ubergarm's) run only here.

**Recommendation: juiced-built binary.** Add a `engine-ikllama-*` job to
`juiced-engine-release.yml`, modeled on FUTO:

- A Containerfile that builds three variants at a pinned commit:
  - `cpu-x64-v3` (AVX2)
  - `cpu-x64-avx512`
  - `cuda` (CUDA 12.8 or 13.0, the arch list above)
- Tag by commit and build count, for example `engine-ikllama-5325-d4d74c52`.
- Catalog it as a new `Engine::IkLlamaCpp` with entrypoint `llama-server`. It
  can reuse the llama.cpp launch contract.

Blockers:

- There is no upstream version to pin, so Juiced owns the identity and the
  update cadence.
- A CUDA build of all architectures can take hours on a hosted runner; use
  ccache, as upstream does.
- A CUDA build needs the CUDA runtime libraries bundled, like the
  lemonade-sdk llama.cpp CUDA tarballs (about 600 MB each).

Sources: [README](https://github.com/ikawrakow/ik_llama.cpp#readme),
[docker/README.md](https://github.com/ikawrakow/ik_llama.cpp/tree/main/docker),
[build.md](https://github.com/ikawrakow/ik_llama.cpp/blob/main/docs/build.md),
[GHCR package](https://github.com/ikawrakow/ik_llama.cpp/pkgs/container/ik-llama-cpp).

## 2. AMD Ryzen AI OGA / ryzenai-server / ryzenai-llm

Sources: [lemonade-sdk/ryzenai-server](https://github.com/lemonade-sdk/ryzenai-server)
(MIT code; bundled AMD libraries are under the AMD Software EULA,
`AMD_LICENSE`), [Ryzen AI Linux install](https://ryzenai.docs.amd.com/en/latest/linux.html),
[Running LLM on Linux](https://ryzenai.docs.amd.com/en/latest/llm_linux.html),
[release notes](https://ryzenai.docs.amd.com/en/latest/relnotes.md).

**Releases.**

| Tag | Date | Asset | Bytes | sha256 |
|---|---|---|---|---|
| v1.9.0 (prerelease) | 2026-11-11 | `ryzenai-server.zip` (Windows) | 1354022242 | `fbafd130d05fb6b6428e927761c65085d672384dd5968d5230b8ee3df878b5f0` |
| v1.7.0 | 2026-02-06 | `ryzenai-server.zip` (Windows) | 569142342 | `1b263dcd7c71bb51819dcda569a10647733da153c53891cfb12d2277466971cf` |

Every release targets Windows 11. The release workflow (`rai-1.9` branch) runs on
a self-hosted `[rai-190-sdk, Windows]` runner and only packages
`ryzenai-server.exe`. No Linux binary has been published.

**Linux support does exist, at two levels:**

1. **AMD's SDK.** Ryzen AI Software 1.9.0 has a Linux installer.
   - Ubuntu 24.04 LTS, kernel ≥ 6.10, Python 3.12.
   - XRT `xrt_202620.2.26.89` plus the out-of-tree NPU plugin
     `xrt_plugin.2.26.260102.59...-amdxdna.deb`.
   - Supports "newer consumer APUs, beginning with Strix Point".
   - **LLMs run as an NPU-only flow. Linux does not support the hybrid
     (NPU+iGPU) flow,** and model generation is Windows-only. Models generated
     on Windows run on Linux. The example is AMD's prequantized
     `Phi-3.5-mini-instruct_rai_1.9.0_npu` run with `model_benchmark`.
   - Downloads are public, with no login, from `download.amd.com/opendownload`.
     I measured their sizes with HTTP range requests:

     | File | Bytes |
     |---|---|
     | `RyzenAI/1.9.0/ryzen_ai-1.9.0.tgz` | 12858487156 |
     | `RyzenAI/1.9.0/ryzen-ai-runtime_1.9.0-1_amd64.deb` (".deb preview") | 2380940568 |
     | `RyzenAI/1.9.0/RAI_1.9_Linux_NPU_XRT.zip` | 90496600 |
     | `RyzenAI/1.9.0/setup_ryzen_ai.sh` | 21227 |

     AMD publishes no sha256 for these files.
2. **ryzenai-server.** `main` has had a Linux CMake build since 2026-04-28 (PR
   #6, "Initial changes for Linux support"). It links
   `${RYZENAI_INSTALL_PATH}/deployment/lib/libonnxruntime-genai.so` and copies
   `deployment/lib/` next to the binary, using an `$ORIGIN` RPATH. It vendors
   `ort_genai.h` from onnxruntime-genai v0.11.2.
   - The commit message reports an end-to-end test on Ubuntu 24.04 with Ryzen
     AI MAX+ 395, but only a CPU model was served. "NPU/hybrid runtime
     blocked separately by the XRT 2.21 amdxdna driver vs kernel 6.17 IOMMU
     SVA API mismatch".
   - The Linux README section still says Ryzen AI 1.7.0. The `rai-1.9` branch
     (latest commits 2026-12-04, tool-call parser fixes) has not been checked
     for a Linux build (unverified).

**Server.** Command:

```sh
ryzenai-server -m <onnx model dir> --host 127.0.0.1 -p <port> -c <ctx> -t <threads>
```

- The mode (NPU, hybrid or CPU) is read from the model's `genai_config.json`.
- `GET /health` returns status, model, `execution_mode`,
  `max_prompt_length` and `ryzenai_version`.
- Other routes: `POST /v1/chat/completions` (with tool calls),
  `/v1/completions`, `/v1/responses`, all with streaming.
- On Linux it needs `LD_LIBRARY_PATH` set to `deployment/lib`,
  `RYZENAI_EP_PATH` set to `libonnxruntime_providers_ryzenai.so`, the XRT setup
  sourced, and possibly an unlimited memlock.

**Formats.** AMD-prepared ONNX (OGA) model directories: `model.onnx`/`.data`,
`genai_config.json` and tokenizer files. On Linux these are NPU-only variants
generated on Windows. Hybrid models do not run on Linux.

**Hardware.** XDNA2 NPU only on Linux (Strix Point, Strix Halo, Krackan,
Gorgon). It does not use the iGPU on Linux.

**Recommendation: do not integrate now.**

- FastFlowLM already covers XDNA2 on Linux with the upstream amdxdna driver.
- The Ryzen AI Linux flow is NPU-only, so it gives up the hybrid prefill that
  is the reason to use OGA.

If Juiced ever wants it:

- Build `ryzenai-server` from a pinned commit in `juiced-engine-release.yml`
  against the runtime deb, and publish only the server binary.
- Have Juiced download AMD's 2.38 GB runtime deb at install time, pinned to a
  sha256 Juiced measures itself.
- The AMD EULA forbids redistributing the Software (section 2 restrictions). It
  allows only Derivative Works with flow-down terms, so do not rehost
  `deployment/lib`.

Blockers:

- The XRT 2.26 out-of-tree amdxdna plugin may conflict with the in-kernel
  amdxdna driver that FLM uses on the CachyOS 7.x kernel (unverified).
- Ubuntu 24.04 only.
- No hybrid mode.
- Models come only from AMD.

## 3. SGLang

Source: [sgl-project/sglang](https://github.com/sgl-project/sglang), Apache-2.0.

**Release.** v1.0.0, 2026-12-04 on GitHub; PyPI upload 2026-12-01. No GitHub
assets.

**CUDA wheels (PyPI).** Python ≥ 3.11.

| File | Bytes | sha256 |
|---|---|---|
| `sglang-1.0.0-cp312-cp312-manylinux_2_34_x86_64.whl` | 44660587 | `b4a3d63c0ec9ff3fe67bcf3f2cdf981e310ee31204ecf16c356a4b8b8412f47c` |
| `sglang_kernel-0.4.11-cp311-abi3-manylinux2014_x86_64.whl` | 25369986 | `b1ae547c29b94bdf4fb31fcefd2f513d20693c6ec8566620cdf592bf8e463475` |

The pinned dependencies are:

- `torch==2.14.1`
- `sglang-kernel==0.4.11`, which requires `torch==2.14.1`
- `flashinfer_python[cu13]==0.7.4`
- `sgl-deep-gemm==0.2.9`, `sgl-flash-mla==1.0.5`, `sgl-fa3==0.1.0`,
  `quack-kernels==0.6.5`
- `torchaudio==2.11.0`, `torchcodec==0.17.0`

The default stack is CUDA 13, which matches Juiced's vLLM `cu130` environment.
The minimum NVIDIA architecture is not stated on the pages I read (unverified;
FlashInfer generally supports sm75 and newer). `sglang-kernel` 0.4.12 already
requires torch 2.15.0, so the lock must pin 0.4.11.

**ROCm.** No wheels; Docker only.

- Instinct: `lmsysorg/sglang:v1.0.0-rocm{720,724,10}-{mi30x,mi35x}`,
  13–26 GB.
- RDNA3.5 APU: nightly `rocm/sgl-dev:v1.0.0-rocm724-gfx1151-YYYYMMDD`. The
  newest is `-20261206`, 13706637979 bytes uncompressed per Docker Hub
  `full_size`.
  - Built from `docker/rocm-gfx1151.Dockerfile`, with base
    `rocm/pytorch@sha256:7fe531fa…`, `ARG GPU_ARCH=gfx1151`.
  - It compiles `sgl-kernel` with `setup_rocm.py` and
    `AMDGPU_TARGET=${GPU_ARCH}`, builds AITER at a pinned commit, and sets
    `SGLANG_USE_AITER=0`.
- **gfx1150:** Docker Hub has no `rocm/sgl-dev` tags matching `gfx1150`. The
  AMD docs page says gfx1150 and gfx1151 are "wave32 RDNA3.5 iGPUs … not
  covered by the Instinct/CDNA rocm.Dockerfile". The code
  (`srt/utils/device.py::is_gfx115_supported`) matches any `gfx115*`.
  Rebuilding the gfx1151 Dockerfile with `GPU_ARCH=gfx1150` is plausible; it is
  untested, and it depends on the base `rocm/pytorch` image carrying gfx1150
  kernels (unverified).

**Server.** Command:

```sh
python -m sglang.launch_server --model-path <dir|hf-id> --host 127.0.0.1 --port 30000 \
  --context-length 32768 --mem-fraction-static 0.85 \
  --tool-call-parser auto --reasoning-parser auto
```

- On gfx115x add `--attention-backend triton`.
- `GET /health` and `GET /health_generate` (the latter runs one generation).
  `/v1/models`, `/v1/chat/completions`, `/v1/completions`.
- Prints "The server is fired up and ready to roll!" when ready.
- Tool calls and reasoning are split out only when the parsers are set.

**Formats.** HF safetensors directories with FP8, AWQ, GPTQ, MXFP4, NVFP4 and
others. GGUF support is limited and not a target.

**Recommendation: uv environment for CUDA.** Use the vLLM shape:

```
sglang==1.0.0  →  uv pip compile --python-version 3.12 --torch-backend cu130 --generate-hashes
```

Expect roughly 10–12 GiB installed (unverified). Do not share the environment
with vLLM: both pin torch 2.14.x but their other pins differ.

For ROCm, defer. If wanted, follow the vLLM-ROCm pattern:

- A juiced-built job that builds `rocm-gfx1151.Dockerfile` (and a
  `GPU_ARCH=gfx1150` variant).
- Export the image's `/opt/venv` or site-packages plus the ROCm runtime as a
  relocatable `.tar.gz` split into parts.

Blockers: 13–14 GB images, an untested gfx1150 build, and an untested
relocation of an image environment.

Sources: [AMD GPU docs](https://docs.sglang.io/platforms/amd_gpu.html),
[server arguments](https://docs.sglang.io/advanced_features/server_arguments.html),
[PyPI](https://pypi.org/project/sglang/1.0.0/),
[rocm/sgl-dev tags](https://hub.docker.com/r/rocm/sgl-dev/tags),
[rocm-gfx1151.Dockerfile](https://github.com/sgl-project/sglang/blob/v1.0.0/docker/rocm-gfx1151.Dockerfile).

## 4. mistral.rs

Source: [EricLBuehler/mistral.rs](https://github.com/EricLBuehler/mistral.rs),
MIT. Release
[v0.9.5](https://github.com/EricLBuehler/mistral.rs/releases/tag/v0.9.5),
2026-10-19. Notes: Qwen3.8-Flash-Next support and CUDA 13.4 support.

**Prebuilt Linux x86_64 tarballs.** Each holds one file, `mistralrs`. I
inspected the CPU tarball:

- A 114,626,296-byte binary.
- NEEDED only `libc`, `libm`, `libgcc_s` and `ld-linux`; requires GLIBC_2.35.
- Its sha256 matched GitHub's digest.

CUDA tarballs bundle the CUDA runtime libraries; only the driver is needed.

| Asset | Bytes | sha256 |
|---|---|---|
| `mistralrs-cpu-x86_64-unknown-linux-gnu.tar.gz` | 36346799 | `9b542da90b6541abd599ff275e3246fa6e144885bdcd67d1f0aefdba1729f7b5` |
| `mistralrs-cuda130-sm80-x86_64-unknown-linux-gnu.tar.gz` | 814620413 | `9b3e92a2478ca203cd3627ac5e2822cf58016729b0d9da1aebb81a09afbd95fe` |
| `mistralrs-cuda130-sm86-x86_64-unknown-linux-gnu.tar.gz` | 813477683 | `457f64d7f6f346a3c6f306ac6b46f7abde90818e327a5319a2a18bd5883c8892` |
| `mistralrs-cuda130-sm89-x86_64-unknown-linux-gnu.tar.gz` | 806593804 | `c4e287c371b1a48090e5ce78b53bfc09ca52fc2689fa475dae73fb6c571e8deb` |
| `mistralrs-cuda130-sm90-x86_64-unknown-linux-gnu.tar.gz` | 814271937 | `84a4314967e6101bd303c80994650b73cb909ff0229acd8de8e5a56b10dc2a44` |
| `mistralrs-cuda130-sm100-x86_64-unknown-linux-gnu.tar.gz` | 827524794 | `0922184bca65267282c533df8e3ca084cec6e7e61853f9ad7d2b0cbfe2a4fb07` |
| `mistralrs-cuda130-sm120-x86_64-unknown-linux-gnu.tar.gz` | 825680799 | `e3f586d701e641ff3c61fd1efb4059e3bb2bdf7af108976f7a88354b883d7aa6` |

Other CUDA lanes are also published:

- `cuda128`: driver ≥ 12.8, sm80–sm120.
- `cuda131`, `cuda132` (cuTile on sm80/86/89/100/120), `cuda133` (sm90 only).
- aarch64 builds.

Every lane is in the release; `cuda130` matches Juiced's vLLM CUDA baseline
(driver 580+). The `mistralrs` PyPI wheel (0.9.5, 26 MB) is CPU-only; the CUDA
wheels are GitHub assets of about 1 GB each.

**Hardware.**

- CPU on x86_64 and aarch64.
- CUDA on Ampere (sm80) and newer. Turing and older are not supported by the
  prebuilt binaries.
- Metal on macOS.
- **No ROCm, no Vulkan, no NPU.** gfx1150 gets the CPU build only.

**Server.** Command:

```sh
mistralrs serve -m <hf-id|local dir> [-f model.gguf] --host 127.0.0.1 -p <port> --max-model-len 32768
```

- The default bind is `0.0.0.0:1234`, so always pass `--host`.
- Optional flags: `--isq`/`--quant`, `--paged-attn auto|on|off`,
  `--gpu-memory-utilization`, `--kv-cache`, `--no-ui`.
- **`GET /health` (alias `/`) returns 200 when the HTTP server is up and does
  not verify that the model loaded.** Use `GET /v1/models` and its per-model
  `status: loaded` for readiness.
- Routes: OpenAI `/v1/chat/completions`, `/v1/completions`, `/v1/responses`,
  `/v1/embeddings`; Anthropic `/v1/messages`; Prometheus `/metrics`.
- Deviations from OpenAI:
  - `response_format: json_object` is rejected.
  - `parallel_tool_calls`, `stream_options` and `store` are ignored.
  - Agentic and MCP events can interleave in SSE streams.

**Formats.**

- HF safetensors directories.
- GGUF (`-f`, with embedded tokenizer and template).
- UQFF.
- GPTQ, AWQ, HQQ, FP8 and MXFP4.
- In-situ quantization (ISQ) of safetensors at load time.

**Recommendation: prebuilt asset (cheapest of the seven).** Use a new
`Engine::MistralRs` with entrypoint `mistralrs`:

- one `linux(..., "cpu", None, ...)` row
- six `cuda130` rows keyed by SM

No blocker beyond the readiness check and the lack of an AMD GPU path.

## 5. ExLlamaV3 with TabbyAPI

Sources: [turboderp-org/exllamav3](https://github.com/turboderp-org/exllamav3)
(MIT); [theroyallab/tabbyAPI](https://github.com/theroyallab/tabbyAPI)
(AGPL-3.0).

**Releases.**

- ExLlamaV3 v1.7.0, 2026-12-04. Notes: Qwen4 support, "Fix ROCm regression
  breaking dense models".
- TabbyAPI has no releases or tags. `main` is at
  `5a9afb1620734c22aeb46af86cdd6642ea7fa970` (2026-12-04, "Bump exllamav3").

**Wheels (GitHub release assets; PyPI has only the pure-Python wheel and sdist,
with no compiled extension).** Linux cp312:

| Asset | Bytes | sha256 |
|---|---|---|
| `exllamav3-1.7.0+cu128.torch2.9.0-cp312-cp312-linux_x86_64.whl` | 187825261 | `bcc7b4d3b80bd0d55ebc2fc817832f4062473622465d59da38e387fb35663ac7` |
| `exllamav3-1.7.0+cu132.torch2.11.0-cp312-cp312-linux_x86_64.whl` | 184072663 | `a32e56b7562f7372643ab6afe4ada755f44b861dd5ef540f690881c0ea919f38` |
| `exllamav3-1.7.0+cu132.torch2.13.0-cp312-cp312-linux_x86_64.whl` | 186638514 | `50d3f72f9e30282dfa3f58173b482b57a4233d4d7ea1fcfff88c666e7554fb63` |
| `exllamav3-1.7.0+rocm10.0.torch2.13.0-cp312-cp312-linux_x86_64.whl` | 91366414 | `344348d18252ef881b37024e994b361102c79b29596815910430c110c3deb48b` |

The release has 65 assets in all, covering:

- CUDA 12.8 with torch 2.8–2.11 and CUDA 13.2 with torch 2.11–2.13
- cp310–cp314
- Windows builds
- ROCm 10.0 with torch 2.13 for cp312, cp313 and cp314

**Hardware.**

- **CUDA:** compiled for `7.5 8.0 8.6 8.9 9.0 10.0 12.0+PTX` (`build.yml`).
- **ROCm:** built against AMD's pip ROCm SDK 10.0.0 with
  `PYTORCH_ROCM_ARCH="gfx10-1-generic;gfx10-3-generic;gfx11-generic;gfx12-generic"`.
  Per `build.yml`, one wheel covers every RDNA generation; CDNA (wave64) is not
  supported.
- **gfx1150:** `gfx11-generic` code objects load on any gfx11 chip, including
  gfx1150. AMD's index has the needed packages:
  `amd-torch-device-gfx1150` (`2.13.0+rocm10.0.0`, cp312) and
  `rocm-sdk-device-gfx1150` (10.0.0).
  ExLlamaV3 has gfx1100-specific tunings only. **gfx1150 is untested and is the
  most promising new GPU engine for mage** (unverified).
- **No CPU-only mode, no NPU.**

**TabbyAPI as server.** TabbyAPI's `pyproject.toml` defines extras:

- **cu12:** torch 2.9.0+cu128 with the exllamav3 cu128 wheel.
- **cu13:** torch 2.11.0+cu130 with the exllamav3 cu132/torch2.11 wheel, plus
  `triton` and `flash-linear-attention>=0.5.0`.
- **rocm:**
  - `torch==2.13.0+rocm10.0.0` and `rocm[libraries]==10.0.0`, from
    `https://stable.repo.amd.com/rocm/pytorch/whl-next/` and
    `https://stable.repo.amd.com/rocm/core/whl-next/`
  - a per-GPU `amd-torch-device-gfxNNNN` package
  - the exllamav3 rocm10.0 wheel

All exllamav3 wheels are referenced by direct URL. TabbyAPI is run from a
source checkout: `python main.py`. Its CLI flags are generated from the config
model:

```sh
python main.py --host 127.0.0.1 --port 5000 --disable-auth true \
  --model-dir /models --model-name <exl3 dir name> --max-seq-len 32768 --cache-size 32768
```

- `GET /health`, `/v1/models`, `/v1/chat/completions`, `/v1/completions`,
  `/v1/model/load` (admin key), `/metrics`.
- OpenAI-compatible, with HF Jinja chat templates and tool calls handled by the
  template. Its tool-call parsing has not been checked against Juiced's
  expectations (unverified).
- With auth on, TabbyAPI writes generated keys to `api_tokens.yml`. Run with
  `--disable-auth` behind Juiced.

**Formats.** EXL3 directories (safetensors plus `quantization_config`). TabbyAPI
also loads unquantized HF models through ExLlamaV3 conversion paths (unverified).

**Recommendation: uv environment plus a pinned TabbyAPI source tarball.**

- **CUDA lock.** Compile TabbyAPI's cu13 dependency set (torch 2.11.0+cu130, the
  exllamav3 cu132 wheel) with `--generate-hashes`. Direct-URL wheels carry
  `--hash`.
- **ROCm lock.** The same, with AMD's indexes and `amd-torch-device-gfx1150`
  (and gfx1151 and gfx110X variants).
- **TabbyAPI source.** TabbyAPI is not installable from PyPI, and git
  requirements cannot be hash-checked. Package the source at the pinned commit
  in a small juiced-built release (an `engine-tabbyapi-<sha>` tarball through
  `juiced-engine-release.yml`), or pin the GitHub archive tarball with a
  measured sha256. GitHub archive bytes are not guaranteed stable, so a Juiced
  release is safer.

Blockers:

- `environments.rs::uv` always passes `--torch-backend` and has no
  extra-index support, so the ROCm lock needs a code change.
- TabbyAPI is AGPL-3.0. That is fine as an unmodified subprocess, but
  redistributing it means shipping its source, which the tarball does.
- The ROCm port is new: v1.7.0 fixed a ROCm regression.

## 6. KTransformers / kt-kernel

Source: [kvcache-ai/ktransformers](https://github.com/kvcache-ai/ktransformers),
Apache-2.0.

**Releases.**

- v0.7.2, 2026-10-15: DeepSeek-V4-Flash LoRA fine-tuning; no GitHub assets.
- v0.7.0.post4, 2026-09-13: the last release with GitHub assets. Its wheels
  include `kt_kernel-0.7.0.post4-cp312-cp312-manylinux_2_35_x86_64.whl`
  (101519045 bytes,
  `b2788b96588e0e051d68f69e54a878559a66e0d19fc0d98e336c8e8b4dd372c3`) and
  `sglang_kt-0.7.0.post4-…whl` (101370781 bytes,
  `ca468feca62f583b8c9f77a5279864accb3ee2824312c1bee015fbb34f253d1b`).

**PyPI (current).** Install with `pip install 'ktransformers[sglang]==0.7.2'`.

| File | Bytes | sha256 |
|---|---|---|
| `kt_kernel-0.7.2-cp312-cp312-manylinux_2_35_x86_64.whl` | 101509084 | `6345965091e3e562e21871ace08bd1d1228672ea433ad74ceafd4ae8a633eb80` |
| `kt_kernel-0.7.2-cp311-cp311-manylinux_2_35_x86_64.whl` | 101536033 | `23dc85058bd88eecc1452274b986c82625e182f9323fb8b647b8d42517c69801` |
| `ktransformers-0.7.2-py3-none-manylinux_2_35_x86_64.whl` | 102688228 | `49cbf76f3f8bf32034771f8b32671a20e286064debdeb3a565f9e4f378a7f756` |
| `sglang_kt-0.7.2-py3-none-manylinux_2_35_x86_64.whl` | 101389581 | `f24dfb7c555d3d678e4fa12fc7d03edee332b41141bb42086d0af44412f38f2c` |

Requirements:

- `torch==2.9.1`. The release notes validate CUDA 12.8; use torch backend
  cu128.
- `sglang-kt` pins `flashinfer_python==0.6.3`, `torchao==0.9.0`,
  `torchvision==0.24.1` and `accelerate-kt`.
- Python 3.11 or 3.12; glibc 2.35+.
- `sglang-kt` is kvcache-ai's SGLang fork. The kt-kernel README says to use it
  instead of upstream `sglang` (uninstall upstream first).

**Hardware.**

- **CPU MoE kernels:** AMX INT4/INT8 (Sapphire Rapids+), AVX-512 FP8/BF16/RAWINT4
  (Zen 4+ for FP8/BF16), and LLAMAFILE on AVX2 or newer with GGUF CPU
  weights. The CPU variant is detected at runtime; `KT_KERNEL_CPU_VARIANT`
  overrides it.
- **AMD BLIS:** source build.
- **GPU:** NVIDIA CUDA through SGLang. kt-kernel's own CUDA covers sm80–sm90.
- **ROCm:** only in `archive/` (the legacy engine). gfx1150: no. XDNA2: no.

**Server.** Upstream SGLang `launch_server` plus KT flags:

```sh
python -m sglang.launch_server --model-path <gpu weights dir> --host 127.0.0.1 --port <p> \
  --context-length N --kt-method AMXINT4|AMXINT8|LLAMAFILE|... --kt-weight-path <cpu weights> \
  --kt-cpuinfer <physical cores> --kt-threadpool-count <numa nodes> --kt-num-gpu-experts <n> \
  --kt-max-deferred-experts-per-token 2
```

The `kt run <model>` CLI (typer) wraps this with auto-tuned parameters. The HTTP
API and health endpoints are SGLang's (`/health`, `/health_generate`).

**Formats.**

- GPU side: HF safetensors (BF16, FP8 or quantized).
- CPU side: converted AMX INT4/INT8 weights (`scripts/convert_cpu_weights.py`),
  native FP8/BF16/MXFP4, or GGUF for LLAMAFILE.

**Recommendation: uv environment, CUDA only, low priority.**

- Lock: `ktransformers[sglang]==0.7.2` with `--torch-backend cu128`, Python 3.12.
- Catalog as a separate engine. Its SGLang fork and torch 2.9.1 conflict with
  the upstream SGLang environment.

Blockers:

- Per-model CPU weight conversion, which a Juiced pull step would have to own.
- Tuning depends on NUMA and core count.
- Useful mainly on server CPUs with a discrete NVIDIA GPU.
- No path on mage.

## 7. Strata

Canonical repo: [Niko1221/Strata](https://github.com/Niko1221/Strata). The code
is MIT; model weights and bundled third-party runtimes have their own licenses.
Basalt is a separate Blackwell-only fork.

**Release.** v0.2.28, 2026-12-05. Releases come almost daily: v0.2.24 through
v0.2.28 landed between Dec 2 and Dec 5.

Component versions:

- app and Terminal 0.2.28
- Control 0.1.75.2
- engines 0.1.73–0.1.75.1

The signed feed `strata-feed.json` (with `.sig`) lists every package with URL,
size, sha256, `manifest_sha256`, archs and minimum driver. Packages stay on the
release that first published them.

**Architecture.** Two pieces:

1. **Control** (`strata-control-<ver>-linux-x86_64.tar.gz`).
   - Bundles python-build-standalone CPython 3.12.15, hash-locked wheels,
     `strata_control`, `strata_cli` and `serve`. Entry `strata.py`; wrapper
     `bin/strata`.
   - `serve/server.py` is the HTTP server (OpenAI and Anthropic). It starts
     the C++ engine as `strata --serve <args>` and talks to it over
     stdin/stdout.
2. **Engine package** (`components/engine/<version>-<platform>-<backend>[-<variant>]/`).
   - Holds `engine-component.json` (the manifest), the `strata` binary and the
     GPU runtime `.so` files.
   - Control checks every file's size and sha256 against the manifest, and
     refuses to start on a mismatch. Override the location with
     `STRATA_COMPONENTS_DIR`.
   - **Engines are per model family:**
     - `strata-engine`: Qwen3.8-Flash-Next and Qwen3.6 GGUF
     - `strata-q4-lite`: Qwen4-35B-A3B
     - `strata-hy4`: Tencent Hy4-Flash `.strata`
     - `strata-inkling`, `strata-ling32`, `strata-dsv41`

**Linux x86_64 assets (current feed).**

| Asset (release) | Archs | Bytes | sha256 |
|---|---|---|---|
| `strata-control-0.1.75.2-linux-x86_64.tar.gz` (v0.2.28) | n/a | 96533474 | `f642c09664d6fc4fb8cfea597d933537c5cfc0626ac410881b36f1399ae4998b` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-hip-halo.tar.gz` (v0.2.28) | gfx1151 | 199936670 | `e838c9e44f7c6cbb52435dddc7bffaa5bccd57df202ab85239f5fb017bdf8759` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-hip-rx7900.tar.gz` (v0.2.28) | gfx1100–1102 | 214382454 | `2e592fd534ccb19210fc41e7b5be964de907ceef26fad7308448347947edb807` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-hip-rx9070.tar.gz` (v0.2.28) | gfx1200/1201 | 383831607 | `b4a8e5a46c59fc2a0e71105e67ce82e49c1e18ce75e02095795f1f0e3ce8b214` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-hip-rx6000.tar.gz` (v0.2.28) | gfx1030–1032 | 201286774 | `094a8d6f31d6a9cde42f9da0ba68564f555064d73d622e999c860502511b6e29` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-cuda-cuda13.tar.gz` (v0.2.28) | sm75,86,89,120 (+PTX), driver ≥ 580.65 | 636434911 | `61fd7f1596f36665f614ce73c51a9f1321acf59e2cd968e5e1ec03e9c23a7719` |
| `strata-q4-lite-0.1.75.1-linux-x86_64-cuda-cuda12.tar.gz` (v0.2.28) | sm60–sm120, driver ≥ 575.51 | 1056982580 | `402da75673739fbf15d729e980916a20f42b21fada091a20e0eca1ac2b1aeaae` |
| `strata-q4-lite-0.1.74-linux-x86_64-sycl.tar.gz` (v0.2.26) | Intel Arc | 190156837 | `4a1a2d774dc95cc918c828c34cce89a78477ebb1d6757915f6f1de59b26e4c5a` |
| `strata-engine-0.1.73-linux-x86_64-hip-halo.tar.gz` (v0.2.25) | gfx1151 | 271278018 | `0f23bf7e320f691dd4f4ddeaebee827f9d7fa456da57318da94502a2ebb18454` |
| `strata-engine-0.1.73-linux-x86_64-cuda-cuda13.tar.gz` (v0.2.25) | sm75,86,89,120 | 612551028 | `cb26b74a4e62b0f820e600e3dad0d30d33bb69f8de0f2ad3916f9c882cee41a2` |
| `strata-ling32-0.1.73-linux-x86_64-hip.tar.gz` (v0.2.25) | gfx1030…1103, **gfx1150**, 1151, 1200/1201 | 109756354 | `418a77bce9aae25002b16f21ac190b4f9a619350d91a482bde9c50a7a195a077` |
| `strata-hy4-0.1.67-linux-x86_64-hip-rx7900.tar.gz` (v0.2.21) | gfx1100–1103, **gfx1150** | 108173982 | `f77a616d907010aeea0747436be7849afa3a6fbbc649bf87d97b66f464a389ab` |
| `strata-inkling-0.1.73-linux-x86_64-hip-rx7900.tar.gz` (v0.2.25) | gfx1100–1103, **gfx1150** | 97837134 | `3dce219645e9b55159f010c740456ff2507f77621a064c74c156b25f540a713a` |

Other formats:

- **Docker images:** `ghcr.io/niko1221/strata:0.2.28-{cuda12,cuda13,rocm-gfx110x,rocm-gfx120x,rocm-gfx1151,sycl}`.
  The `rocm-igpu` image (890M/880M/780M) is documented as "when published"; no
  such tag exists.
- **AppImage:** the Linux desktop app, `Strata-0.2.28-linux-x86_64.AppImage`. It
  carries no engine and is not needed.

**Hardware.**

- NVIDIA RTX 20–50, Pascal/Volta on the cuda12 package, and DGX Spark.
- AMD RX 6000/7000/9000 and Strix Halo (gfx1151, ROCm 7.14.1 TheRock).
- Intel Arc (SYCL).
- Apple Metal.
- No CPU-only or Vulkan engine; experts spill to RAM or SSD, but a GPU is
  required.

gfx1150 per `docs/AMD_HIP.md`: "Strix Point (890M / 880M, gfx1150) … not
supported by setup". The support table says gfx1150 "builds and runs as an
unvalidated target". One community report (MINISFORUM N5 PRO, 96 GB, TheRock
ROCm 7.14.1, Qwen3.8-Flash-Next IQ3_XXS) measured decode at 15–19 tok/s and
prompts at 125–130 tok/s, 1.5–1.7× faster with
`tools/hip/gfx1150-hipblaslt-100401.txt`. The engine code paths for integrated
gfx11, including the `STRATA_PF_FUSED` defaults, cover gfx1150.

The main Qwen engines (`strata-engine`, `strata-q4-lite`) ship no gfx1150
code. The hy4, inkling and ling32 packages do. XDNA2: no.

**Server.** Command:

```sh
STRATA_COMPONENTS_DIR=<dir> bin/strata serve --profile <strata-model.json> --port <p> [--ready-file <path>] [--output jsonl]
```

- `strata serve` runs in the foreground and ends with its parent, so it suits
  supervision. `strata launch` daemonizes and does not.
- The lower-level form is
  `python serve/server.py --engine strata --config <json> --host … --port …`
  (default port 8095).
- The profile/config JSON (exe, args, cwd, tokenizer, model_name, context and
  related settings) is written by Strata's setup. Juiced would have to generate
  it, or call `strata profile create`. **The schema has not been read yet.**
- **Routes:** `POST /v1/chat/completions` (stream and non-stream),
  `POST /v1/responses`, Anthropic `POST /v1/messages`, `GET /v1/models`,
  `/props`, `/slots`, `/v1/status`, `/v1/telemetry` and `GET /mcp`.
  - `GET /health` answers 200 only once the model is loaded (per
    `docs/LLAMA_SWAP.md`). Loading takes minutes.
- **Quirks:**
  - A DNS-rebinding host check returns 403 for unknown `Host` headers. Set
    `STRATA_ALLOWED_HOSTS`, or use localhost or IP access.
  - Anthropic clients' `output_config.effort` raises thinking.
  - The server docstring says it serves "one sequence at a time behind a FIFO",
    though newer replica and batching work exists.

**Formats.**

- Strata packs: `.strata` Compact/Balanced/Ultra for Qwen4-35B-A3B, and SQ packs
  for Hy4 and Inkling, all on `huggingface.co/strata-engine/*`.
- GGUF for the supported families only (Unsloth UD, ISTA-DASLab GSQ-RCO).
- MTP draft `.pack` files.

It is not a general GGUF runner: each model family has its own engine.

**Recommendation: prebuilt assets for CUDA, gfx1151 and the RDNA dGPUs.**

- Install the Control tarball (self-contained Python) plus one engine package
  per model family and backend.
- Put them in a Juiced-owned `STRATA_COMPONENTS_DIR`.
- Pin them from the signed feed's size and sha256.

For mage (gfx1150), use a **juiced-built engine**:

```sh
cmake -S engine -B build -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DSTRATA_ENABLE_HIP=ON -DSTRATA_ENABLE_CUDA=OFF -DCMAKE_HIP_ARCHITECTURES=gfx1150 …
```

- Build it against TheRock ROCm, then package it with
  `tools/packaging/package_engine.py` so Control's manifest check passes.
- Alternatively, first try the existing gfx1150-capable hy4, inkling and ling32
  packages to validate the path.

Blockers:

- Per-family engines multiply the catalog rows.
- The profile JSON is owned by Strata's setup.
- gfx1150 is unvalidated upstream.
- The daily release cadence makes pins go stale fast.
- The single-sequence serving model.

Sources: [README](https://github.com/Niko1221/Strata#readme),
[AGENTS.md](https://github.com/Niko1221/Strata/blob/main/AGENTS.md),
[docs/AMD_HIP.md](https://github.com/Niko1221/Strata/blob/main/docs/AMD_HIP.md),
[docs/LLAMA_SWAP.md](https://github.com/Niko1221/Strata/blob/main/docs/LLAMA_SWAP.md),
[docs/TERMINAL.md](https://github.com/Niko1221/Strata/blob/main/docs/TERMINAL.md),
[tools/packaging/README.md](https://github.com/Niko1221/Strata/blob/main/tools/packaging/README.md),
[v0.2.28 release](https://github.com/Niko1221/Strata/releases/tag/v0.2.28).

## Suggested order

1. **mistral.rs.** Prebuilt rows only; a launch contract with a
   `/v1/models`-based readiness check.
2. **ExLlamaV3 + TabbyAPI, ROCm gfx1150 lock first.** It is the only new GPU
   engine with a credible gfx1150 path. It needs extra-index support in
   `environments.rs::uv` and a small TabbyAPI source release.
3. **ik_llama.cpp.** An `engine-ikllama-*` job in `juiced-engine-release.yml`.
   The AVX-512 CPU build benefits mage; CUDA builds cannot be tested there.
4. **SGLang CUDA uv lock.** Mirrors vLLM; untested on mage.
5. **Strata.** Prebuilt rows for CUDA and gfx1151. A gfx1150 engine build is
   optional and depends on settling the profile JSON contract.
6. **KTransformers.** CUDA uv lock; low value for current hardware.
7. **Ryzen AI OGA.** Skip; FLM covers XDNA2. Revisit if AMD ships hybrid on Linux.

## Open items

- Strata profile JSON schema and `engine-component.json` format
  (`tools/packaging/ENGINE-COMPONENT.md`): not read.
- Whether uv honors index lines inside `-r` files alongside `--torch-backend`.
- Whether the `rocm/pytorch` base used by SGLang's gfx1151 Dockerfile carries
  gfx1150 kernels.
- The exact minimum NVIDIA arch for SGLang 1.0.0.
- Whether the `rai-1.9` branch of ryzenai-server builds on Linux.
- Whether XRT 2.26 and its amdxdna plugin coexist with the in-kernel amdxdna
  driver that FLM uses.
