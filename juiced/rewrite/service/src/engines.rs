pub mod archive;
pub mod catalog;
pub mod download;
pub mod environments;
#[cfg(test)]
mod llm_engine_tests;
#[cfg(test)]
mod media_engine_tests;
pub mod memory;
pub mod models;
#[cfg(test)]
mod rocm_runtime_tests;
#[cfg(test)]
mod speech_engine_tests;
pub mod split;
#[cfg(test)]
mod tests;
pub mod upstream;

use crate::hardware::{Availability, BackendVariant, HostReport, Inventory};
use catalog::{Build, Engine};
use serde::Serialize;
use serde_json::Value;

pub const GITHUB: &str = "https://github.com";
pub const GITHUB_API: &str = "https://api.github.com";
pub const PYPI: &str = "https://pypi.org";
/// The container registry image builds come from; only GitHub's is catalogued.
pub const REGISTRY: &str = "https://ghcr.io";

#[derive(Clone, Debug)]
pub struct ReleaseEndpoints {
    pub downloads: String,
    pub api: String,
    pub runtimes: String,
    pub vendor: String,
    /// The Python package index whose JSON API names each package's newest release.
    pub pypi: String,
    pub registry: String,
    /// The release index of the engine builds repository, read instead of its listing.
    pub engine_index: String,
    pub pinned_digests: bool,
}

impl ReleaseEndpoints {
    pub fn from_environment() -> Self {
        #[cfg(feature = "test-fixture")]
        if let Some(base) = std::env::var_os("JUICED_TEST_ENGINE_RELEASES")
            .and_then(|value| value.into_string().ok())
        {
            let base = base.trim_end_matches('/').to_owned();
            return Self {
                api: format!("{base}/api"),
                runtimes: format!("{base}/runtimes"),
                vendor: format!("{base}/vendor"),
                pypi: format!("{base}/pypi-index"),
                registry: format!("{base}/registry"),
                engine_index: format!("{base}/api/repos/{}/releases", catalog::ENGINE_BUILDS),
                downloads: base,
                pinned_digests: false,
            };
        }
        Self {
            downloads: GITHUB.into(),
            api: GITHUB_API.into(),
            runtimes: catalog::THEROCK_HOST.into(),
            vendor: catalog::ROCM_FRAMEWORKS_HOST.into(),
            pypi: PYPI.into(),
            registry: REGISTRY.into(),
            engine_index: catalog::ENGINE_BUILDS_INDEX.into(),
            pinned_digests: true,
        }
    }

    /// Where a build's companion runtime archive downloads from.
    pub fn runtime_url(&self, runtime: &catalog::Runtime) -> String {
        runtime.download_url(match runtime.host {
            catalog::RuntimeHost::Vendor => &self.runtimes,
            catalog::RuntimeHost::Github => &self.downloads,
        })
    }

