use crate::hardware::{GpuVendor, HostReport, NpuVendor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

mod llm;
mod media;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveFormat {
    TarGz,
    TarXz,
    Zip,
}

/// Engine metadata lives in `catalog/llm.rs` (text engines) and `catalog/media.rs` (audio,
/// image and 3D engines) as `EngineInfo` rows; each variant has exactly one row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Engine {
    LlamaCpp,
    IkLlamaCpp,
    FastFlowLm,
    Vllm,
    Ds4,
    MistralRs,
    ExLlamaV3,
    Sglang,
    Strata,
    OnnxRuntime,
    // Media engines (catalog/media.rs).
    WhisperCpp,
    StableDiffusionCpp,
    Kokoros,
    Parakeet,
    Moonshine,
    Asr4all,
    AceStep,
    ThinkSound,
    Trellis,
    OpenMoss,
    TheNoise,
}

#[derive(Debug)]
pub struct EngineInfo {
    pub engine: Engine,
    /// The public engine name, used in API bodies and package provenance.
    pub name: &'static str,
    /// Other spellings `Engine::parse` accepts, including the runtime implementation id.
    pub aliases: &'static [&'static str],
    /// The native recipe whose support rows describe this engine's backends.
    pub recipe: &'static str,
    pub provider: crate::config::Provider,
    pub entrypoint: &'static str,
    /// The model format alone selects the engine and its only native support row is
    /// experimental, so no core backend exists that automatic selection could prefer.
    pub accepts_experimental: bool,
    pub licenses: &'static [&'static str],
    /// How the console and the operator assistant name the engine.
    pub display: &'static str,
    pub purpose: &'static str,
    /// The tasks it serves, in the console's task vocabulary.
    pub tasks: &'static [&'static str],
    /// The model formats it loads, as people know them.
    pub formats: &'static [&'static str],
    pub upstream: &'static str,
    /// Something an operator should know before installing or loading it.
    pub note: Option<&'static str>,
}

impl Engine {
    pub fn all() -> impl Iterator<Item = Self> {
        llm::ENGINES
            .iter()
            .chain(media::ENGINES)
            .map(|info| info.engine)
    }
    pub fn info(self) -> &'static EngineInfo {
        llm::ENGINES
            .iter()
            .chain(media::ENGINES)
            .find(|info| info.engine == self)
            .expect("every engine has a catalog row")
    }
    pub fn parse(value: &str) -> Option<Self> {
        llm::ENGINES
            .iter()
            .chain(media::ENGINES)
            .find(|info| info.name == value || info.aliases.contains(&value))
            .map(|info| info.engine)
    }
    pub fn name(self) -> &'static str {
        self.info().name
    }
    pub fn recipe(self) -> &'static str {
        self.info().recipe
    }
    pub fn provider(self) -> crate::config::Provider {
        self.info().provider
    }
    pub fn entrypoint(self) -> &'static str {
        self.info().entrypoint
    }
    pub fn accepts_experimental(self) -> bool {
        self.info().accepts_experimental
    }
    /// An engine an operator may pick instead of `engine` for the same model files. The
    /// automatic choice stays with the other engine.
    pub fn alternative_to(self) -> Option<Self> {
        match self {
            Self::MistralRs | Self::IkLlamaCpp | Self::Strata => Some(Self::LlamaCpp),
            Self::Sglang => Some(Self::Vllm),
            _ => None,
        }
    }
    /// The only GGUF architectures the engine runs, when it does not run every one.
    pub fn architectures(self) -> Option<&'static [&'static str]> {
        match self {
            Self::Strata => Some(&[super::models::STRATA_ARCHITECTURE]),
            _ => None,
        }
    }
    /// What the console shows for the engine, so it needs no table of its own.
    pub fn descriptor(self) -> serde_json::Value {
        let info = self.info();
        let environment = builds().any(|build| build.engine == self && build.environment.is_some());
        let mut backends: Vec<&str> = Vec::new();
        for build in builds().filter(|build| build.engine == self) {
            if !backends.contains(&build.backend) {
                backends.push(build.backend);
            }
        }
        serde_json::json!({
            "engine": info.name, "display": info.display, "purpose": info.purpose,
            "tasks": info.tasks, "formats": info.formats, "upstream": info.upstream,
            "note": info.note, "licenses": info.licenses, "recipe": info.recipe,
            "kind": if environment { "environment" } else { "binary" },
            "backends": backends,
            "alternative_to": self.alternative_to().map(Self::name),
            "architectures": self.architectures(),
        })
    }
}

