use super::{Error, LaunchOptions};
use crate::{
    artifacts::ArtifactLease,
    config::{ModelSpec, Provider},
    execution_profile::PlacementRequest,
    identity::VerifiedFile,
    runtime_bundle::VerifiedBundle,
    storage::DirectoryLease,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct CapturedEnvironment(BTreeMap<OsString, OsString>);

impl CapturedEnvironment {
    pub(crate) fn capture(bundle: Option<&VerifiedBundle>) -> Result<Self, Error> {
        Self::from_entries(std::env::vars_os(), bundle)
    }

    fn from_entries(
        entries: impl IntoIterator<Item = (OsString, OsString)>,
        bundle: Option<&VerifiedBundle>,
    ) -> Result<Self, Error> {
        let mut values = BTreeMap::new();
        let mut bytes = 0usize;
        for (key, value) in entries {
            let name = key.to_string_lossy().to_ascii_uppercase();
            if crate::runtime_arguments::environment_is_reserved(&name)
                || matches!(
                    name.as_str(),
                    "LD_PRELOAD" | "LD_AUDIT" | "DYLD_INSERT_LIBRARIES" | "ALL_PROXY"
                )
                || matches!(
                    name.as_str(),
                    "INVOCATION_ID"
                        | "JOURNAL_STREAM"
                        | "NOTIFY_SOCKET"
                        | "WATCHDOG_PID"
                        | "WATCHDOG_USEC"
                        | "LISTEN_PID"
                        | "LISTEN_FDS"
                        | "LISTEN_FDNAMES"
                        | "SYSTEMD_EXEC_PID"
                        | "CREDENTIALS_DIRECTORY"
                        | "RUNTIME_DIRECTORY"
                        | "STATE_DIRECTORY"
                        | "CACHE_DIRECTORY"
                        | "LOGS_DIRECTORY"
                        | "CONFIGURATION_DIRECTORY"
                )
                || name.starts_with("JUICED_")
                || crate::engines::environments::reserved_variable(&name)
                || name == "LEMONADE_API_KEY"
                || name == "LEMONADE_ADMIN_API_KEY"
                || (name.starts_with("LEMONADE_") && name.ends_with("_API_KEY"))
            {
                continue;
            }
            bytes = bytes.saturating_add(key.len()).saturating_add(value.len());
            if values.len() >= 4096 || bytes > 4 * 1024 * 1024 {
                return Err(Error::new(
                    "launch_environment_limit",
                    "The child environment exceeds the bounded execution profile.",
                ));
            }
            values.insert(key, value);
        }
        if let Some(bundle) = bundle {
            bundle.configure_environment(&mut values).map_err(|_| {
                Error::new(
                    "launch_environment",
                    "The bundle loader environment is unavailable.",
                )
            })?;
        }
        Ok(Self(values))
    }

    pub(crate) fn configuration_inputs(
        &self,
        profile: &crate::execution_profile::ExecutionProfile,
        deadline: std::time::Instant,
    ) -> Result<crate::runtime_inputs::ConfigurationInputs, crate::runtime_inputs::Refusal> {
        crate::runtime_inputs::ConfigurationInputs::for_profile(
            profile.adapter,
            &profile.command,
            &self.0,
            deadline,
        )
    }

    fn digest(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"juiced-child-environment-v1\0");
        for (key, value) in &self.0 {
            for bytes in [key.as_encoded_bytes(), value.as_encoded_bytes()] {
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(bytes);
            }
        }
        format!("{:x}", hash.finalize())
    }

    pub(crate) fn apply(&self, command: &mut tokio::process::Command) {
        command.env_clear().envs(&self.0);
    }
}

/// FLM serves from the store that holds the registered checkpoint's `config.json`
/// (`<store>/models/<repo>/config.json`).
fn flm_store(model: &Path) -> Result<(String, String), Error> {
    model
        .parent()
        .and_then(Path::parent)
        .filter(|models| models.file_name().is_some_and(|name| name == "models"))
        .and_then(Path::parent)
        .and_then(Path::to_str)
        .map(|store| (crate::flm::MODEL_PATH_ENV.to_owned(), store.to_owned()))
        .ok_or_else(|| {
            Error::new(
                "flm_model_unbound",
                "An FLM model must be registered from its checkpoint config.json in the FLM store.",
            )
        })
}

/// eSpeak NG silently ignores data directories longer than its fixed path buffer (160 bytes
/// on POSIX), so Kokoros reads its bundled phoneme data through a short private link.
pub(crate) fn phoneme_workspace(
    bundle: Option<&VerifiedBundle>,
) -> std::io::Result<tempfile::TempDir> {
    let workspace = tempfile::Builder::new()
        .prefix("juiced-kokoros-")
        .tempdir()?;
    if let Some(data) = bundle.and_then(VerifiedBundle::phoneme_data) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&data, workspace.path().join("espeak-ng-data"))?;
        #[cfg(not(unix))]
        let _ = data;
    }
    Ok(workspace)
}

