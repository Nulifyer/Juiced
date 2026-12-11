use super::{ArchiveFormat, Build, Engine, EngineInfo, THEROCK_GFX1150, linux, with_runtime};
use crate::config::Provider;

const WHISPER: &str = super::ENGINE_BUILDS;
const WHISPER_TAG: &str = "whisper.cpp-v1.9.6";
const SD: &str = super::ENGINE_BUILDS;
const SD_TAG: &str = "stable-diffusion.cpp-master-1203-da1c031";
const KOKOROS: &str = super::ENGINE_BUILDS;
const KOKOROS_TAG: &str = "kokoros-b21";
const PARAKEET: &str = super::ENGINE_BUILDS;
const PARAKEET_TAG: &str = "parakeet.cpp-v0.6.1";
const MOONSHINE: &str = super::ENGINE_BUILDS;
const MOONSHINE_TAG: &str = "moonshine-server-moonshine0.1.5";
const FUTO: &str = "Nulifyer/futo-transcribe";
const FUTO_TAG: &str = "2026.11.12-2763a3e277ce";
const ACESTEP: (&str, &str) = (super::ENGINE_BUILDS, "acestep.cpp-v0.1.2");
const THINKSOUND: (&str, &str) = (super::ENGINE_BUILDS, "thinksound.cpp-v0.1.2");
const TRELLIS: (&str, &str) = (super::ENGINE_BUILDS, "trellis.cpp-v0.8.1");
const OPENMOSS: (&str, &str) = (super::ENGINE_BUILDS, "openmoss-v0.3.0");
const THENOISE: (&str, &str) = (super::ENGINE_BUILDS, "thenoise-thenoise-0.20.0-rocm10.3.0");

