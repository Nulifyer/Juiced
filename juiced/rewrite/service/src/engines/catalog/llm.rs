use super::{
    ArchiveFormat, Build, Engine, EngineInfo, Environment, EnvironmentSource, Image, Layer,
    PythonRelease, PythonUpstream, Runtime, RuntimeHost, SourceTree, SupportRow, arm64, image,
    linux, with_environment, with_runtime,
};
use crate::config::Provider;

const LLAMA: &str = super::ENGINE_BUILDS;
const LLAMA_TAG: &str = "llama.cpp-b13046";
const FLM: &str = super::ENGINE_BUILDS;
const FLM_TAG: &str = "fastflowlm-v1.0.14";
const HYBRID: &str = "Nulifyer/llama-xdna-hybrid";
const HYBRID_TAG: &str = "rocm-v0.3.2";
const HRX: &str = super::ENGINE_BUILDS;
const HRX_TAG: &str = "llama-hrx-hrx-b148";
const DS4: &str = super::ENGINE_BUILDS;
const DS4_TAG: &str = "ds4-b0012";
const ORT: &str = super::ENGINE_BUILDS;
const ORT_TAG: &str = "ort-server-0.4.0";
const MISTRALRS: &str = super::ENGINE_BUILDS;
const MISTRALRS_TAG: &str = "mistral.rs-v0.9.5";
const STRATA: &str = "Niko1221/Strata";
/// Strata publishes each component on the release that first built it, so the engine package
/// and the Control bundle come from different releases.
const STRATA_ENGINE_TAG: &str = "v0.2.25";
/// Strata's Control bundle: its own CPython, the HTTP server that drives the engine over
/// stdin and stdout, and the tokenizer tool. Only what serving needs is kept.
static STRATA_CONTROL: Runtime = Runtime {
    name: "strata-control",
    host: RuntimeHost::Github,
    version: "0.1.75.2",
    gpu_target: "any",
    path: "Niko1221/Strata/releases/download/v0.2.28",
    asset: "strata-control-0.1.75.2-linux-x86_64.tar.gz",
    archive_bytes: 96533474,
    sha256: "f642c09664d6fc4fb8cfea597d933537c5cfc0626ac410881b36f1399ae4998b",
    format: ArchiveFormat::TarGz,
    directory: "control",
    members: &[
        "BUNDLE.json",
        "COMMIT",
        "VERSION",
        "data/",
        "python/bin/python3",
        "python/lib/",
        "serve/",
        "setup.py",
        "strata.py",
        "strata_cli/",
        "strata_control/",
        "third_party/",
        "tools/",
    ],
};
const IK_LLAMA: &str = "ikawrakow/ik_llama.cpp";
const IK_CPU: (&str, &str) = (
    "cpu-server-5325",
    "9b349eccbf9b81c1628d3b54d4712912d03e41cf476eb6d1378a7440b07c4883",
);
const IK_CUDA: (&str, &str) = (
    "cu13-server-5325",
    "4d688c366ea86ee20ee16aa9b2943533886d1ed4a02595a7967ce139de876e85",
);
/// The CPU image's library and `llama-server` layers.
const IK_CPU_IMAGE: Image = Image {
    registry: "ghcr.io",
    repository: "ikawrakow/ik-llama-cpp",
    layer_count: 5,
    layers: &[
        Layer {
            position: 3,
            sha256: "cfafbd885ef26062e2b3de83670e8cd59bbe0f7fe675a37c61cd9e9d5d1ce3f8",
            bytes: 11119985,
            members: &["app/"],
        },
        Layer {
            position: 4,
            sha256: "2ebe86bc74aed85af80045c64a734c048d66cc4b2604d57b3355d59474bfb3c9",
            bytes: 7189947,
            members: &["app/"],
        },
    ],
};
/// The CUDA 13 image also takes the CUDA runtime and cuBLAS from NVIDIA's base layers.
const IK_CUDA_IMAGE: Image = Image {
    registry: "ghcr.io",
    repository: "ikawrakow/ik-llama-cpp",
    layer_count: 14,
    layers: &[
        Layer {
            position: 2,
            sha256: "2461f341662cdfe9c286bfdc0c697d1ef3e31b196ef3d95990494c27902e537a",
            bytes: 148277847,
            members: &["libcudart.so"],
        },
        Layer {
            position: 6,
            sha256: "e057baa91bc24d2a2ca33cebf7b7236e044ef239b15aef11710c0e59fc58d9ae",
            bytes: 1276111780,
            members: &["libcublas.so", "libcublasLt.so"],
        },
        Layer {
            position: 12,
            sha256: "0fac14a23bd68e6b03585920c85a789467949e4d7e550027d631728f2e6a3130",
            bytes: 634091547,
            members: &["app/"],
        },
        Layer {
            position: 13,
            sha256: "c456ae2127e837619ca7f6c8d96418d9f9ccc8b8ee4f13d9e41bbe877c5fa45c",
            bytes: 7169644,
            members: &["app/"],
        },
    ],
};
const UV: &str = "astral-sh/uv";
const UV_TAG: &str = "0.13.13";