/// Moonshine loads a directory by file name and writes `tokenizer.bin` beside its inputs,
/// so a retained set is linked into the private workspace under its member names. An
/// unmanaged registration uses the model file's own directory.
fn moonshine_directory(
    bindings: &VerifiedLaunchBindings,
    companions: Vec<(&str, &Path)>,
) -> Result<PathBuf, Error> {
    let workspace = || {
        Error::new(
            "moonshine_workspace",
            "The Moonshine worker needs its private model directory.",
        )
    };
    let Some(primary) = bindings
        .artifact
        .as_ref()
        .and_then(|artifact| artifact.primary_name())
    else {
        return bindings
            .model
            .path()
            .parent()
            .map(Path::to_owned)
            .ok_or_else(workspace);
    };
    let root = bindings.workspace.as_ref().ok_or_else(workspace)?.path();
    let directory = root.join("model");
    std::fs::create_dir(&directory).map_err(|_| workspace())?;
    for (name, path) in std::iter::once((primary, bindings.model.path())).chain(companions) {
        let link = directory.join(name);
        if link.parent() != Some(directory.as_path()) {
            return Err(workspace());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(path, &link).map_err(|_| workspace())?;
        #[cfg(not(unix))]
        std::fs::hard_link(path, &link).map_err(|_| workspace())?;
    }
    Ok(directory)
}

fn split_model(
    bindings: &VerifiedLaunchBindings,
    companions: &[(&str, crate::artifacts::ArtifactRole, &Path)],
) -> Result<PathBuf, Error> {
    let failure = || {
        Error::new(
            "split_parts_incomplete",
            "The split model's set does not hold every part under its llama.cpp part name.",
        )
    };
    let primary = bindings
        .artifact
        .as_ref()
        .and_then(|artifact| artifact.primary_name())
        .ok_or_else(failure)?;
    let directory = bindings
        .workspace
        .as_ref()
        .ok_or_else(failure)?
        .path()
        .join("model");
    std::fs::create_dir(&directory).map_err(|_| failure())?;
    crate::engines::split::link_parts(
        primary,
        bindings.model.path(),
        companions
            .iter()
            .filter(|(_, role, _)| *role == crate::artifacts::ArtifactRole::WeightShard)
            .map(|(name, _, path)| (*name, *path)),
        &directory,
    )
    .ok_or_else(failure)
}

fn process_executable(adapter: Provider, launcher: &Path) -> PathBuf {
    match adapter {
        Provider::TheNoise => launcher.with_file_name("python3"),
        _ => launcher.to_owned(),
    }
}

/// The WebSocket and TCP streaming listeners are manager-owned loopback ports outside the
/// semantic launch identity, like the HTTP port.
fn auxiliary_ports() -> Result<[u16; 2], Error> {
    let unavailable = || {
        Error::new(
            "worker_port",
            "A private worker streaming port could not be allocated.",
        )
    };
    let first = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| unavailable())?;
    let second = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| unavailable())?;
    Ok([
        first.local_addr().map_err(|_| unavailable())?.port(),
        second.local_addr().map_err(|_| unavailable())?.port(),
    ])
}

pub(crate) struct VerifiedLaunchBindings {
    pub model: VerifiedFile,
    pub executable: VerifiedFile,
    pub bundle: Option<Arc<VerifiedBundle>>,
    pub artifact: Option<Arc<ArtifactLease>>,
    pub config_root: Option<DirectoryLease>,
    pub environment: CapturedEnvironment,
    pub port: u16,
    pub cache_directory: PathBuf,
    pub workspace: Option<tempfile::TempDir>,
    pub public_directory: Option<PathBuf>,
    pub configuration: crate::runtime_inputs::ConfigurationInputs,
    pub placement: crate::launch_provenance::Placement,
}

pub(crate) struct LaunchPlan {
    model: VerifiedFile,
    executable: VerifiedFile,
    bundle: Option<Arc<VerifiedBundle>>,
    _artifact: Option<Arc<ArtifactLease>>,
    config_root: Option<DirectoryLease>,
    environment: CapturedEnvironment,
    args: Box<[String]>,
    effective: Option<LaunchOptions>,
    fingerprint: Arc<str>,
    adapter: Provider,
    implementation_id: Option<Arc<str>>,
    placement: PlacementRequest,
    workspace: Option<tempfile::TempDir>,
    cache_binding: bool,
    configuration: crate::runtime_inputs::ConfigurationInputs,
    native_generation: Option<Arc<crate::native_store::generations::PreparedBinding>>,
    runtime_package: Option<Arc<crate::runtime_packages::Lease>>,
    adapter_environment: Vec<(String, String)>,
    provenance: crate::launch_provenance::Provenance,
    weight_placement: crate::launch_provenance::Placement,
}

#[derive(Serialize)]
pub(crate) struct Summary<'a> {
    schema_version: u32,
    adapter_contract_version: u32,
    adapter: Provider,
    implementation_id: Option<&'a str>,
    placement: PlacementRequest,
    semantic_fingerprint: &'a str,
    filesystem_immutable: bool,
    qualification: &'static str,
    runtime_configuration: Vec<crate::runtime_inputs::Summary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artifact_set: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_package: Option<&'a str>,
}

/// The model defaults a launch adds, the ones a higher layer already set, and the trained
/// context the model file declares.
#[derive(Default)]
pub(crate) struct ModelDefaults {
    pub applied: Vec<crate::engines::memory::DefaultEntry>,
    pub shadowed: Vec<crate::engines::memory::DefaultEntry>,
    pub trained: Option<u64>,
}

/// The model defaults (recipe, model file, Juiced and family arguments) a llama.cpp launch adds
/// to arguments that leave them unset. Native settings-store profiles keep native semantics, and
/// an operator can turn the defaults off per model.
pub(crate) fn model_defaults(
    spec: &ModelSpec,
    model: &Path,
    arguments: &[String],
    drafter: Option<crate::library::quant::DraftKind>,
) -> ModelDefaults {
    let profile = &spec.execution_profile;
    let llama = profile.adapter.llama_server();
    let read = || {
        std::fs::File::open(model)
            .ok()
            .and_then(|mut file| crate::profiles::read_gguf_shape(&mut file).ok())
    };
    if profile.native_model_id().is_some() || !spec.juiced_defaults {
        return ModelDefaults {
            trained: llama
                .then(read)
                .flatten()
                .and_then(|(declared, _)| declared.training_context_tokens),
            ..ModelDefaults::default()
        };
    }
    if profile.adapter == Provider::Vllm {
        return ModelDefaults {
            applied: vllm_defaults(spec, model, arguments),
            ..ModelDefaults::default()
        };
    }
    if !llama {
        return ModelDefaults::default();
    }
    let Some((declared, shape)) = read() else {
        return ModelDefaults::default();
    };
    let defaults = crate::engines::memory::LlamaDefaults::for_model(
        &shape,
        declared.architecture.as_deref(),
        crate::supervisor::recipe_backend(spec),
    )
    .on_gpu(crate::supervisor::runs_on_gpu(spec))
    .with_drafter(drafter)
    .with_tuned(spec.current_tuning());
    let mut applied = defaults.apply(&mut arguments.to_vec());
    let mut shadowed: Vec<_> = defaults
        .entries()
        .into_iter()
        .filter(|entry| !applied.contains(entry))
        .collect();
    if profile.adapter == Provider::IkLlamaCpp {
        applied.retain(crate::ik_llama::accepts_default);
        shadowed.retain(crate::ik_llama::accepts_default);
    }
    ModelDefaults {
        applied,
        shadowed,
        trained: declared.training_context_tokens,
    }
}

