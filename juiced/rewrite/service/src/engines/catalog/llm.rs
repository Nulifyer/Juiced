use super::{
    ArchiveFormat, Build, Engine, EngineInfo, Environment, EnvironmentSource, Image, Layer,
    PythonRelease, PythonUpstream, Runtime, RuntimeHost, SourceTree, SupportRow, arm64, image,
    linux, with_environment, with_runtime,
};
use crate::config::Provider;

const LLAMA: &str = super::ENGINE_BUILDS;
const LLAMA_TAG: &str = "llama.cpp-b13729";
const FLM: &str = super::ENGINE_BUILDS;
const FLM_TAG: &str = "fastflowlm-v1.0.15";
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
                concat!("llama-b13729-linux-cuda-", $sm, ".tar.gz"),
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
                concat!("llama-b13729-linux-rocm-", $target, ".tar.gz"),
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
            "llama-b13729-bin-ubuntu-x64.tar.gz",
            24831894,
            "13beb4f4e63e957da0488131eaf19358097f2870ecb690e42eac845575c65d9e",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::LlamaCpp,
        "vulkan",
        None,
        (LLAMA, LLAMA_TAG),
        (
            "llama-b13729-bin-ubuntu-vulkan-x64.tar.gz",
            29531390,
            "5d42555c3cb8ca9094cde56b158dd30bad2e4f192a163d0b479c6bb621465817",
        ),
        ArchiveFormat::TarGz,
    ),
    cuda!(
        "sm_75",
        447839561,
        "2f1c2fbdcf6e519032d52ff6f7c2e00fd8ad7be0afffb2e33172fac020628d6e"
    ),
    cuda!(
        "sm_80",
        447454341,
        "053361cfebc09ee5dbed6bb7649dddc176ab9fbafa31e019559ce59c98e76fba"
    ),
    cuda!(
        "sm_86",
        446258164,
        "ae2899b70a0050d3df9171f5e6a5ab1892cdf2247c6fbd1325794a2316d36886"
    ),
    cuda!(
        "sm_89",
        446454200,
        "236995db1d698ff7b701c5f0194d83ee0207f69bbb4439f07ebb15ef3b3084e5"
    ),
    cuda!(
        "sm_90",
        448203017,
        "798a565994a14b8cfc322ff4f6aac66c27e0472ca618cd64b72f90bbc71cd94b"
    ),
    cuda!(
        "sm_100",
        449952713,
        "1ce6eaf25d49a1ad5ce1f3ec64ed2a39e93e604a9d2ab8fd7df945a0cca2385b"
    ),
    cuda!(
        "sm_120",
        449892994,
        "00c1a6fbec260e91ed5ec48715ac60c4a2c3f43cb71bba9c03033bff10fce590"
    ),
    cuda!(
        "sm_121",
        449976936,
        "baa5c31b7663a9b87984df37cd45eeb94785303feecb4cf0b0d53b757bfe9a8d"
    ),
    rocm!(
        "gfx103X",
        360164503,
        "8e678f3c5bc7b04b5f5ead0133970a4232d5d9b5e98e35b53c501d15a24882d1"
    ),
    rocm!(
        "gfx110X",
        326681600,
        "4c1cb97f76cc85b349759c944290c20680eca71e4a0fe66019d1692d80b41967"
    ),
    rocm!(
        "gfx1150",
        185203284,
        "16b355438f69ea3084a503c3649f59191a90b919ef9833cfb7d88374c33b70ca"
    ),
    rocm!(
        "gfx1151",
        188816624,
        "85068bff54923e45acfc0eaf1a455891f2895b00ff37e53fbd12209e46cdff41"
    ),
    rocm!(
        "gfx120X",
        622843294,
        "b5ccc232de99eeadb00fd7cbe536979d70b8336f237b8ccc2547c6ae7679229f"
    ),
    rocm!(
        "gfx908",
        185765896,
        "1f164ee88074f22f23eab9ebea8fac0aaf64e8f850b3941eab09fb61f310b606"
    ),
    rocm!(
        "gfx90a",
        301138164,
        "f31b6623eee436609bc957e52e617f41e255102ce8e12d78fbed8c1a672e392a"
    ),
    linux(
        Engine::FastFlowLm,
        "npu",
        None,
        (FLM, FLM_TAG),
        (
            "fastflowlm_1.0.15_linux.tar.gz",
            56884274,
            "681d44c17b9f82ce086e5c85fab00bb6f0c8bc6bcd0dec29e8b040db92bcf6bb",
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