const GIB: u64 = 1024 * 1024 * 1024;

/// vLLM 0.34.0 with PyTorch 2.14 for CUDA 13.0 (sm_75 through sm_121), installed by uv
/// from hash-pinned wheels.
pub(super) const VLLM_CUDA: Environment = Environment {
    version: "vllm 0.34.0 (CUDA 13.0)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "cu130",
        lock: include_str!("locks/vllm-0.34.0-cu130.txt"),
        lock_sha256: "bff40364bdd6c3a2265fafd59694fd2210c8235e9907dcdbb70339b02e44a3e2",
        source: None,
        indexes: &[],
        compile: None,
    },
    installed_bytes: 12 * GIB,
    upstream: Some(&PythonUpstream {
        release: "0.34.0",
        source: PythonRelease::Pypi { package: "vllm" },
        requirements: "vllm=={version}\nziglang==0.17.1\n",
        display: "vllm {version} (CUDA 13.0)",
    }),
};

/// SGLang 1.0.0 with PyTorch 2.14 for CUDA 13.0. Its kernels compile at first start with
/// NVIDIA's nvcc wheel, pinned to the CUDA 13.0 headers PyTorch's runtime ships.
static SGLANG_CUDA: Environment = Environment {
    version: "sglang 1.0.0 (CUDA 13.0)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "cu130",
        lock: include_str!("locks/sglang-1.0.0-cu130.txt"),
        lock_sha256: "186c5ce156537ffab65a710090240636a47b981a196e2561b6fe1133f5fcf018",
        source: None,
        indexes: &[],
        compile: None,
    },
    installed_bytes: 12 * GIB,
    upstream: Some(&PythonUpstream {
        release: "1.0.0",
        source: PythonRelease::Pypi { package: "sglang" },
        requirements: "sglang=={version}\nnvidia-cuda-nvcc==13.0.*\nnvidia-cuda-crt==13.0.*\nnvidia-nvvm==13.0.*\nnvidia-cuda-cccl==13.0.*\nziglang==0.17.1\n",
        display: "sglang {version} (CUDA 13.0)",
    }),
};

/// TabbyAPI publishes no releases, so its source comes from GitHub's archive of one commit.
static TABBYAPI: SourceTree = SourceTree {
    repository: "theroyallab/tabbyAPI",
    commit: "5a9afb1620734c22aeb46af86cdd6642ea7fa970",
    bytes: 864623,
    sha256: "ccae24e844a0c00164ad0c85963041aa2a9fe8f5cc3fa576ab619b61a27f5051",
    directory: "tabbyapi",
};

/// TabbyAPI's Linux dependencies (its pyproject.toml at the pinned commit), with the C
/// compiler Triton needs for its launcher stubs.
macro_rules! tabbyapi_requirements {
    () => {
        "flash-linear-attention>=0.5.0\nfastapi-slim>=0.115\npydantic>=2.11,<3\nruamel.yaml\nrich\nuvicorn>=0.28.1\njinja2>=3.1.0\nloguru\nsse-starlette>=2.2.0\npackaging\ntokenizers>=0.21.0\nnumpy\naiofiles\naiohttp\nasync_lru\nhuggingface_hub\npsutil\nhttptools>=0.5.0\npillow\nrequests\nuvloop\nsetuptools\nziglang==0.17.1\n"
    };
}

static EXLLAMAV3_CUDA_UPSTREAM: PythonUpstream = PythonUpstream {
    release: "v1.7.0",
    source: PythonRelease::GithubWheel {
        repository: "turboderp-org/exllamav3",
        asset: "exllamav3-1.7.0+cu132.torch2.11.0-cp312-cp312-linux_x86_64.whl",
    },
    requirements: concat!(
        "torch==2.11.0\ntriton\nexllamav3 @ {wheel}\n",
        tabbyapi_requirements!()
    ),
    display: "exllamav3 {version} + TabbyAPI 5a9afb16 (CUDA 13.0)",
};