/// The provenance of every argument Juiced passes, and the arguments it appends after the
/// profile's own (with `{cache}` standing for the slot-save directory).
pub(crate) fn plan_rows(
    spec: &ModelSpec,
    template: &[String],
    defaults: &ModelDefaults,
    companions: &crate::companions::Launch,
    alias: Option<&str>,
    managed_cache: bool,
    managed_prompt_cache: bool,
) -> (crate::launch_provenance::Provenance, Vec<String>) {
    use crate::launch_provenance::{self as provenance, Facts, Source};
    let mut rows = provenance::template(
        spec.execution_profile.adapter,
        template,
        spec.launch_origin
            .as_ref()
            .map(|origin| origin.arguments.as_slice()),
        Facts {
            trained_context: defaults.trained,
        },
    );
    companion_rows(&mut rows, template, companions);
    let mut tail = Vec::new();
    for entry in &defaults.applied {
        tail.push(entry.flag.clone());
        tail.extend(entry.value.clone());
        rows.push_default(entry);
    }
    for entry in &defaults.shadowed {
        rows.overridden(
            &entry.flag,
            entry.value.clone(),
            entry.source.into(),
            entry.explanation(),
        );
    }
    if let Some(alias) = alias {
        tail.extend(["--alias".to_owned(), alias.to_owned()]);
        rows.push(
            "--alias",
            Some(alias.to_owned()),
            Source::Engine,
            "The name clients use for this model.",
        );
    }
    if managed_cache {
        tail.extend(["--slot-save-path".to_owned(), "{cache}".to_owned()]);
        rows.push(
            "--slot-save-path",
            Some("{cache}".to_owned()),
            Source::Engine,
            "Where Juiced saves and restores conversation caches.",
        );
    }
    if managed_prompt_cache {
        let mib = crate::engines::memory::JUICED_CACHE_RAM_MIB.to_string();
        tail.extend(["--cache-ram".to_owned(), mib.clone()]);
        rows.push(
            "--cache-ram",
            Some(mib),
            Source::Engine,
            "Prompt cache memory, so a returning conversation skips work it already did.",
        );
    }
    (rows, tail)
}

/// Rows for what Juiced binds from the attached companions: the drafter and adapter it appends,
/// and the projector it leaves out when image input is off.
fn companion_rows(
    rows: &mut crate::launch_provenance::Provenance,
    template: &[String],
    companions: &crate::companions::Launch,
) {
    use crate::launch_provenance::Source;
    if companions.drop_projector {
        let flag = if crate::engines::memory::has_flag(template, crate::companions::TEXT_ONLY) {
            crate::companions::TEXT_ONLY
        } else {
            "--no-mmproj-auto"
        };
        rows.exclude(
            flag,
            &["--mmproj", "-mm"],
            Source::Operator,
            "Image input is off, so the model runs text only and its projector stays out of memory.",
        );
    }
    for appended in &companions.appended {
        let value = format!("{{member:{}}}{}", appended.member, appended.suffix);
        let (source, reason) = match appended.flag {
            "-md" => (
                Source::Repo,
                format!(
                    "Drafter {}, chosen from the repository. It guesses the next tokens for the model to check, which speeds up replies.",
                    appended.member
                ),
            ),
            _ if appended.suffix.is_empty() => (
                Source::Operator,
                format!("Adapter {}, which you attached.", appended.member),
            ),
            _ => (
                Source::Operator,
                format!(
                    "Adapter {}, which you attached, at scale {}.",
                    appended.member,
                    appended.suffix.trim_start_matches(':')
                ),
            ),
        };
        rows.push(appended.flag, Some(value), source, reason);
    }
    if let Some(kind) = companions.replaced_kind {
        rows.overridden(
            "--spec-type",
            Some(kind.spec_type().to_owned()),
            Source::Repo,
            "The attached drafter's own kind; your saved setting decides how it drafts.",
        );
    }
}

/// The launch command Juiced would build for `spec` now, with each argument's provenance.
/// Values the worker gets at each start (port, paths) stay as placeholders.
pub(crate) fn preview(
    spec: &ModelSpec,
    placement: &crate::launch_provenance::Placement,
    companions: &crate::companions::Launch,
) -> Result<crate::launch_provenance::Provenance, Error> {
    let profile = &spec.execution_profile;
    let (template, _) = profile
        .resolved_arguments()
        .map_err(|error| Error::new(error.code, error.message))?;
    let defaults = model_defaults(
        spec,
        &spec.model_file,
        template.arguments(),
        companions.draft_kind,
    );
    let llama = profile.adapter.llama_server();
    let (mut rows, tail) = plan_rows(
        spec,
        template.arguments(),
        &defaults,
        companions,
        llama.then_some(spec.id.as_str()),
        llama && !template.has_cache_binding(),
        llama && !crate::engines::memory::has_flag(template.arguments(), "--cache-ram"),
    );
    let mut args = template.arguments().to_vec();
    args.extend(tail);
    placement.apply(&mut args, &mut rows);
    Ok(rows)
}