    /// Where a build's archive downloads from: its GitHub release, or the vendor host for an
    /// environment published outside GitHub.
    pub fn archive_url(&self, build: &Build) -> String {
        match build.environment.map(|environment| &environment.source) {
            Some(catalog::EnvironmentSource::Vendor { path, .. }) => format!(
                "{}/{}/{}",
                self.vendor.trim_end_matches('/'),
                path,
                build.asset
            ),
            _ => build.download_url(&self.downloads),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Installed {
    pub package: String,
    pub engine: Option<Engine>,
    pub backend: Option<String>,
    pub gpu_target: Option<String>,
    pub tag: Option<String>,
    pub installed: bool,
    pub declared_host_match: bool,
}

pub fn installed_packages(inventory: &Value) -> Vec<Installed> {
    inventory["packages"]
        .as_array()
        .map(|packages| {
            packages
                .iter()
                .filter_map(|package| {
                    let release = &package["provenance"]["release"];
                    let text = |value: &Value| value.as_str().map(str::to_owned);
                    Some(Installed {
                        package: package["id"].as_str()?.to_owned(),
                        engine: package["implementation_id"]
                            .as_str()
                            .and_then(Engine::parse),
                        backend: text(&release["backend"]),
                        gpu_target: text(&release["gpu_target"]),
                        tag: text(&release["tag"]),
                        installed: package["phase"] == "installed",
                        declared_host_match: package["declared_host_match"] == true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChoiceError {
    NoUsableBackend,
    NotSelectable(String),
    NotInstalled {
        backend: String,
        gpu_target: Option<String>,
        installable: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub backend: String,
    pub package: String,
    pub gpu: bool,
    pub reason: String,
}

/// Hybrid and HRX backends are experimental and never recommended, but an operator may name
/// one once detection confirms every device it needs.
fn selectable(inventory: &Inventory, engine: Engine, backend: &str) -> bool {
    inventory.backends.iter().any(|variant| {
        variant.recipe == catalog::recipe_of(engine, backend)
            && variant.backend == backend
            && variant.backend != "system"
            && if variant.backend.starts_with("hybrid") || variant.backend == crate::hrx::BACKEND {
                variant.state == Availability::Available
            } else {
                (variant.tier == "core"
                    || (matches!(variant.tier.as_str(), "experimental" | "guest")
                        && engine.accepts_experimental()))
                    && variant.state != Availability::Unavailable
            }
    })
}

fn fallback_backend(inventory: &Inventory, engine: Engine, host: &HostReport) -> Option<String> {
    if !engine.accepts_experimental() {
        return None;
    }
    let available = |variant: &&BackendVariant| {
        variant.recipe == catalog::recipe_of(engine, &variant.backend)
            && variant.state == Availability::Available
            && selectable(inventory, engine, &variant.backend)
    };
    inventory
        .backends
        .iter()
        .filter(available)
        .find(|variant| catalog::resolve(engine, &variant.backend, host).is_ok())
        .or_else(|| inventory.backends.iter().find(available))
        .map(|variant| variant.backend.clone())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recommendation {
    pub backend: String,
    /// A higher-ranked backend skipped because no build of it is published for this host.
    pub unpublished: Option<String>,
}

/// The hardware recommendation, unless no build of it is published for this host; then the
/// best-ranked available core backend that has one.
pub fn recommended(
    engine: Engine,
    inventory: &Inventory,
    host: &HostReport,
) -> Option<Recommendation> {
    let preferred = inventory
        .recommendations
        .get(engine.recipe())
        .cloned()
        .flatten()?;
    if catalog::resolve(engine, &preferred, host).is_ok() {
        return Some(Recommendation {
            backend: preferred,
            unpublished: None,
        });
    }
    inventory
        .backends
        .iter()
        .filter(|variant| variant.recipe == engine.recipe())
        .filter_map(|variant| crate::hardware::preference(variant).map(|rank| (rank, variant)))
        .filter(|(_, variant)| catalog::resolve(engine, &variant.backend, host).is_ok())
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, variant)| Recommendation {
            backend: variant.backend.clone(),
            unpublished: Some(preferred.clone()),
        })
        // Engines with no core build (the media engines) rank nothing above; fall back to the
        // first available backend that has a published build for this host.
        .or_else(|| {
            engine
                .accepts_experimental()
                .then(|| {
                    inventory.backends.iter().find(|variant| {
                        variant.recipe == catalog::recipe_of(engine, &variant.backend)
                            && variant.state == Availability::Available
                            && catalog::resolve(engine, &variant.backend, host).is_ok()
                    })
                })
                .flatten()
                .map(|variant| Recommendation {
                    backend: variant.backend.clone(),
                    unpublished: Some(preferred.clone()),
                })
        })
        .or(Some(Recommendation {
            backend: preferred,
            unpublished: None,
        }))
}

/// Uses the host recommendation unless the operator named a backend; never substitutes a
/// lower-ranked backend because the recommended one is not installed.
pub fn choose(
    engine: Engine,
    inventory: &Inventory,
    host: &HostReport,
    installed: &[Installed],
    requested: Option<&str>,
) -> Result<Choice, ChoiceError> {
    let mut unpublished = None;
    let mut fallback = false;
    let native = requested;
    let requested = requested.map(|backend| catalog::canonical_backend(engine, backend));
    let backend = match requested {
        Some(backend) if selectable(inventory, engine, backend) => backend.to_owned(),
        Some(backend) => return Err(ChoiceError::NotSelectable(backend.to_owned())),
        None => match recommended(engine, inventory, host) {
            Some(recommendation) => {
                unpublished = recommendation.unpublished;
                recommendation.backend
            }
            None => {
                fallback = true;
                fallback_backend(inventory, engine, host).ok_or(ChoiceError::NoUsableBackend)?
            }
        },
    };
    let build = catalog::resolve(engine, &backend, host).ok();
    let candidates: Vec<_> = installed
        .iter()
        .filter(|package| {
            package.installed
                && package.declared_host_match
                && package.engine == Some(engine)
                && package.backend.as_deref() == Some(backend.as_str())
                && build.is_none_or(|build| package.gpu_target.as_deref() == build.gpu_target)
        })
        .collect();
    // The most recently installed build wins, so an upstream update or a reinstalled older
    // build takes over from the one before it.
    let selected = candidates.last().ok_or_else(|| ChoiceError::NotInstalled {
        backend: backend.clone(),
        gpu_target: build.and_then(|build| build.gpu_target.map(str::to_owned)),
        installable: build.is_some(),
    })?;
    let target = selected
        .gpu_target
        .as_deref()
        .map(|target| format!(" for {target}"))
        .unwrap_or_default();
    let basis = if let Some(native) = native.filter(|native| Some(*native) != requested) {
        format!("was requested as native {native}")
    } else if requested.is_some() {
        "was requested".to_owned()
    } else if fallback
        && inventory
            .backends
            .iter()
            .filter(|variant| {
                variant.recipe == engine.recipe()
                    && variant.state == Availability::Available
                    && selectable(inventory, engine, &variant.backend)
            })
            .count()
            > 1
    {
        "is the first available".to_owned()
    } else if fallback {
        "is the only available".to_owned()
    } else if let Some(skipped) = &unpublished {
        format!("is the recommended published (no {skipped} build matches this host)")
    } else {
        "is the recommended".to_owned()
    };
    Ok(Choice {
        reason: format!(
            "{backend} {basis} {} backend on this host; using installed package {}{target}{}.",
            engine.name(),
            selected.package,
            selected
                .tag
                .as_deref()
                .map(|tag| format!(" ({tag})"))
                .unwrap_or_default()
        ),
        gpu: !matches!(backend.as_str(), "cpu" | "npu"),
        backend,
        package: selected.package.clone(),
    })
}

#[derive(Serialize)]
pub struct Installable {
    pub engine: Engine,
    pub backend: &'static str,
    /// The build an install fetches: the newest upstream release when one is known, else
    /// the release this Juiced version was tested with.
    pub build: Option<Build>,
    /// The tested release, when `build` is a newer upstream one.
    pub tested_tag: Option<&'static str>,
    /// The upstream release `build` installs; a Python environment's engine release rather
    /// than its installer's tag.
    pub release: Option<&'static str>,
    pub upstream: Option<upstream::Update>,
    pub unresolved: Option<catalog::Unresolved>,
    pub availability: Option<Availability>,
    pub reasons: Vec<crate::hardware::Reason>,
    pub recommended: bool,
    pub installed_package: Option<String>,
}

pub fn installable(
    inventory: &Inventory,
    host: &HostReport,
    installed: &[Installed],
) -> Vec<Installable> {
    installable_offering(inventory, host, installed, &|_| None)
}

/// `installable`, offering the newer upstream release `newer` knows for a build.
pub fn installable_offering(
    inventory: &Inventory,
    host: &HostReport,
    installed: &[Installed],
    newer: &dyn Fn(&Build) -> Option<upstream::Update>,
) -> Vec<Installable> {
    let mut seen = Vec::new();
    for build in catalog::builds() {
        if !seen.contains(&(build.engine, build.backend)) {
            seen.push((build.engine, build.backend));
        }
    }
    seen.extend(catalog::UNPUBLISHED.iter().copied());
    seen.into_iter()
        .map(|(engine, backend)| {
            let resolved = catalog::resolve(engine, backend, host);
            let variant = inventory.backends.iter().find(|variant| {
                variant.recipe == catalog::recipe_of(engine, backend) && variant.backend == backend
            });
            let tested = resolved.ok();
            let update = tested.as_ref().and_then(newer);
            let build = match (&tested, &update) {
                (Some(tested), Some(update)) => Some(upstream::apply(*tested, update)),
                _ => tested,
            };
            let cpu_unsupported = resolved.err() == Some(catalog::Unresolved::CpuUnsupported);
            let mut reasons: Vec<crate::hardware::Reason> = variant
                .map(|variant| variant.reasons.clone())
                .unwrap_or_default();
            if cpu_unsupported {
                reasons.push(crate::hardware::Reason {
                    code: crate::hardware::ReasonCode::CpuInstructionsMissing,
                    message:
                        "This build needs AVX-512, which this CPU lacks. Use the Vulkan build."
                            .into(),
                });
            }
            Installable {
                engine,
                backend,
                build,
                tested_tag: update
                    .as_ref()
                    .and(tested)
                    .map(|tested| catalog::release_tag(&tested)),
                release: build.as_ref().map(catalog::release_tag),
                upstream: update,
                unresolved: resolved.err(),
                availability: if cpu_unsupported {
                    Some(Availability::Unavailable)
                } else {
                    variant.map(|variant| variant.state)
                },
                reasons,
                recommended: recommended(engine, inventory, host)
                    .is_some_and(|recommendation| recommendation.backend == backend),
                installed_package: installed
                    .iter()
                    .rev()
                    .find(|package| {
                        package.installed
                            && package.engine == Some(engine)
                            && package.backend.as_deref() == Some(backend)
                            && build.is_none_or(|build| {
                                package.gpu_target.as_deref() == build.gpu_target
                                    && package.tag.as_deref() == Some(catalog::release_tag(&build))
                            })
                            && (build.is_some()
                                || catalog::UNPUBLISHED.contains(&(engine, backend)))
                    })
                    .map(|package| package.package.clone()),
            }
        })
        .collect()
}
