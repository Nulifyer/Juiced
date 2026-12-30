use super::{
    ArchiveFormat, Build, Engine, EngineInfo, Environment, EnvironmentSource, Runtime, RuntimeHost,
    SourceTree, SupportRow, arm64, linux, with_environment, with_runtime,
};
use crate::config::Provider;

const LLAMA: &str = super::ENGINE_BUILDS;
const LLAMA_TAG: &str = "llama.cpp-b13815";
const FLM: &str = super::ENGINE_BUILDS;
const FLM_TAG: &str = "fastflowlm-v1.0.18";
const HRX: &str = super::ENGINE_BUILDS;
const HRX_TAG: &str = "llama-hrx-hrx-b148";
const DS4: &str = super::ENGINE_BUILDS;
const DS4_TAG: &str = "ds4-b0012";
const ORT: &str = super::ENGINE_BUILDS;
const ORT_TAG: &str = "ort-server-0.4.0";
const MISTRALRS: &str = super::ENGINE_BUILDS;
const MISTRALRS_TAG: &str = "mistral.rs-v0.9.5";
const STRATA: &str = super::ENGINE_BUILDS;
const STRATA_TAG: &str = "strata-v0.2.45";
/// Strata's Control bundle: its own CPython, the HTTP server that drives the engine over
/// stdin and stdout, and the tokenizer tool. Only what serving needs is kept.
static STRATA_CONTROL: Runtime = Runtime {
    name: "strata-control",
    host: RuntimeHost::Github,
    version: "0.1.97",
    gpu_target: "any",
    path: "Nulifyer/engine-builds/releases/download/strata-v0.2.45",
    asset: "strata-control-0.1.97-linux-x86_64.tar.gz",
    archive_bytes: 97380995,
    sha256: "1d7a1268dcecb5e429fdf8ff60f84880e22624a0a5afdb222dee8a56fc4ad836",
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
const IK: &str = super::ENGINE_BUILDS;
const IK_TAG: &str = "ik_llama.cpp-b5604";
const UV: &str = "astral-sh/uv";
const UV_TAG: &str = "0.13.13";

const GIB: u64 = 1024 * 1024 * 1024;

/// vLLM with PyTorch 2.14 for CUDA 13.0 (sm_75 through sm_121), installed by uv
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
    },
    installed_bytes: 12 * GIB,
    release: Some("0.34.0"),
};

/// SGLang with PyTorch 2.14 for CUDA 13.0. Its kernels compile at first start with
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
    },
    installed_bytes: 12 * GIB,
    release: Some("1.0.0"),
};

/// KTransformers' fork of SGLang with PyTorch 2.9 for CUDA 12.8. Its `torchao` pin is on PyPI
/// but not on PyTorch's own index, and PyPI's PyTorch 2.9 wheels are the CUDA 12.8 ones.
static KTRANSFORMERS_CUDA: Environment = Environment {
    version: "ktransformers 0.7.3 (CUDA 12.8)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "cu128",
        lock: include_str!("locks/ktransformers-0.7.3-cu128.txt"),
        lock_sha256: "be615eb44dfa8fc1c7f0569b742ecc48ac3948b8f23382f36194a0a38ea63012",
        source: None,
        indexes: &["https://pypi.org/simple"],
    },
    installed_bytes: 12 * GIB,
    release: Some("0.7.3"),
};

/// TabbyAPI publishes no releases, so its source comes from GitHub's archive of one commit.
static TABBYAPI: SourceTree = SourceTree {
    repository: "theroyallab/tabbyAPI",
    commit: "5a9afb1620734c22aeb46af86cdd6642ea7fa970",
    bytes: 864623,
    sha256: "ccae24e844a0c00164ad0c85963041aa2a9fe8f5cc3fa576ab619b61a27f5051",
    directory: "tabbyapi",
};

/// ExLlamaV3 with PyTorch 2.11 for CUDA 13.0, served by TabbyAPI.
static EXLLAMAV3_CUDA: Environment = Environment {
    version: "exllamav3 1.7.0 + TabbyAPI 5a9afb16 (CUDA 13.0)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "cu130",
        lock: include_str!("locks/exllamav3-1.7.0-cu130.txt"),
        lock_sha256: "b38da90797408bf2f40b1d6ea67fda25a156b5632adb3ff4983a25dd38c07d1f",
        source: Some(&TABBYAPI),
        indexes: &[],
    },
    installed_bytes: 10 * GIB,
    release: Some("v1.7.0"),
};

