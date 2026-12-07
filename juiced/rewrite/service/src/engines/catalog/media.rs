use super::{ArchiveFormat, Build, Engine, EngineInfo, THEROCK_GFX1150, linux, with_runtime};
use crate::config::Provider;

const WHISPER: &str = "lemonade-sdk/whisper.cpp-rocm";
const WHISPER_TAG: &str = "v1.8.4";
const SD: &str = "lemonade-sdk/stable-diffusion.cpp";
const SD_TAG: &str = "master-1202-711e3f3";
const KOKOROS: &str = "lemonade-sdk/Kokoros";
const KOKOROS_TAG: &str = "b21";
const PARAKEET: &str = "mudler/parakeet.cpp";
const PARAKEET_TAG: &str = "v0.6.1";
const MOONSHINE: &str = "lemonade-sdk/moonshine-server-rocm";
const MOONSHINE_TAG: &str = "moonshine0.1.5";
const FUTO: &str = "Nulifyer/futo-transcribe";
const FUTO_TAG: &str = "2026.11.12-2763a3e277ce";
const ACESTEP: (&str, &str) = ("pwilkin/acestep.cpp", "v0.1.2");
const THINKSOUND: (&str, &str) = ("pwilkin/thinksound.cpp", "v0.1.2");
const TRELLIS: (&str, &str) = ("pwilkin/trellis.cpp", "v0.8.1");
const OPENMOSS: (&str, &str) = ("pwilkin/openmoss", "v0.3.0");
const THENOISE: (&str, &str) = ("lemonade-sdk/thenoise", "thenoise-0.18.0-rocm10.1.0");

macro_rules! whisper_rocm {
    ($target:literal, $bytes:literal, $sha:literal) => {
        linux(
            Engine::WhisperCpp,
            "rocm",
            Some($target),
            (WHISPER, WHISPER_TAG),
            (
                concat!("whisper-v1.8.4-linux-rocm-", $target, ".tar.gz"),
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
                concat!("sd-master-711e3f3-ubuntu-cuda-", $sm, "-x64.tar.xz"),
                $bytes,
                $sha,
            ),
            ArchiveFormat::TarXz,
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
            "whisper-v1.8.4-linux-cpu-x86_64.tar.gz",
            4365860,
            "88df3f571d58871cd3f43e4a028df5dfe1463b24f8fd7df5dc4b7a2fb068ea0d",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::WhisperCpp,
        "vulkan",
        None,
        (WHISPER, WHISPER_TAG),
        (
            "whisper-v1.8.4-linux-vulkan-x86_64.tar.gz",
            43770408,
            "55d0bdf9be7092ed8148b27d26353f5755446381eb9e1e5b6b00d5c761d813b1",
        ),
        ArchiveFormat::TarGz,
    ),
    whisper_rocm!(
        "gfx110X",
        242211592,
        "16a57d2a735ef795e91764b7531f68ce3b9a2cd83d83fbe0bf33a72d842627ef"
    ),
    whisper_rocm!(
        "gfx1150",
        163015148,
        "6fc0c151031bcbcf41469a531d585da8c63a6e782c33276404131f73da67a13a"
    ),
    whisper_rocm!(
        "gfx1151",
        165015634,
        "efe7690aa11557309df727b9a4663c1e5e9910f26f6755b9226fcdaa92657e74"
    ),
    whisper_rocm!(
        "gfx120X",
        551429010,
        "9d136701ceff188a6727ec7e80b005d77a464e1bc7dc4c2ea2815bebe3788290"
    ),
    linux(
        Engine::StableDiffusionCpp,
        "cpu",
        None,
        (SD, SD_TAG),
        (
            "sd-master-711e3f3-bin-Linux-Ubuntu-24.04-x86_64.zip",
            30465042,
            "b11b76777b8a0d8ec1655a35e14b824eb7d0edc3cee66972374a26759924cb4b",
        ),
        ArchiveFormat::Zip,
    ),
    with_runtime(
        linux(
            Engine::StableDiffusionCpp,
            "rocm",
            Some("gfx1150"),
            (SD, SD_TAG),
            (
                "sd-master-711e3f3-bin-Linux-Ubuntu-24.04-x86_64-rocm-10.1.0.zip",
                306864969,
                "a68d77dc7540957e962147ed9de50317a4e5ceb27b5f6a333c97de7cafe9c816",
            ),
            ArchiveFormat::Zip,
        ),
        &THEROCK_GFX1150,
    ),
    linux(
        Engine::StableDiffusionCpp,
        "vulkan",
        None,
        (SD, SD_TAG),
        (
            "sd-master-711e3f3-bin-Linux-Ubuntu-24.04-x86_64-vulkan.zip",
            41082115,
            "e461cf8d122ed01b00602ba1458fff69ec10d816d1283838201f6ed150970faf",
        ),
        ArchiveFormat::Zip,
    ),
    sd_cuda!(
        "sm_75",
        592350596,
        "439802c972d4e80e8b0c9e6211547dd63af6060ef742a6f843654eb94d25b518"
    ),
    sd_cuda!(
        "sm_80",
        591852412,
        "ef869d2a13d9f53aa3812cffc0c0060ea66989f022fdf587fff9fb8f3ef27b07"
    ),
    sd_cuda!(
        "sm_86",
        590796168,
        "9bf5d627b597542d57268519d402c3e372d5b466bb8be0282ecb02e3b614854d"
    ),
    sd_cuda!(
        "sm_89",
        590510392,
        "293abe86b826b2e30fa69baa62b874893648089c170e15f4d2b3ae704ad0ae68"
    ),
    sd_cuda!(
        "sm_90",
        591845852,
        "c79fd606d33b5b8428df963bee69f3898ba505299ad37e2ead492f552bbfcf8f"
    ),
    sd_cuda!(
        "sm_100",
        592850608,
        "3f094cd1b257f64e9026dd9cab236414da2c55cd24d8a8abbe85da6e94b6fb03"
    ),
    sd_cuda!(
        "sm_120",
        593382052,
        "8a752e1b016e593d25923839e44b2f8698224cb9cbdb0235f303be4fdfc5630e"
    ),
    sd_cuda!(
        "sm_121",
        593472116,
        "bdf840665cce566a9a96a2fdd7d173f016098d8ecf2df0ef57f4e6536e8cc38f"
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
            "thenoise-0.18.0-rocm10.1.0-gfx1150-x64.tar.gz",
            1839322901,
            "0e1747a91155d467f075ab97852c34012424ba47de1ac40f4034b2488b39e1f5",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::TheNoise,
        "rocm",
        Some("gfx1151"),
        THENOISE,
        (
            "thenoise-0.18.0-rocm10.1.0-gfx1151-x64.tar.gz",
            1861830718,
            "fc2896d622f89174a931996765a39a222678c4705fb6d0a73f00e0616fb2963f",
        ),
        ArchiveFormat::TarGz,
    ),
    linux(
        Engine::TheNoise,
        "rocm",
        Some("gfx1152"),
        THENOISE,
        (
            "thenoise-0.18.0-rocm10.1.0-gfx1152-x64.tar.gz",
            1839196453,
            "02f1e1808c287e152ba37f809679419d700d5d1baf0755c5f09a09df08f70a5e",
        ),
        ArchiveFormat::TarGz,
    ),
];