/// ExLlamaV3 1.7.0 with PyTorch 2.11 for CUDA 13.0, served by TabbyAPI.
static EXLLAMAV3_CUDA: Environment = Environment {
    version: "exllamav3 1.7.0 + TabbyAPI 5a9afb16 (CUDA 13.0)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "cu130",
        lock: include_str!("locks/exllamav3-1.7.0-cu130.txt"),
        lock_sha256: "b38da90797408bf2f40b1d6ea67fda25a156b5632adb3ff4983a25dd38c07d1f",
        source: Some(&TABBYAPI),
        indexes: &[],
        compile: None,
    },
    installed_bytes: 10 * GIB,
    upstream: Some(&EXLLAMAV3_CUDA_UPSTREAM),
};

/// AMD publishes PyTorch for ROCm, with one device package per GPU target, on its own indexes.
const AMD_INDEXES: &[&str] = &[
    "https://stable.repo.amd.com/rocm/pytorch/whl-next/",
    "https://stable.repo.amd.com/rocm/core/whl-next/",
    "https://pypi.org/simple",
];

/// ExLlamaV3 1.7.0 with PyTorch 2.13 for ROCm 10.0, served by TabbyAPI.
static EXLLAMAV3_ROCM_GFX1150: Environment = Environment {
    version: "exllamav3 1.7.0 + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1150)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "rocm10.0",
        lock: include_str!("locks/exllamav3-1.7.0-rocm10.0-gfx1150.txt"),
        lock_sha256: "c7608f491808436782f68679639778b5900263dab4f9452095fab86f857ce177",
        source: Some(&TABBYAPI),
        indexes: AMD_INDEXES,
        compile: None,
    },
    installed_bytes: 7 * GIB,
    upstream: Some(&PythonUpstream {
        release: "v1.7.0",
        source: PythonRelease::GithubWheel {
            repository: "turboderp-org/exllamav3",
            asset: "exllamav3-1.7.0+rocm10.0.torch2.13.0-cp312-cp312-linux_x86_64.whl",
        },
        requirements: concat!(
            "torch==2.13.0+rocm10.0.0\namd-torch-device-gfx1150==2.13.0+rocm10.0.0\nexllamav3 @ {wheel}\n",
            tabbyapi_requirements!()
        ),
        display: "exllamav3 {version} + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1150)",
    }),
};
static EXLLAMAV3_ROCM_GFX1151: Environment = Environment {
    version: "exllamav3 1.7.0 + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1151)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "rocm10.0",
        lock: include_str!("locks/exllamav3-1.7.0-rocm10.0-gfx1151.txt"),
        lock_sha256: "4eedaf4a80724b74b2b5bed4c8bb08455965f03b35a42171b822e31dc4c95e50",
        source: Some(&TABBYAPI),
        indexes: AMD_INDEXES,
        compile: None,
    },
    installed_bytes: 7 * GIB,
    upstream: Some(&PythonUpstream {
        release: "v1.7.0",
        source: PythonRelease::GithubWheel {
            repository: "turboderp-org/exllamav3",
            asset: "exllamav3-1.7.0+rocm10.0.torch2.13.0-cp312-cp312-linux_x86_64.whl",
        },
        requirements: concat!(
            "torch==2.13.0+rocm10.0.0\namd-torch-device-gfx1151==2.13.0+rocm10.0.0\nexllamav3 @ {wheel}\n",
            tabbyapi_requirements!()
        ),
        display: "exllamav3 {version} + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1151)",
    }),
};
macro_rules! exllamav3_rocm {
    ($target:literal, $environment:expr) => {
        with_environment(
            linux(
                Engine::ExLlamaV3,
                "rocm",
                Some($target),
                (UV, UV_TAG),
                (
                    "uv-x86_64-unknown-linux-gnu.tar.gz",
                    17316400,
                    "f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9",
                ),
                ArchiveFormat::TarGz,
            ),
            $environment,
        )
    };
}

/// AMD's portable vLLM ROCm environment carries every supported GPU target in one archive,
/// so each declared target resolves to the same build.
const VLLM_ROCM_HOST: &str = "rocm.frameworks-nightlies.amd.com";
const VLLM_ROCM_TAG: &str =
    "vllm-portable-rocm-device-all-0.34.1.dev0_g62d4bc3c7.d20261202.rocm103-py314-x64";