macro_rules! whisper_rocm {
    ($target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::WhisperCpp,
            "rocm",
            Some($target),
            (WHISPER, WHISPER_TAG),
            (
                concat!("whisper-v1.9.6-linux-rocm-", $target, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}

macro_rules! sd_cuda {
    ($sm:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::StableDiffusionCpp,
            "cuda",
            Some($sm),
            (SD, SD_TAG),
            (
                concat!("sd-master-1203-da1c031-linux-cuda-", $sm, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}

macro_rules! sd_rocm {
    ($target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::StableDiffusionCpp,
            "rocm",
            Some($target),
            (SD, SD_TAG),
            (
                concat!("sd-master-1203-da1c031-linux-rocm-", $target, ".tar.gz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarGz,
        )
    };
}

/// The OpenMOSS CUDA release bundles a CPU backend compiled for AVX-512 (it dies with SIGILL
/// on AVX2-only CPUs such as Zen 2); its Vulkan build has no such requirement.
const CPU_REQUIREMENTS: &[(Engine, &str, &[&str])] = &[(Engine::OpenMoss, "cuda", &["avx512f"])];

/// Hosts whose CPU report is missing are not refused; detection reports that separately.
pub(super) fn cpu_supported(build: &Build, host: &crate::hardware::HostReport) -> bool {
    let Some(cpu) = host.devices.cpu.as_ref().filter(|cpu| !cpu.isa.is_empty()) else {
        return true;
    };
    CPU_REQUIREMENTS
        .iter()
        .filter(|(engine, backend, _)| *engine == build.engine && *backend == build.backend)
        .all(|(_, _, features)| features.iter().all(|feature| cpu.isa.contains(feature)))
}

pub(super) const ENGINES: &[EngineInfo] = &[
    EngineInfo {
        engine: Engine::WhisperCpp,
        name: "whisper.cpp",
        aliases: &["whispercpp", "whisper-cpp"],
        recipe: "whispercpp",
        provider: Provider::WhisperCpp,
        entrypoint: "whisper-server",
        accepts_experimental: false,
        licenses: &["MIT"],
        display: "whisper.cpp",
        purpose: "Speech to text",
        tasks: &["transcription"],
        formats: &["whisper GGML"],
        upstream: "https://github.com/ggml-org/whisper.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::StableDiffusionCpp,
        name: "sd.cpp",
        aliases: &[
            "sd-cpp",
            "sdcpp",
            "stable-diffusion.cpp",
            "stable-diffusion-cpp",
        ],
        recipe: "sd-cpp",
        provider: Provider::StableDiffusionCpp,
        entrypoint: "sd-server",
        accepts_experimental: false,
        licenses: &["MIT"],
        display: "sd.cpp",
        purpose: "Images",
        tasks: &["images"],
        formats: &["GGUF", "safetensors"],
        upstream: "https://github.com/leejet/stable-diffusion.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::Kokoros,
        name: "kokoros",
        aliases: &["kokoro"],
        recipe: "kokoro",
        provider: Provider::Kokoros,
        entrypoint: "koko",
        accepts_experimental: false,
        licenses: &["Apache-2.0", "GPL-3.0-or-later"],
        display: "Kokoro",
        purpose: "Text to speech",
        tasks: &["speech"],
        formats: &["ONNX"],
        upstream: "https://github.com/lucasjinreal/Kokoros",
        note: None,
    },
    EngineInfo {
        engine: Engine::Parakeet,
        name: "parakeet.cpp",
        aliases: &["parakeet", "parakeet-redux"],
        recipe: "parakeet",
        provider: Provider::Parakeet,
        entrypoint: "parakeet-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "Parakeet",
        purpose: "Speech to text",
        tasks: &["transcription"],
        formats: &["GGUF"],
        upstream: "https://github.com/mudler/parakeet.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::Moonshine,
        name: "moonshine",
        aliases: &["moonshine-voice"],
        recipe: "moonshine",
        provider: Provider::Moonshine,
        entrypoint: "moonshine-server",
        accepts_experimental: false,
        licenses: &["BSD-3-Clause", "MIT", "PSF-2.0"],
        display: "Moonshine",
        purpose: "Speech to text",
        tasks: &["transcription"],
        formats: &["ONNX folder"],
        upstream: "https://github.com/moonshine-ai/moonshine",
        note: None,
    },
    EngineInfo {
        engine: Engine::Asr4all,
        name: "futo-transcribe.cpp",
        aliases: &["futo-transcribe-cpp", "asr4all"],
        recipe: "asr4all",
        provider: Provider::Asr4all,
        entrypoint: "futo-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "FUTO transcribe",
        purpose: "Speech to text, English only",
        tasks: &["transcription"],
        formats: &["GGUF"],
        upstream: "https://gitlab.futo.org/keyboard/transcribe.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::AceStep,
        name: "acestep.cpp",
        aliases: &["acestep", "acestep-cpp", "ace-step"],
        recipe: "acestep",
        provider: Provider::AceStep,
        entrypoint: "ace-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "ACE-Step",
        purpose: "Music",
        tasks: &["music"],
        formats: &["GGUF folder"],
        upstream: "https://github.com/pwilkin/acestep.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::ThinkSound,
        name: "thinksound.cpp",
        aliases: &["thinksound", "thinksound-cpp"],
        recipe: "thinksound",
        provider: Provider::ThinkSound,
        entrypoint: "ts-server",
        accepts_experimental: true,
        // The repository declares no license.
        licenses: &["NOASSERTION"],
        display: "ThinkSound",
        purpose: "Sound effects",
        tasks: &["sound"],
        formats: &["GGUF folder"],
        upstream: "https://github.com/pwilkin/thinksound.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::Trellis,
        name: "trellis.cpp",
        aliases: &["trellis", "trellis-cpp"],
        recipe: "trellis",
        provider: Provider::Trellis,
        entrypoint: "trellis-server",
        accepts_experimental: true,
        licenses: &["MIT"],
        display: "TRELLIS",
        purpose: "Image to 3D mesh",
        tasks: &["3d"],
        formats: &["GGUF folder"],
        upstream: "https://github.com/pwilkin/trellis.cpp",
        note: None,
    },
    EngineInfo {
        engine: Engine::OpenMoss,
        name: "openmoss",
        aliases: &["openmoss-cpp", "moss-tts"],
        recipe: "openmoss",
        provider: Provider::OpenMoss,
        entrypoint: "moss-tts-server",
        accepts_experimental: true,
        licenses: &["Apache-2.0"],
        display: "OpenMOSS",
        purpose: "Text to speech and sound effects",
        tasks: &["speech", "sound"],
        formats: &["GGUF folder"],
        upstream: "https://github.com/pwilkin/openmoss",
        note: None,
    },
    EngineInfo {
        engine: Engine::TheNoise,
        name: "thenoise",
        aliases: &[],
        recipe: "thenoise",
        provider: Provider::TheNoise,
        entrypoint: "thenoise",
        accepts_experimental: false,
        licenses: &["Apache-2.0"],
        display: "TheNoise",
        purpose: "Images from split diffusion safetensors",
        tasks: &["images"],
        formats: &["safetensors folder"],
        upstream: "https://github.com/lemonade-sdk/thenoise",
        note: Some("The first image after loading is slow while PyTorch compiles kernels."),
    },
];

/// Digests are the `sha256:` values GitHub publishes for each release asset.
pub(super) const BUILDS: &[Build] = &[
    linux(
        Engine::WhisperCpp,
        "cpu",
        None,
        (WHISPER, WHISPER_TAG),
        (
            "whisper-v1.9.6-linux-cpu-x86_64.tar.gz",
            8263738,
            "6675032670f7d45de970b62f293f266ff9784d03364379556abaa53416c7b8ee",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::WhisperCpp,
        "vulkan",
        None,
        (WHISPER, WHISPER_TAG),
        (
            "whisper-v1.9.6-linux-vulkan-x86_64.tar.gz",
            18759039,
            "f822d430290c50de13af0a37fed90fc55d753cbf76b0fce05f15680f90796bee",
        ),
        ArchiveFormat::TarGz,
    ),
    whisper_rocm!(
        "gfx110X",
        291099959,
        "6665f98e07ccadc238e5561cb928eaa74bbde0f390c45f1eef8e2227305f25e7"
    ),
    whisper_rocm!(
        "gfx1150",
        165021721,
        "04f31ace90b5e381999e5dee5e73238dcc765d23b12f26e819254c0cf2c98f26"
    ),
    whisper_rocm!(
        "gfx1151",
        168687521,
        "68503fde7503ed9f0fdc81d969b647a47c39c98cb00513de74b3013c7f023b43"
    ),
    whisper_rocm!(
        "gfx120X",
        592779467,
        "7d974d20c4cb0a06bf2b2f7182a394ef035fd87f7e0117350377f1837dc93dcf"
    ),
    whisper_rocm!(
        "gfx103X",
        321192911,
        "2912bb02f5e2c2d918156437d0bd02430b0d57aa05ecf7cf63ad5b1caead0fd1"
    ),
    whisper_rocm!(
        "gfx908",
        168514110,
        "ce838aa96419147598b24d3b2632755a8cbb432aa89aad5460cb581385f9799a"
    ),
    whisper_rocm!(
        "gfx90a",
        283850639,
        "ede3a13c6cd14d9b770dbc93943e35be2c6c4304fca3eb29f0bee6763e7d7a34"
    ),
    linux(
        Engine::StableDiffusionCpp,
        "cpu",
        None,
        (SD, SD_TAG),
        (
            "sd-master-1203-da1c031-linux-cpu-x86_64.tar.gz",
            28574860,
            "3c478e9423beb02b2bc125ae9be0f8cfc831a8dacff2c799c41a75f6503ecc43",
        ),
        ArchiveFormat::TarGz,
    ),
    sd_rocm!(
        "gfx103X",
        342752081,
        "65d15d1b850ed0919a646a8f69dc88dd5c075a97ddfd2f50a52c354981a85064"
    ),
    sd_rocm!(
        "gfx110X",
        312534073,
        "6bd486684d0ad11feb12e77154bec0d77fe8d91a86b151042b8c49b299578af3"
    ),
    sd_rocm!(
        "gfx1150",
        185415113,
        "2f4ff6cf84d0105b57d4df1c848588cf838e7ad03983f871f863e18dee986772"
    ),
    sd_rocm!(
        "gfx1151",
        189065900,
        "9edea74241a506ae1cbfe82d733690958adc7e67a4add2210a8dfdc6632b41a2"
    ),
    sd_rocm!(
        "gfx120X",
        613668000,
        "cee244b363184801c067c39dd40636c779a67483ca578e66d51599a5386cb185"
    ),
    sd_rocm!(
        "gfx908",
        188798499,
        "d8feab887b0882e19d4cdc5fb71fb6ae8193057608add4a3102dccd36c8ace56"
    ),
    sd_rocm!(
        "gfx90a",
        304128498,
        "c83f2322c2b95d8ea99d4f7f573b5181f9c7120b2c8da74a84453e1b3eb00a30"
    ),
    linux(
        Engine::StableDiffusionCpp,
        "vulkan",
        None,
        (SD, SD_TAG),
        (
            "sd-master-1203-da1c031-linux-vulkan-x86_64.tar.gz",
            39187347,
            "86a1e70c347cb1aa21bebe6227bc2b3c66113a73be51b3d6ee3387611c1031a8",
        ),
        ArchiveFormat::TarGz,
    ),
    sd_cuda!(
        "sm_75",
        454946917,
        "3f66f9187f83bc24217c3b415c25b01e3f8f0fdbb10eef2023af3aa76e5631ea"
    ),
    sd_cuda!(
        "sm_80",
        454917905,
        "987e9dd3bb7ed9f135948617b6a6177d376d9c020ce63bcee1c83540748eb8ec"
    ),
    sd_cuda!(
        "sm_86",
        453727347,
        "8ba2f3dfaf38a48f85c216b08f994d919debac069aa8ac4677e9c6fed235f4b8"
    ),
    sd_cuda!(
        "sm_89",
        453996039,
        "d662a4eb17c6b3eb5d598fdd643b993d4c9328e0bfad737a21a02d6007f577e2"
    ),
    sd_cuda!(
        "sm_90",
        455411648,
        "4712e04f0da53d84e6520941e99a13eb9edc1dc75c423fdb2b178c0673138661"
    ),
    sd_cuda!(
        "sm_100",
        457926221,
        "66d53b8139780b4e742cc8925058dcf9f2f23c43dff9889b08db066ca5b15f7a"
    ),
    sd_cuda!(
        "sm_120",
        457617488,
        "0664b2c82b42e25e903d58574db90eef8a507131f5d35472ae77b1d4149ae58b"
    ),
    sd_cuda!(
        "sm_121",
        457578198,
        "af2e744c24f70bf000790c22872e04f2de112bab284161617a896a745aa43837"
    ),
    linux(
        Engine::Kokoros,
        "cpu",
        None,
        (KOKOROS, KOKOROS_TAG),
        (
            "kokoros-linux-x86_64.tar.gz",
            21310353,
            "7dc102345a7b6fd2ac58a4296101996521970857e634353f78bf1861fdc1c996",
        ),
        ArchiveFormat::TarGz,
    ),
    // v0.6.1 is five commits past the native image's da8bb4c4 (= v0.6.0, which has no
    // assets); none of them touch the server.
    linux(
        Engine::Parakeet,
        "cpu",
        None,
        (PARAKEET, PARAKEET_TAG),
        (
            "parakeet-v0.6.1-bin-linux-cpu-x64.tar.gz",
            2727511,
            "cce60d122ab72e1068cd0d164e54a21655a0b83f1b9c21befc20124f5a972c10",
        ),
        ArchiveFormat::TarGz,
    ),
    // FUTO publishes source only; Nulifyer/futo-transcribe builds each new commit.
    linux(
        Engine::Asr4all,
        "cpu",
        None,
        (FUTO, FUTO_TAG),
        (
            "futo-transcribe-2026.11.12-2763a3e277ce-linux-x86_64.tar.gz",
            2167801,
            "7fc8ecf774433f71f8534fe1369257f77f12e26dd92c7054d39a313b490e84e8",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::Moonshine,
        "cpu",
        None,
        (MOONSHINE, MOONSHINE_TAG),
        (
            "moonshine-server-moonshine0.1.5-linux-x64.tar.gz",
            63011055,
            "21d1657317cc81e4503cc6aaf44d75b627bdbf75cb847484fa8049c8d915d9d5",
        ),
        ArchiveFormat::TarGz,
    ),
    // The ACE-Step, ThinkSound and OpenMOSS ROCm archives target gfx1030, gfx1100, gfx1151
    // and gfx1201 against a TheRock nightly, so no pinned runtime matches them; AMD hosts run
    // their Vulkan builds. TRELLIS also targets gfx1150 and links the pinned TheRock without
    // shipping it, as the native installer's shared SDK did.
    linux(
        Engine::AceStep,
        "cuda",
        None,
        ACESTEP,
        (
            "acestep-cuda-linux-x64.tar.gz",
            633239878,
            "2f06f56d5fb0ab1a5eaa59f02133d5b9f83205cb4d36db11cc66fa2367c2d33d",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::AceStep,
        "vulkan",
        None,
        ACESTEP,
        (
            "acestep-vulkan-linux-x64.tar.gz",
            14530999,
            "fc9c4e4b6c9a31cf4844d1e05ee56bd68655fb3f70b8fe65049a5926a09672ff",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::ThinkSound,
        "cuda",
        None,
        THINKSOUND,
        (
            "thinksound-cuda-linux-x64.tar.gz",
            648136275,
            "ac3875c6bba8cf0753708e749bdb606006ac6e001f7d78649ede78c5e96bd36a",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::ThinkSound,
        "vulkan",
        None,
        THINKSOUND,
        (
            "thinksound-vulkan-linux-x64.tar.gz",
            23779860,
            "913cb141ff0bcde488474fbba9e911437e2cbf58dd12a0a41251dbe4fa69e61f",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::Trellis,
        "cuda",
        None,
        TRELLIS,
        (
            "trellis-cuda-linux-x64.tar.gz",
            715328705,
            "5257d222a7a4becb9a125aa80b24328f91da22987777d86b312bad4ab237edae",
        ),
        ArchiveFormat::TarGz,
    ),
    with_runtime(
        linux(
            Engine::Trellis,
            "rocm",
            Some("gfx1150"),
            TRELLIS,
            (
                "trellis-rocm-linux-x64.tar.gz",
                194792838,
                "128ec2abd7364186ca9b079855f3f4564d7589cef88ee0f62c380c644b4be884",
            ),
            ArchiveFormat::TarGz,
        ),
        &THEROCK_GFX1150,
    ),
    linux(
        Engine::Trellis,
        "vulkan",
        None,
        TRELLIS,
        (
            "trellis-vulkan-linux-x64.tar.gz",
            16128213,
            "8c2ed7f76ab9f09d3e24dae82b1a52a75d308e853bdfd289e26d57b1f422f33b",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::OpenMoss,
        "cuda",
        None,
        OPENMOSS,
        (
            "moss-tts-cuda-linux-x64.tar.gz",
            650053528,
            "3a7a61852bd9fe16a14f262ff99e055739e7bc52c2727749d05f0b4664facb37",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::OpenMoss,
        "vulkan",
        None,
        OPENMOSS,
        (
            "moss-tts-vulkan-linux-x64.tar.gz",
            17810759,
            "1288a22295451d0e5d8bd707ef79ea324e1c7b5f1cd9bfbdab2167a388fe3af7",
        ),
        ArchiveFormat::TarGz,
    ),
    // TheNoise bundles its Python, PyTorch and ROCm runtime per GPU target. The gfx103X,
    // gfx110X and gfx120X bundles are split into parts, which the installer does not join.
    linux(
        Engine::TheNoise,
        "rocm",
        Some("gfx1150"),
        THENOISE,
        (
            "thenoise-0.20.0-rocm10.3.0-gfx1150-x64.tar.gz",
            1761356558,
            "75bd0a39f3146829963ef63eaf678b62b42a2c5356ef01d0782f47abc304ec0e",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::TheNoise,
        "rocm",
        Some("gfx1151"),
        THENOISE,
        (
            "thenoise-0.20.0-rocm10.3.0-gfx1151-x64.tar.gz",
            1784044413,
            "3492e7342d2e97723a76296ff23072865b347657caf14e12e3440130df66ed48",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::TheNoise,
        "rocm",
        Some("gfx1152"),
        THENOISE,
        (
            "thenoise-0.20.0-rocm10.3.0-gfx1152-x64.tar.gz",
            1759127119,
            "04284e41b93f58646675ed4a42c509d35f92e74599c899661bd06529e9869eb5",
        ),
        ArchiveFormat::TarGz,
    ),
];