/// The reasoning and tool parsers for the checkpoint's architecture, so a vLLM registration
/// made before Juiced chose parsers gets them at launch. A saved parser flag wins.
fn vllm_defaults(
    spec: &ModelSpec,
    model: &Path,
    arguments: &[String],
) -> Vec<crate::engines::memory::DefaultEntry> {
    let Some(architecture) = std::fs::read(model)
        .ok()
        .filter(|bytes| bytes.len() <= 1024 * 1024)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|config| config["architectures"][0].as_str().map(str::to_owned))
    else {
        return Vec::new();
    };
    let hint = format!("{} {}", spec.id, spec.model_file.display());
    parser_entries(
        &crate::vllm::family_arguments(&architecture, Some(&hint)),
        arguments,
    )
}

/// The family parser arguments a launch still needs; the tool parser and auto tool choice
/// travel together.
fn parser_entries(
    family: &[String],
    arguments: &[String],
) -> Vec<crate::engines::memory::DefaultEntry> {
    let set = |flag: &str| {
        arguments
            .iter()
            .any(|argument| argument == flag || argument.starts_with(&format!("{flag}=")))
    };
    let mut entries = Vec::new();
    let mut position = 0;
    while position < family.len() {
        let flag = family[position].clone();
        let value = family
            .get(position + 1)
            .filter(|value| !value.starts_with("--"))
            .cloned();
        position += if value.is_some() { 2 } else { 1 };
        let tool_flag = flag == "--enable-auto-tool-choice" || flag == "--tool-call-parser";
        let taken = if tool_flag {
            set("--tool-call-parser") || set("--enable-auto-tool-choice")
        } else {
            set(&flag)
        };
        if !taken {
            entries.push(crate::engines::memory::DefaultEntry {
                flag,
                value,
                source: crate::engines::memory::DefaultSource::Family,
                reason: "vLLM parser for this checkpoint's architecture.".into(),
                evidence: None,
            });
        }
    }
    entries
}