/// AMD publishes PyTorch for ROCm, with one device package per GPU target, on its own indexes.
const AMD_INDEXES: &[&str] = &[
    "https://stable.repo.amd.com/rocm/pytorch/whl-next/",
    "https://stable.repo.amd.com/rocm/core/whl-next/",
    "https://pypi.org/simple",
];

/// ExLlamaV3 with PyTorch 2.13 for ROCm 10.0, served by TabbyAPI.
static EXLLAMAV3_ROCM_GFX1150: Environment = Environment {
    version: "exllamav3 1.7.0 + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1150)",
    source: EnvironmentSource::Uv {
        python: "3.12.16",
        torch_backend: "rocm10.0",
        lock: include_str!("locks/exllamav3-1.7.0-rocm10.0-gfx1150.txt"),
        lock_sha256: "c7608f491808436782f68679639778b5900263dab4f9452095fab86f857ce177",
        source: Some(&TABBYAPI),
        indexes: AMD_INDEXES,
    },
    installed_bytes: 7 * GIB,
    release: Some("v1.7.0"),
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
    },
    installed_bytes: 7 * GIB,
    release: Some("v1.7.0"),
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
    release: None,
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
                concat!("llama-b13815-linux-cuda-", $sm, ".tar.gz"),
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
    ($target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::IkLlamaCpp,
            "cuda",
            Some($target),
            (IK, IK_TAG),
            (
                concat!("ik-llama-b5604-linux-cuda-", $target, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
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
                concat!("llama-b13815-linux-rocm-", $target, ".tar.gz"),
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
        purpose: "Chat, embeddings and rerank from GGUF files, with image input when the model has a projector",
        tasks: &["chat", "embeddings", "rerank"],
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
        note: Some("No AMD GPU build is published; AMD hosts run the CPU build."),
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
        engine: Engine::KTransformers,
        name: "ktransformers",
        aliases: &["kt", "kt-kernel"],
        recipe: "ktransformers",
        provider: Provider::KTransformers,
        entrypoint: "python3",
        accepts_experimental: true,
        licenses: &["Apache-2.0", "BSD-3-Clause", "MIT", "PSF-2.0"],
        display: "KTransformers",
        purpose: "Chat from large mixture-of-experts checkpoints with experts computed on the CPU, on NVIDIA GPUs",
        tasks: &["chat"],
        formats: &["safetensors folder"],
        upstream: "https://github.com/kvcache-ai/ktransformers",
        note: Some(
            "Needs as much RAM as the model is large and a CPU with AVX2; AVX-512 is faster. Installs as a Python environment of about 12 GB. Runs Qwen3 MoE, Qwen3-Next, Qwen3.5 MoE, GLM-4.7, GLM-5.3-Flash, MiniMax-M2 and DeepSeek V3 checkpoints in BF16, FP8 or GPTQ 4-bit.",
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
        recipe: "ktransformers",
        backend: "cuda",
        tier: "experimental",
        format: "python",
        os: &["linux"],
        device_declaration: "nvidia_gpu (sm_86, sm_89, sm_120)",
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
            "llama-b13815-bin-ubuntu-x64.tar.gz",
            24880840,
            "db354ecef7315d0533835cd1c39cbd8ae2fece6976b3e6af6a8f0871075920ec",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::LlamaCpp,
        "vulkan",
        None,
        (LLAMA, LLAMA_TAG),
        (
            "llama-b13815-bin-ubuntu-vulkan-x64.tar.gz",
            33069179,
            "715a5c621501890590ccc23770e27d3538c2d058800d3d6482eb9d7d74c041a4",
        ),
        ArchiveFormat::TarGz,
    ),
    cuda!(
        "sm_75",
        448043677,
        "016e16adc13958cf5543f22a61c4f6c1bb4f7882a2942704b77dfa630e101533"
    ),
    cuda!(
        "sm_80",
        447658942,
        "0e8e502cbf14f01e463a2a4df34635a76e8fca093344d0aacbedb2b14bcbf976"
    ),
    cuda!(
        "sm_86",
        446466950,
        "34b99e5780321d70e122dcd25df7dae35aaa3095fe051ce07b0bd1e0077c6dd8"
    ),
    cuda!(
        "sm_89",
        446626299,
        "4735aeef930be929ed16b02ddf93bd2113737e7a17a1b93a8b35cfb12d0c6510"
    ),
    cuda!(
        "sm_90",
        448404996,
        "9c432905bcc4a51acb6de2e10c3458fd1495c54e3a47aeb12b35296a605b9df0"
    ),
    cuda!(
        "sm_100",
        450176624,
        "5e18dda1cc70882cde707286cb21a44640505dcc23b78b94900fd1fdfc043c64"
    ),
    cuda!(
        "sm_120",
        450304041,
        "e3d4e8ce108c1ffb2f2a04e638ce4449774568bd126bb682ea22e2077552beaa"
    ),
    cuda!(
        "sm_121",
        450444818,
        "2e88786aa453935cc14fc2fadca6e4c75b0895feff1d3910eb4964ecfe21b6be"
    ),
    rocm!(
        "gfx103X",
        360103355,
        "dda97e3581f8ca89b8652787dd1c9e20b03d59206737904065734ef3099e48ef"
    ),
    rocm!(
        "gfx110X",
        326724808,
        "777b5cd300fa679b7f67374f0f9e6f9a5e6a97b3cdae7e00238f3f33de29fc11"
    ),
    rocm!(
        "gfx1150",
        185242751,
        "b8d429a2edd08841da40206fdb69cf046a3e3bba98cbd5950e46733705092a8e"
    ),
    rocm!(
        "gfx1151",
        188851507,
        "bf82a863a8baa9e99c893c966225e464dc49758811695d5502514c7b298d951f"
    ),
    rocm!(
        "gfx120X",
        623053240,
        "b91acb6822754cc4fe86c7d9496a2b66382a86533b1e29ba1369831d3adc54bc"
    ),
    rocm!(
        "gfx908",
        185793203,
        "1964efc0dbdc3db7961b7f4f0d7a309122ab8a6b7a92bd69ac47b67b24d6c4b4"
    ),
    rocm!(
        "gfx90a",
        301164014,
        "c3f83dfd1fcd8cc938e4681c17869cb7eab41ba75da54ac99842dea74d944b24"
    ),
    linux(
        Engine::FastFlowLm,
        "npu",
        None,
        (FLM, FLM_TAG),
        (
            "fastflowlm_1.0.18_linux.tar.gz",
            89492642,
            "f6a43f6047a003065cf258d9aa8b6a2daedfdf941dfa1fe0e95ee33a5e5468c8",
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
    linux(
        Engine::IkLlamaCpp,
        "cpu",
        None,
        (IK, IK_TAG),
        (
            "ik-llama-b5604-linux-cpu-avx2.tar.gz",
            17717366,
            "b20b3b97ed463ba8f56978827d7b0df8bdb5c80bcdd21a01231d32f4ce149621",
        ),
        ArchiveFormat::TarGz,
    ),
    ik_cuda!(
        "sm_75",
        729070511,
        "22864cafd34d7475fdb009bf1f801c3175d58d803a1533ad56f619d88c3735c3"
    ),
    ik_cuda!(
        "sm_80",
        724341568,
        "68b4fec044ebdb5278119f600442748582c4fa708ecee9b2c1718ab084739b51"
    ),
    ik_cuda!(
        "sm_86",
        709951373,
        "22763851bf471480151188bc73743d5b094f5a001a3ed11a76131c13b46a0edc"
    ),
    ik_cuda!(
        "sm_89",
        709512457,
        "c9aa39a6175176e50848e4760a3752bccd0916625ee2ada169abe05cba9d81dd"
    ),
    ik_cuda!(
        "sm_90",
        723111209,
        "522531be0ba98a812dce9699e3c5a641015c3c6d038c964f9d4ff6335e45c319"
    ),
    ik_cuda!(
        "sm_100",
        759864199,
        "0311d2abf99a8ca0c22575cf6117d8ff30b0d4f6ff70a629173015dee78e4b54"
    ),
    ik_cuda!(
        "sm_120",
        754354615,
        "070460518b99de808c2ed36caa1fa37319d4f0f65f79c74f9ade7b30d9e8a85a"
    ),
    ik_cuda!(
        "sm_121",
        754351056,
        "4a96cc84cbc45ec1fe21760ca0b7568ce0c09d48394b889fb189981772ac1b3e"
    ),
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
            (STRATA, STRATA_TAG),
            (
                "strata-engine-0.1.97-linux-x86_64-cuda-cuda13.tar.gz",
                814583192,
                "691f44f108405abf2a4bfeec713cb62475ba2f7abbc8d8a4c4ddabcacb98bdc7",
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
    with_environment(
        linux(
            Engine::KTransformers,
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
        &KTRANSFORMERS_CUDA,
    ),
    exllamav3_rocm!("gfx1150", &EXLLAMAV3_ROCM_GFX1150),
    exllamav3_rocm!("gfx1151", &EXLLAMAV3_ROCM_GFX1151),
    vllm_rocm!("gfx1150"),
    vllm_rocm!("gfx1151"),
    vllm_rocm!("gfx110X"),
    vllm_rocm!("gfx120X"),
];