const VLLM_ROCM_ASSET: &str =
    "vllm-portable-rocm-device-all-0.34.1.dev0_g62d4bc3c7.d20261202.rocm103-py314-x64.tar.gz";
const VLLM_ROCM_BYTES: u64 = 10224674530;
const VLLM_ROCM_SHA256: &str = "a2a1592000d16066d6eb40c9947082de0922cb6672a94fb9855e7cb0254440c3";
static VLLM_ROCM: Environment = Environment {
    version: "vllm 0.34.1.dev0 (ROCm 10.3)",
    source: EnvironmentSource::Vendor {
        path: "whl-multi-arch-staging/vllm/tarball",
        sha256: VLLM_ROCM_SHA256,
    },
    installed_bytes: 23 * GIB,
    upstream: None,
};
macro_rules! vllm_rocm {
    ($target:literal) => {
        with_environment(
            linux(
                Engine::Vllm,
                "rocm",
                Some($target),
                (VLLM_ROCM_HOST, VLLM_ROCM_TAG),
                (VLLM_ROCM_ASSET, VLLM_ROCM_BYTES, VLLM_ROCM_SHA256),
                ArchiveFormat::TarGz,
            ),
            &VLLM_ROCM,
        )
    };
}

macro_rules! cuda {
    ($sm:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::LlamaCpp,
            "cuda",
            Some($sm),
            (LLAMA, LLAMA_TAG),
            (
                concat!("llama-b13046-linux-cuda-", $sm, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}
macro_rules! mistralrs_cuda {
    ($sm:literal, $target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::MistralRs,
            "cuda",
            Some($target),
            (MISTRALRS, MISTRALRS_TAG),
            (
                concat!(
                    "mistralrs-cuda130-",
                    $sm,
                    "-x86_64-unknown-linux-gnu.tar.gz"
                ),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}
macro_rules! ik_cuda {
    ($target:literal) => {
        image(
            Engine::IkLlamaCpp,
            "cuda",
            Some($target),
            IK_LLAMA,
            IK_CUDA,
            &IK_CUDA_IMAGE,
        )
    };
}
macro_rules! rocm {
    ($target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::LlamaCpp,
            "rocm",
            Some($target),
            (LLAMA, LLAMA_TAG),
            (
                concat!("llama-b13046-linux-rocm-", $target, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}
pub(super) const ENGINES: &[EngineInfo] = &[
    EngineInfo {
        engine: Engine::LlamaCpp,
        name: "llama.cpp",
        aliases: &["llamacpp", "llama-cpp"],
        recipe: "llamacpp",
        provider: Provider::LlamaCpp,
        entrypoint: "llama-server",
        accepts_experimental: false,
        licenses: &["MIT"],
        display: "llama.cpp",
        purpose: "Chat and embeddings from GGUF files, with image input when the model has a projector",
        tasks: &["chat", "embeddings"],
        formats: &["GGUF"],
        upstream: "https://github.com/ggml-org/llama.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::IkLlamaCpp,
        name: "ik_llama.cpp",
        aliases: &["ik-llama-cpp", "ik_llama", "ikllamacpp"],
        recipe: "ik-llamacpp",
        provider: Provider::IkLlamaCpp,
        entrypoint: "llama-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "ik_llama.cpp",
        purpose: "Chat from GGUF files with faster CPU and hybrid CPU and GPU runs of large MoE models, and its own IQ_K quantizations",
        tasks: &["chat"],
        formats: &["GGUF"],
        upstream: "https://github.com/ikawrakow/ik_llama.cpp",
        note: Some(
            "Installs from the project's container images. No AMD GPU build is published; AMD hosts run the CPU build. The CUDA build carries kernels for RTX 30 and 40 GPUs; other NVIDIA GPUs compile them on first load, which takes several minutes once.",
        ),
    },
    EngineInfo {
        engine: Engine::FastFlowLm,
        name: "fastflowlm",
        aliases: &["flm"],
        recipe: "flm",
        provider: Provider::FastFlowLm,
        entrypoint: "flm-real",
        accepts_experimental: false,
        licenses: &["LicenseRef-FastFlowLM-Binary", "MIT"],
        display: "FastFlowLM",
        purpose: "Chat on the XDNA 2 NPU",
        tasks: &["chat"],
        formats: &["FLM"],
        upstream: "https://github.com/ROCm/FastFlowLM",
        note: None,
    },
    EngineInfo {
        engine: Engine::Vllm,
        name: "vllm",
        aliases: &[],
        recipe: "vllm",
        provider: Provider::Vllm,
        entrypoint: "python3",
        accepts_experimental: true,
        licenses: &["Apache-2.0", "BSD-3-Clause", "PSF-2.0"],
        display: "vLLM",
        purpose: "Chat from Transformers checkpoints, including vision-language models",
        tasks: &["chat"],
        formats: &["safetensors folder"],
        upstream: "https://github.com/vllm-project/vllm",
        note: Some(
            "Installs as a Python environment. The first load compiles kernels and can take several minutes.",
        ),
    },
    EngineInfo {
        engine: Engine::Sglang,
        name: "sglang",
        aliases: &["sgl"],
        recipe: "sglang",
        provider: Provider::Sglang,
        entrypoint: "python3",
        accepts_experimental: true,
        licenses: &["Apache-2.0", "BSD-3-Clause", "MIT", "PSF-2.0"],
        display: "SGLang",
        purpose: "Chat from Transformers checkpoints with a shared prefix cache, on NVIDIA GPUs",
        tasks: &["chat"],
        formats: &["safetensors folder"],
        upstream: "https://github.com/sgl-project/sglang",
        note: Some(
            "Installs as a Python environment of about 11 GB. The first load compiles kernels for the GPU and can take several minutes.",
        ),
    },
    EngineInfo {
        engine: Engine::Ds4,
        name: "ds4",
        aliases: &["dwarfstar4", "ds4-server"],
        recipe: "ds4",
        provider: Provider::Ds4,
        entrypoint: "ds4-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "DwarfStar4",
        purpose: "DeepSeek V4 chat from its own GGUF files, text only",
        tasks: &["chat"],
        formats: &["GGUF"],
        upstream: "https://github.com/antirez/ds4",
        note: None,
    },
    EngineInfo {
        engine: Engine::MistralRs,
        name: "mistralrs",
        aliases: &["mistral.rs", "mistral-rs"],
        recipe: "mistralrs",
        provider: Provider::MistralRs,
        entrypoint: "mistralrs",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "mistral.rs",
        purpose: "Chat from GGUF files in a Rust engine with paged attention and prefix caching on NVIDIA",
        tasks: &["chat"],
        formats: &["GGUF"],
        upstream: "https://github.com/EricLBuehler/mistral.rs",
        note: Some("No AMD GPU build is published; AMD hosts run the CPU build."),
    },
    EngineInfo {
        engine: Engine::ExLlamaV3,
        name: "exllamav3",
        aliases: &["exl3", "tabbyapi"],
        recipe: "exllamav3",
        provider: Provider::ExLlamaV3,
        entrypoint: "python3",
        accepts_experimental: true,
        licenses: &[
            "MIT",
            "AGPL-3.0-only",
            "Apache-2.0",
            "BSD-3-Clause",
            "PSF-2.0",
        ],
        display: "ExLlamaV3",
        purpose: "Chat from EXL3-quantized checkpoints on NVIDIA GPUs, served by TabbyAPI",
        tasks: &["chat"],
        formats: &["EXL3 folder"],
        upstream: "https://github.com/turboderp-org/exllamav3",
        note: Some(
            "Installs as a Python environment of about 9 GB on NVIDIA or 7 GB on Radeon. The first request after a load compiles kernels.",
        ),
    },
    EngineInfo {
        engine: Engine::Strata,
        name: "strata",
        aliases: &[],
        recipe: "strata",
        provider: Provider::Strata,
        entrypoint: "python3.12",
        accepts_experimental: true,
        licenses: &["MIT", "PSF-2.0"],
        display: "Strata",
        purpose: "Chat from Qwen3.6-35B-A3B GGUF files with experts spilled to RAM, on NVIDIA GPUs",
        tasks: &["chat"],
        formats: &["GGUF"],
        upstream: "https://github.com/Niko1221/Strata",
        note: Some(
            "Runs only qwen35moe GGUFs that carry the MTP layer, such as Unsloth's Qwen3.6-35B-A3B-MTP-GGUF. Keeps a copy of every expert in RAM when they do not all fit in VRAM. Needs NVIDIA driver 580.65 or newer.",
        ),
    },
    EngineInfo {
        engine: Engine::OnnxRuntime,
        name: "onnxruntime",
        aliases: &["ort-server", "onnx-runtime"],
        recipe: "onnxruntime",
        provider: Provider::OnnxRuntime,
        entrypoint: "ort-server",
        accepts_experimental: true,
        licenses: &["Apache-2.0", "MIT"],
        display: "ONNX Runtime",
        purpose: "Text classification from exported ONNX encoders",
        tasks: &["classify"],
        formats: &["ONNX folder"],
        upstream: "https://github.com/lemonade-sdk/ort-server",
        note: None,
    },
];

/// vLLM on NVIDIA has no native support row; the CUDA 13 wheels cover these targets.
/// mistral.rs and ik_llama.cpp have no native recipe at all, so their rows are the whole of
/// their support.
pub(super) const SUPPLEMENTAL_SUPPORT_ROWS: &[SupportRow] = &[
    SupportRow {
        recipe: "vllm",
        backend: "cuda",
        tier: "experimental",
        format: "python",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_75, sm_80, sm_86, sm_89, sm_90, sm_100, sm_120, sm_121)",
    },
    SupportRow {
        recipe: "sglang",
        backend: "cuda",
        tier: "experimental",
        format: "python",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_80, sm_86, sm_89, sm_90, sm_100, sm_120, sm_121)",
    },
    SupportRow {
        recipe: "exllamav3",
        backend: "cuda",
        tier: "experimental",
        format: "python",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_75, sm_80, sm_86, sm_89, sm_90, sm_100, sm_120)",
    },
    SupportRow {
        recipe: "exllamav3",
        backend: "rocm",
        tier: "experimental",
        format: "python",
        os: &["linux"],
        device_declaration: "amd_gpu (gfx1150, gfx1151)",
    },
    SupportRow {
        recipe: "ik-llamacpp",
        backend: "cpu",
        tier: "experimental",
        format: "native",
        os: &["linux"],
        device_declaration: "cpu (x86_64)",
    },
    SupportRow {
        recipe: "ik-llamacpp",
        backend: "cuda",
        tier: "experimental",
        format: "native",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_75, sm_80, sm_86, sm_89, sm_90, sm_100, sm_120, sm_121)",
    },
    SupportRow {
        recipe: "strata",
        backend: "cuda",
        tier: "experimental",
        format: "native",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_75, sm_86, sm_89, sm_120)",
    },
    SupportRow {
        recipe: "mistralrs",
        backend: "cuda",
        tier: "experimental",
        format: "native",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_80, sm_86, sm_89, sm_90, sm_100, sm_120)",
    },
    SupportRow {
        recipe: "mistralrs",
        backend: "cpu",
        tier: "experimental",
        format: "native",
        os: &["linux"],
        device_declaration: "cpu (x86_64)",
    },
];

/// Digests are the `sha256:` values GitHub publishes for each release asset.
pub(super) const BUILDS: &[Build] = &[
    linux(
        Engine::LlamaCpp,
        "cpu",
        None,
        (LLAMA, LLAMA_TAG),
        (
            "llama-b13046-bin-ubuntu-x64.tar.gz",
            23820334,
            "a54bf0b79e28349f5a4e4bbe35b5ac8eb172823583cb96fce0eb9d04e3bbedef",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::LlamaCpp,
        "vulkan",
        None,
        (LLAMA, LLAMA_TAG),
        (
            "llama-b13046-bin-ubuntu-vulkan-x64.tar.gz",
            36596231,
            "7fc9ba213d93dabd4f5d353f684e01c4f8fb0818978e29a8fd42760ed9bb09c0",
        ),
        ArchiveFormat::TarGz,
    ),
    cuda!(
        "sm_75",
        448371962,
        "5b20828731f3b5e7363272a2d15cd35ff5f22917f3ad3c5ffb84239eb5f493d9"
    ),
    cuda!(
        "sm_80",
        448008598,
        "388aa79f5a6514c00252493a52ce481b4ee5c3d9b305536bf2725c8ff22a533b"
    ),
    cuda!(
        "sm_86",
        446125996,
        "c1c4a9eeace059889fce134ebb3811819cb5ddddc03636f26e8c9d202e3fae73"
    ),
    cuda!(
        "sm_89",
        446275905,
        "0ffa8b6911b0481b33e55a173c2434a837418aab09406810caa8bb16648b3d33"
    ),
    cuda!(
        "sm_90",
        448373316,
        "057647fc7820adc2402bb1fab45a8509707f925c00eb8f6a34e8c644e09f3bc7"
    ),
    cuda!(
        "sm_100",
        450523043,
        "4c73b72058bc5cc25dd45a46d117e8fdbd8c0b125ace842751bd7da85c5d403a"
    ),
    cuda!(
        "sm_120",
        450545794,
        "3f9680bffee34ee28242397113af271005bcd7a131cf32dc75c0c87846f87ed4"
    ),
    cuda!(
        "sm_121",
        450509971,
        "eb17affa48524608b59c7d9c83d8c6163397f5cf746dcbed1ca17060477a7c52"
    ),
    rocm!(
        "gfx103X",
        336425502,
        "e966da7957d5985386124a6d9a9e8713e22ced457c05dbaa96eeddf5c3b7ad41"
    ),
    rocm!(
        "gfx110X",
        308111238,
        "37cffcfb5de3aab9e6d810b5767fbcadfe6d04adf796387ea44322be0284c6fb"
    ),
    rocm!(
        "gfx1150",
        177852346,
        "39f2e43e9ffcf2952da6a2bb84d31fd2f95d4bdb9a355aa14f6e8178367668f2"
    ),
    rocm!(
        "gfx1151",
        181544336,
        "e2be9d65b7571d99118d3e7a3a094656f914dd51328465ead7e880f8a8315277"
    ),
    rocm!(
        "gfx120X",
        607610071,
        "1a4c0d24564e2374284ad5483ad3276a44b9c995f7ba2fd66fae16c86563eb8d"
    ),
    rocm!(
        "gfx908",
        179885525,
        "95aee2f78a8732f2ef1d062f569eddf93ce181d24ef701c34d57d118d10cdff1"
    ),
    rocm!(
        "gfx90a",
        295204322,
        "3be57dc671a470e8a1b7ef0c1fd9df4bbbb9720b5264425b1ec9206c067838f6"
    ),
    linux(
        Engine::FastFlowLm,
        "npu",
        None,
        (FLM, FLM_TAG),
        (
            "fastflowlm_1.0.14_linux.tar.gz",
            50608062,
            "5b72ad4292e7348d6aa7170c26527aa5a5ea87a49557dd19290fadd4fbf3291c",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::LlamaCpp,
        "hybrid-rocm",
        Some("gfx1150"),
        (HYBRID, HYBRID_TAG),
        (
            "llama-xdna-hybrid-linux-rocm-gfx1150-x86_64.tar.gz",
            1069727615,
            "f9d2825c59a2c7a755c36a6482a20525ebf16521441e1b3b4860c709c1016a1b",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::LlamaCpp,
        "hrx",
        None,
        (HRX, HRX_TAG),
        (
            "llama-hrx-b148-bin-manylinux-hrx-x64.tar.gz",
            38773185,
            "1f66510c79f99d080ae94827e9c4138a724d3c919bbb25b378bc619299bf879f",
        ),
        ArchiveFormat::TarGz,
    ),
    // Upstream ds4 publishes no binaries; lemonade-sdk/ds4-rocm builds a pinned commit
    // and bundles the ROCm runtime, and engine-builds mirrors it. Only gfx1151 is published.
    linux(
        Engine::Ds4,
        "rocm",
        Some("gfx1151"),
        (DS4, DS4_TAG),
        (
            "ds4-b0012-linux-rocm-gfx1151-x64.tar.gz",
            188407611,
            "917d2b009aaa9f3e42e04ef94e19d93b73f922600c606105872ea6c37f0c2181",
        ),
        ArchiveFormat::TarGz,
    ),
    // ik_llama.cpp publishes container images only; the install keeps their engine layers.
    image(
        Engine::IkLlamaCpp,
        "cpu",
        None,
        IK_LLAMA,
        IK_CPU,
        &IK_CPU_IMAGE,
    ),
    ik_cuda!("sm_75"),
    ik_cuda!("sm_80"),
    ik_cuda!("sm_86"),
    ik_cuda!("sm_89"),
    ik_cuda!("sm_90"),
    ik_cuda!("sm_100"),
    ik_cuda!("sm_120"),
    ik_cuda!("sm_121"),
    // Each upstream tarball holds the single `mistralrs` binary; CUDA ones bundle the CUDA
    // 13.0 runtime libraries.
    linux(
        Engine::MistralRs,
        "cpu",
        None,
        (MISTRALRS, MISTRALRS_TAG),
        (
            "mistralrs-cpu-x86_64-unknown-linux-gnu.tar.gz",
            36346799,
            "9b542da90b6541abd599ff275e3246fa6e144885bdcd67d1f0aefdba1729f7b5",
        ),
        ArchiveFormat::TarGz,
    ),
    mistralrs_cuda!(
        "sm80",
        "sm_80",
        814620413,
        "9b3e92a2478ca203cd3627ac5e2822cf58016729b0d9da1aebb81a09afbd95fe"
    ),
    mistralrs_cuda!(
        "sm86",
        "sm_86",
        813477683,
        "457f64d7f6f346a3c6f306ac6b46f7abde90818e327a5319a2a18bd5883c8892"
    ),
    mistralrs_cuda!(
        "sm89",
        "sm_89",
        806593804,
        "c4e287c371b1a48090e5ce78b53bfc09ca52fc2689fa475dae73fb6c571e8deb"
    ),
    mistralrs_cuda!(
        "sm90",
        "sm_90",
        814271937,
        "84a4314967e6101bd303c80994650b73cb909ff0229acd8de8e5a56b10dc2a44"
    ),
    mistralrs_cuda!(
        "sm100",
        "sm_100",
        827524794,
        "0922184bca65267282c533df8e3ca084cec6e7e61853f9ad7d2b0cbfe2a4fb07"
    ),
    mistralrs_cuda!(
        "sm120",
        "sm_120",
        825680799,
        "e3f586d701e641ff3c61fd1efb4059e3bb2bdf7af108976f7a88354b883d7aa6"
    ),
    // The engine package holds the `strata` binary and its CUDA 13 runtime libraries; the
    // Control bundle extracts beside it as `control/`.
    with_runtime(
        linux(
            Engine::Strata,
            "cuda",
            None,
            (STRATA, STRATA_ENGINE_TAG),
            (
                "strata-engine-0.1.73-linux-x86_64-cuda-cuda13.tar.gz",
                612551028,
                "cb26b74a4e62b0f820e600e3dad0d30d33bb69f8de0f2ad3916f9c882cee41a2",
            ),
            ArchiveFormat::TarGz,
        ),
        &STRATA_CONTROL,
    ),
    linux(
        Engine::OnnxRuntime,
        "cpu",
        None,
        (ORT, ORT_TAG),
        (
            "ort-server-0.4.0-linux-x64.tar.gz",
            13038564,
            "2480ad34c130c5260fa9e80f22d70a5e309a00ce40e85a9f5a1ee85cf1972c27",
        ),
        ArchiveFormat::TarGz,
    ),
    arm64(linux(
        Engine::OnnxRuntime,
        "cpu",
        None,
        (ORT, ORT_TAG),
        (
            "ort-server-0.4.0-linux-arm64.tar.gz",
            11863258,
            "55a8bde25623109393f16a9eebd6fff257fc28a53f2b16edd52346dc0b20ad82",
        ),
        ArchiveFormat::TarGz,
    )),
    with_environment(
        linux(
            Engine::Vllm,
            "cuda",
            None,
            (UV, UV_TAG),
            (
                "uv-x86_64-unknown-linux-gnu.tar.gz",
                17316400,
                "f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9",
            ),
            ArchiveFormat::TarGz,
        ),
        &VLLM_CUDA,
    ),
    with_environment(
        linux(
            Engine::ExLlamaV3,
            "cuda",
            None,
            (UV, UV_TAG),
            (
                "uv-x86_64-unknown-linux-gnu.tar.gz",
                17316400,
                "f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9",
            ),
            ArchiveFormat::TarGz,
        ),
        &EXLLAMAV3_CUDA,
    ),
    with_environment(
        linux(
            Engine::Sglang,
            "cuda",
            None,
            (UV, UV_TAG),
            (
                "uv-x86_64-unknown-linux-gnu.tar.gz",
                17316400,
                "f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9",
            ),
            ArchiveFormat::TarGz,
        ),
        &SGLANG_CUDA,
    ),
    exllamav3_rocm!("gfx1150", &EXLLAMAV3_ROCM_GFX1150),
    exllamav3_rocm!("gfx1151", &EXLLAMAV3_ROCM_GFX1151),
    vllm_rocm!("gfx1150"),
    vllm_rocm!("gfx1151"),
    vllm_rocm!("gfx110X"),
    vllm_rocm!("gfx120X"),
];