impl Serialize for Engine {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Engine {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::parse(&name)
            .filter(|engine| engine.name() == name)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown engine {name}")))
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Build {
    pub engine: Engine,
    pub backend: &'static str,
    pub os: &'static str,
    pub architecture: &'static str,
    pub gpu_target: Option<&'static str>,
    pub repository: &'static str,
    pub tag: &'static str,
    pub asset: &'static str,
    pub archive_bytes: u64,
    pub sha256: Option<&'static str>,
    pub format: ArchiveFormat,
    pub runtime: Option<&'static Runtime>,
    /// A Python engine installs as an environment rather than a runtime package.
    pub environment: Option<&'static Environment>,
    /// The engine is published as a container image; `tag` is the image tag and `sha256` its
    /// linux/amd64 manifest digest.
    pub image: Option<&'static Image>,
}

/// Layers of a container image that together hold an engine. Each layer is a `.tar.gz`
/// blob named by its SHA-256, so its digest verifies the download.
#[derive(Debug, Serialize)]
pub struct Image {
    pub registry: &'static str,
    pub repository: &'static str,
    /// Layers in the manifest. A newer tag with another count has a different layout.
    pub layer_count: usize,
    pub layers: &'static [Layer],
}

#[derive(Debug, Serialize)]
pub struct Layer {
    /// Index in the manifest's layer list.
    pub position: usize,
    pub sha256: &'static str,
    pub bytes: u64,
    /// Kept paths: a member with a `/` is a path prefix, otherwise a file name prefix.
    #[serde(skip)]
    pub members: &'static [&'static str],
}

impl Image {
    pub fn blob_url(&self, base: &str, sha256: &str) -> String {
        format!(
            "{}/v2/{}/blobs/sha256:{sha256}",
            base.trim_end_matches('/'),
            self.repository
        )
    }
    /// The image's name with its registry, as people pull it.
    pub fn reference(&self, tag: &str) -> String {
        format!("{}/{}:{tag}", self.registry, self.repository)
    }
}

impl Layer {
    pub fn keeps(&self, path: &std::path::Path) -> bool {
        let (Some(text), Some(name)) = (
            path.to_str(),
            path.file_name().and_then(|name| name.to_str()),
        ) else {
            return false;
        };
        self.members.iter().any(|member| {
            if member.contains('/') {
                text.starts_with(member)
            } else {
                name.starts_with(member)
            }
        })
    }
}

/// A Python engine environment. It is installed into the engine-environments store and
/// started through its own interpreter.
#[derive(Debug, Serialize)]
pub struct Environment {
    /// The engine version the environment provides, for display.
    pub version: &'static str,
    pub source: EnvironmentSource,
    /// Disk space the installed environment needs, checked before anything downloads.
    pub installed_bytes: u64,
    /// Where newer releases of the engine are published, so Juiced can lock and install
    /// them without a release of its own.
    pub upstream: Option<&'static PythonUpstream>,
}

/// The upstream release a Python environment installs, and how to lock a newer one.
#[derive(Debug, Serialize)]
pub struct PythonUpstream {
    /// The release this environment installs, as its project names it.
    pub release: &'static str,
    pub source: PythonRelease,
    /// The requirements `uv pip compile` locks for another release: `{version}` is its
    /// version and `{wheel}` the URL of its wheel, pinned to the published digest.
    #[serde(skip)]
    pub requirements: &'static str,
    /// The environment's name for another release, with `{version}`.
    pub display: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PythonRelease {
    /// The newest version of a PyPI package.
    Pypi { package: &'static str },
    /// A wheel attached to the project's GitHub releases, named like `asset` in the
    /// release tagged `PythonUpstream::release`.
    GithubWheel {
        repository: &'static str,
        asset: &'static str,
    },
}

impl PythonUpstream {
    /// The version a release tag names.
    pub fn version(release: &str) -> &str {
        release.strip_prefix('v').unwrap_or(release)
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EnvironmentSource {
    /// The build archive is `uv`. It installs the pinned CPython build and then the
    /// hash-locked requirements, with PyTorch wheels from `torch_backend`.
    Uv {
        python: &'static str,
        torch_backend: &'static str,
        #[serde(skip)]
        lock: &'static str,
        lock_sha256: &'static str,
        /// A server the engine runs from source, extracted into the environment.
        source: Option<&'static SourceTree>,
        /// Package indexes in place of PyPI with `torch_backend`, for vendors that publish
        /// their PyTorch builds on their own index. The first is the primary index.
        indexes: &'static [&'static str],
        /// Requirements to lock at install time in place of `lock`, for a newer upstream
        /// release than the catalog pinned.
        #[serde(skip)]
        compile: Option<&'static str>,
    },
    /// The release publishes a relocatable environment as a `.tar.gz` split into these
    /// parts. The build asset is the first part.
    Parts { parts: &'static [Part] },
    /// The vendor publishes one relocatable environment `.tar.gz` outside GitHub, at
    /// `{vendor host}/{path}/{build asset}`. `sha256` repeats the build digest for the pin.
    Vendor {
        path: &'static str,
        sha256: &'static str,
    },
}

/// A server's source at one upstream commit, from GitHub's archive of that commit (one
/// top directory, `<repository name>-<commit>`). It is placed in the environment root as
/// `directory` and put on the interpreter's module path.
#[derive(Debug, Serialize)]
pub struct SourceTree {
    pub repository: &'static str,
    pub commit: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub directory: &'static str,
}

impl SourceTree {
    pub fn download_url(&self, base: &str) -> String {
        format!(
            "{}/{}/archive/{}.tar.gz",
            base.trim_end_matches('/'),
            self.repository,
            self.commit
        )
    }
    /// The archive's top directory.
    pub fn top(&self) -> String {
        let name = self
            .repository
            .rsplit('/')
            .next()
            .unwrap_or(self.repository);
        format!("{name}-{}", self.commit)
    }
}

#[derive(Debug, Serialize)]
pub struct Part {
    pub asset: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

impl Environment {
    /// Identifies the exact pinned inputs, so a changed pin is never mistaken for the
    /// installed environment.
    pub fn pin(&self) -> String {
        match &self.source {
            EnvironmentSource::Uv {
                python,
                torch_backend,
                lock_sha256,
                source,
                indexes,
                compile,
                ..
            } => {
                let mut pin = match compile {
                    Some(requirements) => format!(
                        "uv-compiled:{python}:{torch_backend}:{:x}",
                        <sha2::Sha256 as sha2::Digest>::digest(requirements.as_bytes())
                    ),
                    None => format!("uv:{python}:{torch_backend}:{lock_sha256}"),
                };
                if let Some(source) = source {
                    pin = format!("{pin}:{}", source.sha256);
                }
                if !indexes.is_empty() {
                    pin = format!("{pin}:{}", indexes.join(","));
                }
                pin
            }
            EnvironmentSource::Parts { parts } => format!(
                "parts:{}",
                parts
                    .iter()
                    .map(|part| part.sha256)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            EnvironmentSource::Vendor { path, sha256 } => format!("vendor:{path}:{sha256}"),
        }
    }
}

/// A vendor runtime the engine archive links against but does not ship. It is extracted
/// into `directory` inside the engine bundle so the package stays self-contained.
#[derive(Debug, Serialize)]
pub struct Runtime {
    pub name: &'static str,
    /// The vendor host, or the GitHub release download host when `path` is a release path.
    pub host: RuntimeHost,
    pub version: &'static str,
    pub gpu_target: &'static str,
    pub path: &'static str,
    pub asset: &'static str,
    pub archive_bytes: u64,
    pub sha256: &'static str,
    pub format: ArchiveFormat,
    pub directory: &'static str,
    #[serde(skip)]
    pub members: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeHost {
    Vendor,
    Github,
}

impl Runtime {
    pub fn download_url(&self, base: &str) -> String {
        format!(
            "{}/{}/{}",
            base.trim_end_matches('/'),
            self.path,
            self.asset
        )
    }
    pub fn keeps(&self, path: &std::path::Path) -> bool {
        path.to_str()
            .is_some_and(|path| self.members.iter().any(|member| path.starts_with(member)))
    }
}

/// The upstream release a build installs: a Python environment's engine release, otherwise
/// the release tag of its archive.
pub fn release_tag(build: &Build) -> &'static str {
    build
        .environment
        .and_then(|environment| environment.upstream)
        .map_or(build.tag, |upstream| upstream.release)
}

impl Build {
    pub fn download_url(&self, base: &str) -> String {
        format!(
            "{}/{}/releases/download/{}/{}",
            base.trim_end_matches('/'),
            self.repository,
            self.tag,
            self.asset
        )
    }
    pub fn release_api_url(&self, base: &str) -> String {
        format!(
            "{}/repos/{}/releases/tags/{}",
            base.trim_end_matches('/'),
            self.repository,
            self.tag
        )
    }
}

pub(super) const fn linux(
    engine: Engine,
    backend: &'static str,
    gpu_target: Option<&'static str>,
    release: (&'static str, &'static str),
    archive: (&'static str, u64, &'static str),
    format: ArchiveFormat,
) -> Build {
    let (asset, archive_bytes, sha256) = archive;
    Build {
        engine,
        backend,
        os: "linux",
        architecture: "x86_64",
        gpu_target,
        repository: release.0,
        tag: release.1,
        asset,
        archive_bytes,
        sha256: Some(sha256),
        format,
        runtime: None,
        environment: None,
        image: None,
    }
}

/// A build from container image layers. `manifest` is the linux/amd64 manifest digest.
pub(super) const fn image(
    engine: Engine,
    backend: &'static str,
    gpu_target: Option<&'static str>,
    project: &'static str,
    (tag, manifest): (&'static str, &'static str),
    image: &'static Image,
) -> Build {
    let mut bytes = 0;
    let mut index = 0;
    while index < image.layers.len() {
        bytes += image.layers[index].bytes;
        index += 1;
    }
    Build {
        engine,
        backend,
        os: "linux",
        architecture: "x86_64",
        gpu_target,
        repository: project,
        tag,
        asset: "linux/amd64",
        archive_bytes: bytes,
        sha256: Some(manifest),
        format: ArchiveFormat::TarGz,
        runtime: None,
        environment: None,
        image: Some(image),
    }
}

pub(super) const fn with_environment(build: Build, environment: &'static Environment) -> Build {
    Build {
        environment: Some(environment),
        ..build
    }
}

pub(super) const fn arm64(build: Build) -> Build {
    Build {
        architecture: "aarch64",
        ..build
    }
}

/// The native recipe whose support rows describe a backend. HRX is a llama.cpp build with
/// its own native recipe.
pub fn recipe_of(engine: Engine, backend: &str) -> &'static str {
    match (engine, backend) {
        (Engine::LlamaCpp, "hrx") => "llamacpp-hrx",
        _ => engine.recipe(),
    }
}

/// A support row for a backend Juiced adds beyond the native descriptors.
#[derive(Debug)]
pub struct SupportRow {
    pub recipe: &'static str,
    pub backend: &'static str,
    pub tier: &'static str,
    pub format: &'static str,
    pub os: &'static [&'static str],
    pub device_declaration: &'static str,
}

pub const SUPPLEMENTAL_SUPPORT_ROWS: &[SupportRow] = llm::SUPPLEMENTAL_SUPPORT_ROWS;

pub(super) const fn with_runtime(build: Build, runtime: &'static Runtime) -> Build {
    Build {
        runtime: Some(runtime),
        ..build
    }
}

/// The repository that builds and mirrors every engine release Juiced follows from it.
pub const ENGINE_BUILDS: &str = "Nulifyer/engine-builds";
/// Its `index.json`: the newest releases of each engine, in GitHub's release listing shape.
pub const ENGINE_BUILDS_INDEX: &str =
    "https://raw.githubusercontent.com/Nulifyer/engine-builds/index/index.json";

pub const THEROCK_HOST: &str = "https://stable.repo.amd.com";
/// AMD's framework nightlies, which publish the portable vLLM ROCm environments.
pub const ROCM_FRAMEWORKS_HOST: &str = "https://rocm.frameworks-nightlies.amd.com";

/// The shared libraries `libggml-hip.so` of the TheRock-linked TRELLIS build needs (transitive
/// `DT_NEEDED`), the rocBLAS/hipBLASLt kernel data, and the device-code archives rocBLAS and
/// rocSOLVER resolve at `../.kpack/` beside their library directory.
/// TRELLIS's `libggml-base` and `libggml-cpu` also link LLVM's OpenMP runtime, `libomp.so`.
const THEROCK_MEMBERS: &[&str] = &[
    ".info/version",
    ".kpack/blas_lib_",
    ".kpack/solver_lib_",
    "lib/libamd_comgr.so",
    "lib/libamdhip64.so",
    "lib/libhipblas.so",
    "lib/libhipblaslt.so",
    "lib/libhsa-runtime64.so",
    "lib/liborigami.so",
    "lib/librocblas.so",
    "lib/librocm_kpack.so",
    "lib/librocprofiler-register.so",
    "lib/librocroller.so",
    "lib/librocsolver.so",
    "lib/libroctx64.so",
    "lib/hipblaslt/library/",
    "lib/rocblas/library/",
    "lib/llvm/lib/libLLVM.so",
    "lib/llvm/lib/libclang-cpp.so",
    "lib/llvm/lib/libomp.so",
    "lib/rocm_sysdeps/lib/librocm_sysdeps_",
    "share/doc/",
];

/// The native `rocm-stable` channel's runtime (backend_versions.json `therock.version`),
/// downloaded from AMD's tarball repository. AMD publishes no digest; this one was
/// computed from the downloaded tarball.
pub const THEROCK_GFX1150: Runtime = Runtime {
    name: "therock",
    host: RuntimeHost::Vendor,
    version: "10.1.0",
    gpu_target: "gfx1150",
    path: "rocm/core/tarball",
    asset: "therock-dist-linux-gfx1150-10.1.0.tar.gz",
    archive_bytes: 1972096149,
    sha256: "515df1170721668427a602807043719e59937109863e0baa7566875e9fccf070",
    format: ArchiveFormat::TarGz,
    directory: "rocm",
    members: THEROCK_MEMBERS,
};

/// Declared package licenses: the engine's own plus the vendor runtime its backend bundles.
pub fn licenses(build: &Build) -> Vec<String> {
    let vendor: &[&str] = match build.backend {
        "hybrid-rocm" => &["LicenseRef-AMD-ROCm", "LicenseRef-AMD-XRT"],
        "cuda" => &["LicenseRef-NVIDIA-CUDA-Redistributable"],
        "rocm" | "hrx" => &["LicenseRef-AMD-ROCm"],
        _ => &[],
    };
    vendor
        .iter()
        .chain(build.engine.info().licenses)
        .map(|license| (*license).to_owned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Every published build: text engines first, then media engines.
pub fn builds() -> impl Iterator<Item = &'static Build> {
    llm::BUILDS.iter().chain(media::BUILDS)
}

/// Engines with a native support row but no published release asset; they install only
/// through a runtime-package import.
pub const UNPUBLISHED: &[(Engine, &str)] = &[];

/// Native `system` runs a llama.cpp the operator placed on the host; the native image put its
/// Vulkan build there (`/opt/juiced/llama`), so the managed Vulkan build stands in for it.
pub fn canonical_backend(engine: Engine, backend: &str) -> &str {
    match (engine, backend) {
        (Engine::LlamaCpp, "system") => "vulkan",
        _ => backend,
    }
}

/// Concrete ISAs that releases publish under a family asset; others ship verbatim. The family
/// builds carry device code only for these ISAs, so the integrated gfx1103 and gfx1033/1035/1036
/// are not mapped: without their code a HIP build cannot run there.
pub fn rocm_asset_family(target: &str) -> &str {
    match target {
        "gfx1200" | "gfx1201" => "gfx120X",
        "gfx1100" | "gfx1101" | "gfx1102" => "gfx110X",
        "gfx1030" | "gfx1031" | "gfx1032" | "gfx1034" => "gfx103X",
        other => other,
    }
}

fn sm_value(target: &str) -> Option<u32> {
    target.strip_prefix("sm_")?.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unresolved {
    HostUnsupported,
    BackendUnknown,
    NoMatchingGpu,
    NotPublished,
    NoMatchingNpu,
    CpuUnsupported,
}

/// Multi-GPU hosts get the highest CUDA compute capability with a published build and a
/// discrete AMD GPU over an integrated one, matching the native installer.
pub fn resolve(engine: Engine, backend: &str, host: &HostReport) -> Result<Build, Unresolved> {
    let candidates: Vec<&Build> = builds()
        .filter(|build| build.engine == engine && build.backend == backend)
        .collect();
    if candidates.is_empty() {
        return Err(if UNPUBLISHED.contains(&(engine, backend)) {
            Unresolved::NotPublished
        } else {
            Unresolved::BackendUnknown
        });
    }
    let candidates: Vec<&Build> = candidates
        .into_iter()
        .filter(|build| build.os == host.host.os && build.architecture == host.host.architecture)
        .collect();
    if candidates.is_empty() {
        return Err(Unresolved::HostUnsupported);
    }
    let candidates: Vec<&Build> = candidates
        .into_iter()
        .filter(|build| media::cpu_supported(build, host))
        .collect();
    if candidates.is_empty() {
        return Err(Unresolved::CpuUnsupported);
    }
    if let Some(build) = candidates.iter().find(|build| build.gpu_target.is_none()) {
        return Ok(**build);
    }
    let gpus = &host.devices.gpus;
    match backend {
        "cuda" => gpus
            .iter()
            .filter(|gpu| gpu.vendor == GpuVendor::Nvidia)
            .filter_map(|gpu| gpu.family.as_deref())
            .filter_map(|family| {
                candidates
                    .iter()
                    .find(|build| build.gpu_target == Some(family))
                    .map(|build| (sm_value(family).unwrap_or(0), **build))
            })
            .max_by_key(|(value, _)| *value)
            .map(|(_, build)| build)
            .ok_or(Unresolved::NoMatchingGpu),
        "rocm" => {
            let mut amd: Vec<_> = gpus
                .iter()
                .filter(|gpu| gpu.vendor == GpuVendor::Amd)
                .collect();
            amd.sort_by_key(|gpu| gpu.integrated == Some(true));
            amd.iter()
                .filter_map(|gpu| gpu.family.as_deref())
                .find_map(|family| {
                    let asset = rocm_asset_family(family);
                    candidates
                        .iter()
                        .find(|build| build.gpu_target == Some(asset))
                        .map(|build| **build)
                })
                .ok_or(Unresolved::NoMatchingGpu)
        }
        "hybrid-rocm" => {
            if !host
                .devices
                .npus
                .iter()
                .any(|npu| npu.vendor == NpuVendor::Amd && npu.family == Some("XDNA2"))
            {
                return Err(Unresolved::NoMatchingNpu);
            }
            gpus.iter()
                .filter(|gpu| gpu.vendor == GpuVendor::Amd)
                .filter_map(|gpu| gpu.family.as_deref())
                .find_map(|family| {
                    candidates
                        .iter()
                        .find(|build| build.gpu_target == Some(family))
                        .map(|build| **build)
                })
                .ok_or(Unresolved::NoMatchingGpu)
        }
        _ => Err(Unresolved::NoMatchingGpu),
    }
}