impl LaunchPlan {
    pub(crate) fn resolve(
        spec: &ModelSpec,
        bindings: VerifiedLaunchBindings,
    ) -> Result<Self, Error> {
        let profile = &spec.execution_profile;
        profile
            .validate()
            .map_err(|message| Error::new("invalid_execution_profile", message))?;
        let set_identity = bindings
            .artifact
            .as_ref()
            .and_then(|artifact| artifact.set_id());
        if spec.artifact_set.as_deref() != set_identity {
            return Err(Error::new(
                "artifact_set_binding_mismatch",
                "The launch needs its exact retained artifact-set binding.",
            ));
        }
        if let Some(artifact) = &bindings.artifact {
            artifact.verify_set().map_err(|_| {
                Error::new(
                    "artifact_set_changed",
                    "The retained artifact-set inputs changed before execution.",
                )
            })?;
        }
        let runtime_package = profile.package_binding().cloned();
        if profile.runtime_package() != runtime_package.as_ref().map(|held| held.id()) {
            return Err(Error::new(
                "runtime_package_unresolved",
                "The selected package needs its retained installed runtime owner before execution.",
            ));
        }
        if let Some(held) = &runtime_package {
            held.verify().map_err(|_| {
                Error::new(
                    "runtime_package_changed",
                    "The retained runtime package changed before execution.",
                )
            })?;
        }
        let native_generation = profile.native_generation().cloned();
        if profile.native_model_id().is_some() && native_generation.is_none() {
            return Err(Error::new(
                "native_settings_unresolved",
                "The native profile needs its retained settings generation before execution.",
            ));
        }
        if let Some(generation) = &native_generation {
            generation.verify().map_err(|_| {
                Error::new(
                    "native_settings_changed",
                    "The retained native settings generation changed before execution.",
                )
            })?;
        }
        if spec
            .artifact
            .as_deref()
            .is_some_and(|expected| expected != bindings.model.digest())
        {
            return Err(Error::new(
                "model_artifact_changed",
                "The managed model no longer matches its content identity.",
            ));
        }
        if bindings
            .bundle
            .as_ref()
            .is_some_and(|bundle| bundle.executable != bindings.executable.path())
        {
            return Err(Error::new(
                "bundle_entrypoint_changed",
                "The verified bundle and executable do not identify the same entrypoint.",
            ));
        }
        let (template, effective) = profile
            .resolved_arguments()
            .map_err(|error| Error::new(error.code, error.message))?;
        let public_alias = if profile.adapter.llama_server() {
            if spec.id.is_empty()
                || spec.id.len() > 256
                || spec.id.trim() != spec.id
                || spec.id.contains(',')
                || spec.id.chars().any(char::is_control)
            {
                return Err(Error::new(
                    "native_public_alias_unsupported",
                    "The selected llama.cpp runtime requires one literal public model alias.",
                ));
            }
            Some(spec.id.as_str())
        } else {
            None
        };
        let slots = effective
            .as_ref()
            .and_then(|options| options.parallel_slots)
            .map_or(u64::from(spec.max_inflight), u64::from);
        let attached = bindings
            .artifact
            .as_ref()
            .map(|artifact| artifact.companions())
            .unwrap_or_default();
        let target_architecture = attached
            .iter()
            .any(|(_, role, _)| *role == crate::artifacts::ArtifactRole::DraftModel)
            .then(|| crate::companions::read_header(bindings.model.path()))
            .flatten()
            .and_then(|header| header.architecture);
        let companion_launch = crate::companions::launch(
            profile.adapter,
            template.arguments(),
            slots,
            &attached,
            target_architecture.as_deref(),
            spec.adapter_scale,
        );
        let defaults = model_defaults(
            spec,
            bindings.model.path(),
            template.arguments(),
            companion_launch.draft_kind,
        );
        let model_defaults = &defaults.applied;
        let managed_cache = profile.adapter.llama_server() && !template.has_cache_binding();
        let managed_prompt_cache = profile.adapter.llama_server()
            && !crate::engines::memory::has_flag(template.arguments(), "--cache-ram");
        let cache_binding = template.has_cache_binding() || managed_cache;
        let identity = serde_json::to_vec(&(
            "juiced-launch-plan-v3",
            profile.schema_version,
            2u32,
            profile.adapter,
            &profile.implementation_id,
            bindings.model.digest(),
            bindings.executable.digest(),
            bindings
                .bundle
                .as_ref()
                .map(|bundle| bundle.digest.as_str()),
            &effective,
            (profile.native_semantic_digest(), public_alias),
            template.arguments(),
            "private-whisper-static-root-v1",
            bindings.configuration.fingerprint(),
            profile.placement,
            spec.max_inflight,
            bindings.environment.digest(),
        ))
        .map_err(|_| {
            Error::new(
                "launch_identity",
                "The semantic launch identity could not be encoded.",
            )
        })?;
        let mut digest = Sha256::new();
        digest.update(identity);
        if let Some(set) = set_identity {
            digest.update(b"\0juiced-launch-artifact-set-v1\0");
            digest.update(set.as_bytes());
        }
        if let Some(held) = &runtime_package {
            digest.update(b"\0juiced-launch-runtime-package-v1\0");
            digest.update(held.id().as_bytes());
        }
        if managed_cache {
            digest.update(b"\0juiced-launch-managed-slot-save-v1\0");
        }
        if managed_prompt_cache {
            digest.update(b"\0juiced-launch-managed-prompt-cache-v1\0");
        }
        for entry in model_defaults {
            digest.update(b"\0juiced-launch-model-default-v1\0");
            digest.update(entry.flag.as_bytes());
            digest.update(b"=");
            digest.update(entry.value.as_deref().unwrap_or_default().as_bytes());
        }
        if let crate::launch_provenance::Placement::Applied { placement, .. } = &bindings.placement
        {
            digest.update(b"\0juiced-launch-placement-v1\0");
            digest.update(serde_json::to_vec(placement).unwrap_or_default());
        }
        if let crate::launch_provenance::Placement::Engine { margin_mib, .. } = &bindings.placement
        {
            digest.update(b"\0juiced-launch-engine-placement-v1\0");
            digest.update(margin_mib.to_le_bytes());
        }
        if companion_launch.drop_projector {
            digest.update(b"\0juiced-launch-text-only-v1\0");
        }
        for appended in &companion_launch.appended {
            digest.update(b"\0juiced-launch-companion-v1\0");
            digest.update(appended.flag.as_bytes());
            digest.update(b"=");
            digest.update(appended.member.as_bytes());
            digest.update(appended.suffix.as_bytes());
        }
        for companion in &spec.companions {
            let metadata = std::fs::metadata(&companion.path)
                .ok()
                .filter(std::fs::Metadata::is_file)
                .ok_or_else(|| {
                    Error::new(
                        "companion_missing",
                        "A registered companion file is missing or is not a regular file.",
                    )
                })?;
            digest.update(b"\0juiced-launch-in-place-companion-v1\0");
            digest.update(
                serde_json::to_vec(&(
                    &companion.name,
                    companion.role,
                    &companion.path,
                    metadata.len(),
                    metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|time| time.as_nanos()),
                ))
                .map_err(|_| {
                    Error::new(
                        "launch_identity",
                        "The semantic launch identity could not be encoded.",
                    )
                })?,
            );
        }
        let mut adapter_arguments = template.arguments().to_vec();
        crate::runtime_arguments::drop_retired(&mut adapter_arguments);
        let mut adapter_environment = Vec::new();
        if crate::hrx::bundle(profile.adapter, bindings.bundle.as_deref()) {
            adapter_environment.push(crate::hrx::environment());
        }
        if profile.adapter == Provider::FastFlowLm {
            let root = bindings.bundle.as_ref().ok_or_else(|| {
                Error::new(
                    "flm_runtime_unbound",
                    "FLM models run only from an installed FastFlowLM engine package.",
                )
            })?;
            adapter_environment.extend(crate::flm::runtime_environment(&root.root));
            adapter_environment.push(flm_store(bindings.model.path())?);
            if let Some(maximum) = bindings
                .model
                .path()
                .parent()
                .and_then(crate::flm::maximum_context)
            {
                crate::flm::limit_context(&mut adapter_arguments, maximum);
            }
        }
        if profile.adapter.python_environment() {
            let workspace = bindings.workspace.as_ref().ok_or_else(|| {
                Error::new(
                    "vllm_workspace",
                    "The Python engine worker needs its private workspace.",
                )
            })?;
            adapter_environment.extend(
                crate::engines::environments::launch_for(
                    bindings.executable.path(),
                    workspace.path(),
                )
                .map_err(|error| {
                    Error::new(
                        error.code(),
                        "Python engines run only from an installed, unchanged engine environment.",
                    )
                })?,
            );
        }
        for (key, value) in &adapter_environment {
            digest.update(b"\0juiced-launch-adapter-environment-v1\0");
            digest.update(key.as_bytes());
            digest.update(b"=");
            digest.update(value.as_bytes());
        }
        let fingerprint = Arc::from(format!("{:x}", digest.finalize()));
        let model = bindings.model.path().as_os_str().to_str().ok_or_else(|| {
            Error::new(
                "launch_path_encoding",
                "The selected worker needs a UTF-8 model path.",
            )
        })?;
        let cache = bindings
            .cache_directory
            .as_os_str()
            .to_str()
            .ok_or_else(|| {
                Error::new(
                    "launch_path_encoding",
                    "The selected worker needs a UTF-8 snapshot path.",
                )
            })?;
        let companions = match bindings.artifact.as_ref() {
            Some(_) if !spec.companions.is_empty() => {
                return Err(Error::new(
                    "artifact_set_binding_mismatch",
                    "In-place companions cannot be combined with a managed artifact.",
                ));
            }
            Some(artifact) => artifact.companions(),
            None => spec
                .companions
                .iter()
                .map(|companion| {
                    (
                        companion.name.as_str(),
                        companion.role,
                        companion.path.as_path(),
                    )
                })
                .collect(),
        };
        let members = companions
            .iter()
            .map(|(name, role, path)| {
                path.as_os_str()
                    .to_str()
                    .map(|path| crate::runtime_arguments::Member {
                        name,
                        role: *role,
                        path,
                    })
                    .ok_or_else(|| {
                        Error::new(
                            "launch_path_encoding",
                            "The selected worker needs UTF-8 companion paths.",
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let checkpoint = profile.adapter.reads_checkpoint_directory();
        let directory = if checkpoint && bindings.artifact.is_none() {
            // The registered anchor, not its canonical target, sits beside the checkpoint.
            Some(
                spec.model_file
                    .parent()
                    .map(Path::to_owned)
                    .ok_or_else(|| {
                        Error::new(
                            "checkpoint_directory",
                            "The checkpoint registration needs its model directory.",
                        )
                    })?,
            )
        } else if checkpoint
            || matches!(
                profile.adapter,
                Provider::Moonshine
                    | Provider::AceStep
                    | Provider::ThinkSound
                    | Provider::Trellis
                    | Provider::OpenMoss
            )
        {
            Some(moonshine_directory(
                &bindings,
                companions
                    .iter()
                    .map(|(name, _, path)| (*name, *path))
                    .collect(),
            )?)
        } else {
            None
        };
        // moss-tts-server takes the backbone file and finds `<stem>.extras.gguf` beside it.
        let directory = match (&directory, profile.adapter) {
            (Some(directory), Provider::OpenMoss) => Some(
                bindings
                    .artifact
                    .as_ref()
                    .and_then(|artifact| artifact.primary_name())
                    .map_or_else(
                        || bindings.model.path().to_owned(),
                        |name| directory.join(name),
                    ),
            ),
            _ => directory,
        };
        // A linked split model keeps its registered path: the verified file is the link
        // target, whose name in a Hugging Face cache is a digest rather than a part name.
        let split = if profile.adapter.llama_server()
            && companions
                .iter()
                .any(|(_, role, _)| *role == crate::artifacts::ArtifactRole::WeightShard)
        {
            Some(match bindings.artifact {
                Some(_) => split_model(&bindings, &companions)?,
                None => spec.model_file.clone(),
            })
        } else {
            None
        };
        let model = match directory.as_ref().or(split.as_ref()) {
            Some(directory) => directory.as_os_str().to_str().ok_or_else(|| {
                Error::new(
                    "launch_path_encoding",
                    "The selected worker needs a UTF-8 model directory.",
                )
            })?,
            None => model,
        };
        let mut args = template
            .resolve(crate::runtime_arguments::Bindings {
                model,
                port: bindings.port,
                cache,
                members: &members,
            })
            .map_err(|error| Error::new(error.code, error.message))?;
        if companion_launch.drop_projector {
            args = crate::companions::without_projector(args);
        }
        for appended in &companion_launch.appended {
            let member = members
                .iter()
                .find(|member| member.name == appended.member)
                .ok_or_else(|| {
                    Error::new(
                        "artifact_set_binding_mismatch",
                        "An attached companion is missing from the retained artifact set.",
                    )
                })?;
            args.extend([
                appended.flag.to_owned(),
                format!("{}{}", member.path, appended.suffix),
            ]);
        }
        let (mut provenance, tail) = plan_rows(
            spec,
            template.arguments(),
            &defaults,
            &companion_launch,
            public_alias,
            managed_cache,
            managed_prompt_cache,
        );
        args.extend(tail.into_iter().map(|argument| {
            if argument == "{cache}" {
                cache.to_owned()
            } else {
                argument
            }
        }));
        let placement = if profile.adapter.llama_server() {
            bindings.placement.clone()
        } else {
            crate::launch_provenance::Placement::NotApplicable
        };
        placement.apply(&mut args, &mut provenance);
        if profile.adapter == Provider::LlamaCpp {
            crate::launch_provenance::merge_overrides(&mut args);
        }
        crate::runtime_arguments::drop_retired(&mut args);
        if profile.adapter == Provider::WhisperCpp {
            let workspace = bindings.workspace.as_ref().ok_or_else(|| {
                Error::new(
                    "whisper_workspace",
                    "The speech worker needs a private workspace.",
                )
            })?;
            let public = bindings
                .public_directory
                .as_ref()
                .filter(|path| **path == workspace.path().join("empty-public"))
                .ok_or_else(|| {
                    Error::new(
                        "whisper_workspace",
                        "The speech worker needs its verified private static root.",
                    )
                })?;
            let public = public.to_str().ok_or_else(|| {
                Error::new(
                    "launch_path_encoding",
                    "The speech worker needs a UTF-8 private static root.",
                )
            })?;
            args.extend(["--public".to_owned(), public.to_owned()]);
        }
        if profile.adapter == Provider::Moonshine {
            let [websocket, tcp] = auxiliary_ports()?;
            args.extend([
                "--ws-port".to_owned(),
                websocket.to_string(),
                "--tcp-port".to_owned(),
                tcp.to_string(),
            ]);
        }
        if profile.adapter == Provider::Strata {
            let workspace = bindings.workspace.as_ref().ok_or_else(|| {
                Error::new(
                    "strata_workspace",
                    "The Strata worker needs its private workspace.",
                )
            })?;
            let root = bindings.bundle.as_ref().ok_or_else(|| {
                Error::new(
                    "strata_runtime_unbound",
                    "Strata models run only from an installed Strata engine package.",
                )
            })?;
            args = crate::strata::launch(
                &root.root,
                bindings.executable.path(),
                workspace.path(),
                &args,
                &spec.id,
                std::time::Instant::now() + std::time::Duration::from_secs(120),
            )
            .map_err(|error| Error::new(error.code, error.message))?;
        }
        if matches!(profile.adapter, Provider::Sglang | Provider::KTransformers) {
            crate::sglang::bind_rope_theta(&mut args);
        }
        if profile.adapter == Provider::KTransformers {
            crate::ktransformers::bind_weights(&mut args);
        }
        provenance.reconcile(profile.adapter, &args);
        let args = args.into_boxed_slice();
        Ok(Self {
            model: bindings.model,
            executable: bindings.executable,
            bundle: bindings.bundle,
            _artifact: bindings.artifact,
            config_root: bindings.config_root,
            environment: bindings.environment,
            args,
            effective,
            fingerprint,
            adapter: profile.adapter,
            implementation_id: profile.implementation_id.as_deref().map(Arc::from),
            placement: profile.placement,
            workspace: bindings.workspace,
            cache_binding,
            configuration: bindings.configuration,
            native_generation,
            runtime_package,
            adapter_environment,
            provenance,
            weight_placement: placement,
        })
    }

    pub(crate) fn verify_artifact_fresh(
        &self,
        deadline: std::time::Instant,
    ) -> Result<(), crate::runtime_identity::Refusal> {
        if self
            ._artifact
            .as_ref()
            .is_some_and(|artifact| artifact.verify_set().is_err())
        {
            return Err(crate::runtime_identity::Refusal {
                status: crate::runtime_identity::Status::Unqualified,
                code: "artifact_set_changed",
                message: "The retained artifact-set inputs changed.",
            });
        }
        self.verify_configuration_fresh(deadline)?;
        let current = self
            .model
            .verify_current()
            .and_then(|_| self.executable.verify_current())
            .and_then(|_| crate::identity::file_digest(self.model.path(), deadline))
            .and_then(|digest| self.model.verify_current().map(|_| digest));
        if !current.is_ok_and(|digest| digest == self.model.digest()) {
            return Err(crate::runtime_identity::Refusal {
                status: crate::runtime_identity::Status::Unqualified,
                code: "model_artifact_changed",
                message: "The retained model or executable changed, or its content identity could not be confirmed.",
            });
        }
        self.verify_configuration_fresh(deadline)
    }

    fn verify_configuration_fresh(
        &self,
        deadline: std::time::Instant,
    ) -> Result<(), crate::runtime_identity::Refusal> {
        if let Some(held) = &self.runtime_package {
            held.verify()
                .map_err(|_| crate::runtime_identity::Refusal {
                    status: crate::runtime_identity::Status::Unqualified,
                    code: "runtime_package_changed",
                    message: "The retained installed runtime package changed.",
                })?;
        }
        if let Some(generation) = &self.native_generation {
            generation
                .verify()
                .map_err(|_| crate::runtime_identity::Refusal {
                    status: crate::runtime_identity::Status::Unqualified,
                    code: "native_settings_changed",
                    message: "The retained native settings generation changed.",
                })?;
        }
        self.configuration.verify_fresh(deadline).map_err(|error| {
            crate::runtime_identity::Refusal {
                status: crate::runtime_identity::Status::Unqualified,
                code: error.code(),
                message: error.public_message(),
            }
        })
    }

    pub(crate) fn command(&self) -> Result<tokio::process::Command, Error> {
        if let Some(held) = &self.runtime_package {
            held.verify().map_err(|_| {
                Error::new(
                    "runtime_package_changed",
                    "The retained runtime package changed before execution.",
                )
            })?;
        }
        if let Some(generation) = &self.native_generation {
            generation.verify().map_err(|_| {
                Error::new(
                    "native_settings_changed",
                    "The retained native settings generation changed before execution.",
                )
            })?;
        }
        self.model
            .verify_current()
            .and_then(|_| self.executable.verify_current())
            .map_err(|_| {
                Error::new(
                    "launch_identity_changed",
                    "A retained launch file changed before execution.",
                )
            })?;
        if let Some(root) = &self.config_root {
            root.verify().map_err(|_| {
                Error::new(
                    "launch_storage_changed",
                    "The launch storage directory changed before execution.",
                )
            })?;
        }
        self.configuration
            .verify_fresh(std::time::Instant::now() + std::time::Duration::from_secs(1))
            .map_err(|error| Error::new(error.code(), error.public_message()))?;
        let mut command = tokio::process::Command::new(self.executable.path());
        command.args(&self.args);
        self.environment.apply(&mut command);
        if self.adapter.llama_server() {
            // Its default lets any web page the user opens read replies from the worker's port.
            command.env("LLAMA_ARG_CORS_ORIGINS", "localhost");
        }
        for (key, value) in &self.adapter_environment {
            let mut value = OsString::from(value);
            if (key == "LD_LIBRARY_PATH" || key == "PATH")
                && let Some(inherited) = self.environment.0.get(std::ffi::OsStr::new(key))
            {
                value.push(":");
                value.push(inherited);
            }
            command.env(key, value);
        }
        if let Some(workspace) = &self.workspace {
            command.current_dir(workspace.path());
            if self.adapter == Provider::Strata {
                command
                    .env("HOME", workspace.path())
                    .env("TMPDIR", workspace.path());
            }
            if self.adapter == Provider::Kokoros {
                command
                    .env("PIPER_ESPEAKNG_DATA_DIRECTORY", workspace.path())
                    .env("ESPEAK_DATA_PATH", workspace.path());
            }
            // trellis-server numbers its request files from 0 in every process, so workers
            // sharing a temporary directory overwrite each other's inputs and meshes.
            if matches!(
                self.adapter,
                Provider::AceStep
                    | Provider::ThinkSound
                    | Provider::Trellis
                    | Provider::OpenMoss
                    | Provider::TheNoise
            ) {
                let scratch = workspace.path().join("tmp");
                std::fs::create_dir_all(&scratch).map_err(|_| {
                    Error::new(
                        "worker_workspace",
                        "The generation worker's private temporary directory could not be created.",
                    )
                })?;
                command.env("TMPDIR", &scratch);
                if self.adapter == Provider::TheNoise {
                    command
                        .env("HOME", workspace.path())
                        .env("TORCHINDUCTOR_CACHE_DIR", scratch.join("inductor"))
                        .env("TRITON_CACHE_DIR", scratch.join("triton"));
                }
            }
        }
        Ok(command)
    }

    pub(crate) fn has_cache_binding(&self) -> bool {
        self.cache_binding
    }

    pub(crate) fn bundle(&self) -> Option<&Arc<VerifiedBundle>> {
        self.bundle.as_ref()
    }
    /// The program the worker runs as once it is up. TheNoise's launcher script replaces
    /// itself with the bundled Python beside it.
    pub(crate) fn process_executable(&self) -> PathBuf {
        process_executable(self.adapter, self.executable.path())
    }
    pub(crate) fn arguments(&self) -> &[String] {
        &self.args
    }
    pub(crate) fn effective(&self) -> Option<&LaunchOptions> {
        self.effective.as_ref()
    }
    pub(crate) fn provenance(&self) -> &crate::launch_provenance::Provenance {
        &self.provenance
    }

    pub(crate) fn weight_placement(&self) -> &crate::launch_provenance::Placement {
        &self.weight_placement
    }

    pub(crate) fn fingerprint(&self) -> &Arc<str> {
        &self.fingerprint
    }
    pub(crate) fn summary(&self) -> Summary<'_> {
        Summary {
            schema_version: 1,
            adapter_contract_version: 2,
            adapter: self.adapter,
            implementation_id: self.implementation_id.as_deref(),
            placement: self.placement,
            semantic_fingerprint: &self.fingerprint,
            filesystem_immutable: false,
            qualification: "unqualified",
            runtime_configuration: self.configuration.summary(),
            runtime_package: self.runtime_package.as_ref().map(|held| held.id()),
            artifact_set: self
                ._artifact
                .as_ref()
                .and_then(|artifact| artifact.set_id()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn a_launcher_script_is_identified_by_the_python_it_becomes() {
        let of = |adapter| process_executable(adapter, Path::new("/engine/bin/launch"));
        assert_eq!(of(Provider::TheNoise), Path::new("/engine/bin/python3"));
        assert_eq!(of(Provider::LlamaCpp), Path::new("/engine/bin/launch"));
    }

    #[test]
    fn a_saved_vllm_parser_keeps_its_pair_and_missing_ones_are_added() {
        let family: Vec<String> = [
            "--reasoning-parser",
            "qwen3",
            "--enable-auto-tool-choice",
            "--tool-call-parser",
            "hermes",
        ]
        .map(str::to_owned)
        .into();
        let flags = |saved: &[&str]| {
            let saved: Vec<String> = saved.iter().map(|value| (*value).to_owned()).collect();
            parser_entries(&family, &saved)
                .into_iter()
                .map(|entry| entry.flag)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            flags(&["--model", "{model}"]),
            [
                "--reasoning-parser",
                "--enable-auto-tool-choice",
                "--tool-call-parser"
            ]
        );
        assert_eq!(
            flags(&["--tool-call-parser=qwen3_coder"]),
            ["--reasoning-parser"]
        );
        assert!(
            flags(&[
                "--reasoning-parser",
                "deepseek_r1",
                "--enable-auto-tool-choice"
            ])
            .is_empty()
        );
    }

    #[test]
    fn service_restart_metadata_is_neither_child_authority_nor_cache_identity() {
        let capture = |generation: &str| {
            CapturedEnvironment::from_entries(
                [
                    ("INVOCATION_ID".into(), generation.into()),
                    ("NOTIFY_SOCKET".into(), "/run/manager-notification".into()),
                    ("LISTEN_PID".into(), "1234".into()),
                    (
                        "CREDENTIALS_DIRECTORY".into(),
                        "/run/manager-credentials".into(),
                    ),
                    ("GGML_TEST".into(), "stable".into()),
                ],
                None,
            )
            .unwrap()
        };
        let first = capture("first");
        assert_eq!(first.0.len(), 1);
        assert_eq!(first.digest(), capture("next").digest());
    }

    #[test]
    fn captured_environment_is_sorted_bounded_and_removes_manager_authority() {
        let entries = [
            ("PATH", "/bin"),
            ("LEMONADE_API_KEY", "secret"),
            ("LEMONADE_ADMIN_API_KEY", "secret"),
            ("LEMONADE_CLOUD_API_KEY", "secret"),
            ("JUICED_CPU_PROFILE", "/tmp/profile"),
            ("LLAMA_ARG_HOST", "0.0.0.0"),
            ("LLAMA_API_KEY", "worker-secret"),
            ("HF_TOKEN", "download-secret"),
            ("HF_HUB_CACHE", "/outside/model-cache"),
            ("LD_PRELOAD", "/outside/loader.so"),
            ("DYLD_INSERT_LIBRARIES", "/outside/loader.dylib"),
            ("ALL_PROXY", "http://outside-proxy"),
            ("GGML_TEST", "one"),
        ];
        let capture = |entries: Vec<(&str, &str)>| {
            CapturedEnvironment::from_entries(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.into(), value.into())),
                None,
            )
            .unwrap()
        };
        let first = capture(entries.to_vec());
        assert_eq!(first.0.len(), 2);
        assert_eq!(
            first.0.get(OsStr::new("GGML_TEST")),
            Some(&OsString::from("one"))
        );
        assert_eq!(
            first.digest(),
            capture(entries.into_iter().rev().collect()).digest()
        );
        assert_ne!(
            first.digest(),
            capture(vec![("PATH", "/bin"), ("GGML_TEST", "two")]).digest()
        );
        assert!(
            CapturedEnvironment::from_entries(
                [(
                    OsString::from("X"),
                    OsString::from("a".repeat(4 * 1024 * 1024))
                )],
                None
            )
            .is_err()
        );
    }
}
