//! Finds newer upstream releases of a catalog build at runtime, so engines update without a
//! Juiced release. A catalog pin names a release series by example: a newer release belongs
//! to it when its tag has the same shape (the same text around its version numbers and commit
//! hashes) and it publishes the pinned asset under the new version, with a SHA-256 digest.
//! Python environments follow their engine's PyPI package or GitHub wheel instead, and lock
//! the newer release's requirements when they install. Container image builds follow the
//! image tag that differs from the pinned one only in its final build number, and keep the
//! same layers of its manifest.

use super::catalog::{
    Build, Environment, EnvironmentSource, Image, Layer, PythonRelease, PythonUpstream, release_tag,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub published_at: String,
    pub url: String,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub bytes: u64,
    pub sha256: Option<String>,
}

/// A newer upstream release of one build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Update {
    pub tag: String,
    pub published_at: String,
    pub release_url: String,
    pub asset: String,
    pub archive_bytes: u64,
    pub sha256: String,
    /// For a Python environment: the requirements to lock and the environment's name.
    #[serde(skip)]
    pub requirements: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// For an image build: the digest and size of each layer it keeps, in catalog order.
    #[serde(skip)]
    pub layers: Option<Vec<(String, u64)>>,
}

/// An image manifest's digest and its layers' digests and sizes, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub digest: String,
    pub layers: Vec<(String, u64)>,
}

pub enum Parsed {
    /// A multi-platform index: the linux/amd64 manifest's digest.
    Index(String),
    Manifest(Vec<(String, u64)>),
}

/// The newest release of a PyPI package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PypiRelease {
    pub version: String,
    pub published_at: String,
}

/// What one upstream source currently publishes.
pub enum Listing {
    Github(Vec<Release>),
    Pypi(PypiRelease),
    /// An image repository's tags.
    Registry(Vec<String>),
}

/// Where a build's newer releases are published: a GitHub repository, a PyPI package or a
/// container image repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Github(&'static str),
    Pypi(&'static str),
    Registry(&'static str, &'static str),
}

impl Source {
    pub fn name(self) -> String {
        match self {
            Self::Github(repository) => repository.to_owned(),
            Self::Pypi(package) => format!("pypi:{package}"),
            Self::Registry(registry, repository) => format!("{registry}/{repository}"),
        }
    }
}

fn sha256_hex(value: &str) -> Option<String> {
    value
        .strip_prefix("sha256:")
        .filter(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .map(str::to_owned)
}

/// The tags of a registry's `tags/list` reply.
pub fn parse_tags(body: &[u8]) -> Option<Vec<String>> {
    let document: serde_json::Value = serde_json::from_slice(body).ok()?;
    Some(
        document["tags"]
            .as_array()?
            .iter()
            .filter_map(|tag| tag.as_str().map(str::to_owned))
            .collect(),
    )
}

/// An image index (its linux/amd64 entry) or an image manifest (its layers).
pub fn parse_manifest(body: &[u8]) -> Option<Parsed> {
    let document: serde_json::Value = serde_json::from_slice(body).ok()?;
    if let Some(manifests) = document["manifests"].as_array() {
        return manifests
            .iter()
            .find(|entry| {
                entry["platform"]["os"] == "linux" && entry["platform"]["architecture"] == "amd64"
            })
            .and_then(|entry| sha256_hex(entry["digest"].as_str()?))
            .map(Parsed::Index);
    }
    document["layers"]
        .as_array()?
        .iter()
        .map(|layer| {
            let compressed = layer["mediaType"]
                .as_str()
                .is_some_and(|kind| kind.ends_with("tar+gzip") || kind.ends_with(".tar.gzip"));
            Some((
                sha256_hex(layer["digest"].as_str()?)?,
                layer["size"]
                    .as_u64()
                    .filter(|bytes| *bytes > 0 && compressed)?,
            ))
        })
        .collect::<Option<Vec<_>>>()
        .map(Parsed::Manifest)
}

/// The newest tag that differs from the pinned one only in its final build number.
pub fn newest_tag(build: &Build, tags: &[String]) -> Option<String> {
    let number = |tag: &str| -> Option<(String, u64)> {
        let (prefix, number) = tag.rsplit_once('-')?;
        number
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| Some((prefix.to_owned(), number.parse().ok()?)))?
    };
    let (prefix, pinned) = number(build.tag)?;
    tags.iter()
        .filter_map(|tag| {
            let (series, number) = number(tag)?;
            (series == prefix && number > pinned).then_some((number, tag))
        })
        .max_by_key(|(number, _)| *number)
        .map(|(_, tag)| tag.clone())
}

/// `build` from the image tagged `tag`, when its manifest has the pinned layout.
pub fn image_update(build: &Build, tag: &str, manifest: &Manifest) -> Option<Update> {
    let image = build.image?;
    if manifest.layers.len() != image.layer_count {
        return None;
    }
    let layers = image
        .layers
        .iter()
        .map(|layer| manifest.layers.get(layer.position).cloned())
        .collect::<Option<Vec<_>>>()?;
    let name = image
        .repository
        .rsplit('/')
        .next()
        .unwrap_or(image.repository);
    Some(Update {
        tag: tag.to_owned(),
        published_at: String::new(),
        release_url: format!(
            "https://github.com/{}/pkgs/container/{name}",
            build.repository
        ),
        asset: build.asset.to_owned(),
        archive_bytes: layers.iter().map(|(_, bytes)| bytes).sum(),
        sha256: manifest.digest.clone(),
        requirements: None,
        display: None,
        layers: Some(layers),
    })
}

/// The newest page of a repository's releases (GitHub lists 30). Only the newest matching
/// release matters, and source URLs carry no query, so one default page is read.
pub fn releases_url(api: &str, repository: &str) -> String {
    format!("{}/repos/{repository}/releases", api.trim_end_matches('/'))
}

/// Where a repository's releases are listed. The engine builds repository publishes many
/// engines, so a page of GitHub's listing would hold only the busiest; its own index keeps
/// the newest releases of each.
pub fn listing_url(releases: &super::ReleaseEndpoints, repository: &str) -> String {
    if repository == super::catalog::ENGINE_BUILDS {
        releases.engine_index.clone()
    } else {
        releases_url(&releases.api, repository)
    }
}

pub fn pypi_url(index: &str, package: &str) -> String {
    format!("{}/pypi/{package}/json", index.trim_end_matches('/'))
}

/// Published releases from a GitHub releases listing, newest first, without drafts.
pub fn parse_releases(body: &[u8]) -> Option<Vec<Release>> {
    let document: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut releases: Vec<Release> = document
        .as_array()?
        .iter()
        .filter(|release| release["draft"] != true)
        .filter_map(|release| {
            Some(Release {
                tag: release["tag_name"].as_str()?.to_owned(),
                published_at: release["published_at"].as_str()?.to_owned(),
                url: release["html_url"].as_str().unwrap_or_default().to_owned(),
                prerelease: release["prerelease"] == true,
                assets: release["assets"]
                    .as_array()?
                    .iter()
                    .filter_map(|asset| {
                        Some(Asset {
                            name: asset["name"].as_str()?.to_owned(),
                            bytes: asset["size"].as_u64()?,
                            sha256: asset["digest"]
                                .as_str()
                                .and_then(|digest| digest.strip_prefix("sha256:"))
                                .filter(|digest| {
                                    digest.len() == 64
                                        && digest.bytes().all(|byte| {
                                            byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
                                        })
                                })
                                .map(str::to_owned),
                        })
                    })
                    .collect(),
            })
        })
        .collect();
    releases.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    Some(releases)
}

/// PyPI's JSON API names the newest non-prerelease version in `info.version`.
pub fn parse_pypi(body: &[u8]) -> Option<PypiRelease> {
    let document: serde_json::Value = serde_json::from_slice(body).ok()?;
    let version = document["info"]["version"].as_str()?.to_owned();
    let published_at = document["releases"][&version]
        .as_array()
        .and_then(|files| files.first())
        .and_then(|file| file["upload_time_iso_8601"].as_str())
        .unwrap_or_default()
        .to_owned();
    Some(PypiRelease {
        version,
        published_at,
    })
}

/// The parts of a tag that change from release to release: version numbers (`13035`,
/// `1.8.4`, the `0.1.5` of `moonshine0.1.5`) and commit hashes (`711e3f3`).
fn variables(tag: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for piece in tag.split(['-', '_']) {
        let range = start..start + piece.len();
        start = range.end + 1;
        let hash = piece.len() >= 7
            && piece
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            && piece.bytes().any(|byte| byte.is_ascii_digit())
            && piece.bytes().any(|byte| byte.is_ascii_alphabetic());
        if hash {
            ranges.push(range);
            continue;
        }
        let version = piece
            .bytes()
            .rposition(|byte| !(byte.is_ascii_digit() || byte == b'.'))
            .map_or(0, |position| position + 1);
        let version = range.start + version..range.end;
        if let Some(first) = tag[version.clone()]
            .bytes()
            .position(|byte| byte.is_ascii_digit())
        {
            ranges.push(version.start + first..version.end);
        }
    }
    ranges
}

fn shape(tag: &str) -> String {
    let mut shape = String::new();
    let mut position = 0;
    for range in variables(tag) {
        shape.push_str(&tag[position..range.start]);
        shape.push('#');
        position = range.end;
    }
    shape.push_str(&tag[position..]);
    shape
}

/// The pinned asset's name in the release tagged `tag`: each version part of the pinned tag,
/// where it first appears in the asset name, becomes the matching part of `tag`.
fn asset_for(build: &Build, tag: &str) -> Option<String> {
    if shape(tag) != shape(build.tag) {
        return None;
    }
    let mut asset = build.asset.to_owned();
    let mut from = 0;
    for (old, new) in variables(build.tag).into_iter().zip(variables(tag)) {
        let (old, new) = (&build.tag[old], &tag[new]);
        if let Some(found) = asset[from..].find(old) {
            let at = from + found;
            asset.replace_range(at..at + old.len(), new);
            from = at + new.len();
        }
    }
    Some(asset)
}

/// The source Juiced follows for a build, if any. Builds outside GitHub releases and Python
/// environments without an upstream have none.
pub fn source(build: &Build) -> Option<Source> {
    if let Some(image) = build.image {
        return Some(Source::Registry(image.registry, image.repository));
    }
    match build.environment {
        None if build.repository.contains('/') => Some(Source::Github(build.repository)),
        None => None,
        Some(environment) => match &environment.upstream?.source {
            PythonRelease::Pypi { package } => Some(Source::Pypi(package)),
            PythonRelease::GithubWheel { repository, .. } => Some(Source::Github(repository)),
        },
    }
}

pub fn tracks(build: &Build) -> bool {
    source(build).is_some()
}

/// The newest release, newer than the pinned one, that publishes this build's asset with a
/// digest. `None` when the pinned release is still the newest. Prereleases count only in a
/// series that marks every release as one (llama.cpp's `b` builds do).
pub fn latest(build: &Build, releases: &[Release]) -> Option<Update> {
    let series: Vec<(&Release, String)> = releases
        .iter()
        .filter_map(|release| Some((release, asset_for(build, &release.tag)?)))
        .collect();
    let stable = series.iter().any(|(release, _)| !release.prerelease);
    for (release, name) in series {
        if release.tag == build.tag {
            return None;
        }
        if stable && release.prerelease {
            continue;
        }
        let Some(asset) = release.assets.iter().find(|asset| asset.name == name) else {
            continue;
        };
        let Some(sha256) = asset.sha256.clone().filter(|_| asset.bytes > 0) else {
            continue;
        };
        return Some(Update {
            tag: release.tag.clone(),
            published_at: release.published_at.clone(),
            release_url: release.url.clone(),
            asset: name,
            archive_bytes: asset.bytes,
            sha256,
            requirements: None,
            display: None,
            layers: None,
        });
    }
    None
}

/// The newest release of `build` its source lists, when newer than the one it installs.
pub fn newer(build: &Build, listing: &Listing) -> Option<Update> {
    let python = build
        .environment
        .and_then(|environment| environment.upstream);
    match (python, listing) {
        (None, Listing::Github(releases)) if build.image.is_none() => latest(build, releases),
        (Some(upstream), Listing::Pypi(release)) => {
            let PythonRelease::Pypi { package } = upstream.source else {
                return None;
            };
            (release.version != upstream.release).then(|| Update {
                tag: release.version.clone(),
                published_at: release.published_at.clone(),
                release_url: format!("https://pypi.org/project/{package}/{}/", release.version),
                asset: build.asset.to_owned(),
                archive_bytes: build.archive_bytes,
                sha256: build.sha256.unwrap_or_default().to_owned(),
                requirements: Some(upstream.requirements.replace("{version}", &release.version)),
                display: Some(upstream.display.replace("{version}", &release.version)),
                layers: None,
            })
        }
        (Some(upstream), Listing::Github(releases)) => {
            let PythonRelease::GithubWheel { repository, asset } = upstream.source else {
                return None;
            };
            let wheel = Build {
                repository,
                tag: upstream.release,
                asset,
                environment: None,
                ..*build
            };
            let found = latest(&wheel, releases)?;
            let version = PythonUpstream::version(&found.tag);
            let url = format!(
                "https://github.com/{repository}/releases/download/{}/{}#sha256={}",
                found.tag,
                found.asset.replace('+', "%2B"),
                found.sha256
            );
            Some(Update {
                requirements: Some(
                    upstream
                        .requirements
                        .replace("{version}", version)
                        .replace("{wheel}", &url),
                ),
                display: Some(upstream.display.replace("{version}", version)),
                asset: build.asset.to_owned(),
                archive_bytes: build.archive_bytes,
                sha256: build.sha256.unwrap_or_default().to_owned(),
                ..found
            })
        }
        _ => None,
    }
}

/// Whether release `candidate` is later than `installed` in the same series: tags of the same
/// shape compare their version numbers in order. `None` when they cannot be compared.
pub fn later(candidate: &str, installed: &str) -> Option<bool> {
    if shape(candidate) != shape(installed) {
        return None;
    }
    // Commit hashes do not order releases, so only the version numbers count.
    let numbers = |tag: &str| -> Vec<u64> {
        variables(tag)
            .into_iter()
            .flat_map(|range| tag[range].split('.').map(str::to_owned).collect::<Vec<_>>())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    Some(numbers(candidate) > numbers(installed))
}

/// Whether `update` is a different release than the one `build` installs.
pub fn differs(build: &Build, update: &Update) -> bool {
    update.tag != release_tag(build)
}

/// Catalog builds hold `'static` text. Upstream names are kept once per process; there are
/// only as many as the releases Juiced installs or offers.
fn intern(value: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut names = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(name) = names.get(value) {
        return name;
    }
    let name: &'static str = Box::leak(value.to_owned().into_boxed_str());
    names.insert(name);
    name
}

/// The build as published by `update`. A Python environment keeps its uv archive and locks
/// the update's requirements at install time.
pub fn apply(build: Build, update: &Update) -> Build {
    if let (Some(image), Some(layers)) = (build.image, &update.layers) {
        return Build {
            tag: intern(&update.tag),
            archive_bytes: update.archive_bytes,
            sha256: Some(intern(&update.sha256)),
            image: Some(image_for(image, layers)),
            ..build
        };
    }
    if let (Some(environment), Some(requirements)) = (build.environment, &update.requirements) {
        return Build {
            environment: Some(environment_for(environment, update, requirements)),
            ..build
        };
    }
    Build {
        tag: intern(&update.tag),
        asset: intern(&update.asset),
        archive_bytes: update.archive_bytes,
        sha256: Some(intern(&update.sha256)),
        ..build
    }
}

/// The pinned image's layout with another manifest's layers, kept for the process.
fn image_for(pinned: &'static Image, layers: &[(String, u64)]) -> &'static Image {
    type Known = HashMap<(usize, Vec<(String, u64)>), &'static Image>;
    static IMAGES: OnceLock<Mutex<Known>> = OnceLock::new();
    let mut known = IMAGES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let key = (std::ptr::from_ref(pinned) as usize, layers.to_vec());
    if let Some(image) = known.get(&key) {
        return image;
    }
    let kept: Vec<Layer> = pinned
        .layers
        .iter()
        .zip(layers)
        .map(|(layer, (sha256, bytes))| Layer {
            position: layer.position,
            sha256: intern(sha256),
            bytes: *bytes,
            members: layer.members,
        })
        .collect();
    let image: &'static Image = Box::leak(Box::new(Image {
        registry: pinned.registry,
        repository: pinned.repository,
        layer_count: pinned.layer_count,
        layers: Box::leak(kept.into_boxed_slice()),
    }));
    known.insert(key, image);
    image
}

/// One environment per upstream release, kept for the process like interned names, since the
/// engine list offers the same update on every refresh.
fn environment_for(
    tested: &'static Environment,
    update: &Update,
    requirements: &str,
) -> &'static Environment {
    type Known = HashMap<(usize, String), &'static Environment>;
    static ENVIRONMENTS: OnceLock<Mutex<Known>> = OnceLock::new();
    let mut known = ENVIRONMENTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let key = (std::ptr::from_ref(tested) as usize, requirements.to_owned());
    if let Some(environment) = known.get(&key) {
        return environment;
    }
    let source = match &tested.source {
        EnvironmentSource::Uv {
            python,
            torch_backend,
            source,
            indexes,
            ..
        } => EnvironmentSource::Uv {
            python,
            torch_backend,
            lock: "",
            lock_sha256: "",
            source: *source,
            indexes,
            compile: Some(intern(requirements)),
        },
        _ => return tested,
    };
    let upstream = tested.upstream.map(|upstream| {
        &*Box::leak(Box::new(PythonUpstream {
            release: intern(&update.tag),
            source: match upstream.source {
                PythonRelease::Pypi { package } => PythonRelease::Pypi { package },
                PythonRelease::GithubWheel { repository, asset } => {
                    PythonRelease::GithubWheel { repository, asset }
                }
            },
            requirements: upstream.requirements,
            display: upstream.display,
        }))
    });
    let environment: &'static Environment = Box::leak(Box::new(Environment {
        version: intern(update.display.as_deref().unwrap_or(tested.version)),
        source,
        installed_bytes: tested.installed_bytes,
        upstream,
    }));
    known.insert(key, environment);
    environment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engines::catalog::{self, Engine};

    fn build(engine: Engine, backend: &str, target: Option<&str>) -> Build {
        *catalog::builds()
            .find(|build| {
                build.engine == engine && build.backend == backend && build.gpu_target == target
            })
            .unwrap()
    }

    fn release(tag: &str, published: &str, assets: &[&str]) -> Release {
        Release {
            tag: tag.into(),
            published_at: published.into(),
            url: format!("https://github.com/x/y/releases/tag/{tag}"),
            prerelease: false,
            assets: assets
                .iter()
                .map(|name| Asset {
                    name: (*name).into(),
                    bytes: 10,
                    sha256: Some("a".repeat(64)),
                })
                .collect(),
        }
    }

    #[test]
    fn later_compares_releases_of_one_series_only() {
        assert_eq!(later("llama.cpp-b13146", "llama.cpp-b13046"), Some(true));
        assert_eq!(later("llama.cpp-b13046", "llama.cpp-b13146"), Some(false));
        assert_eq!(later("llama.cpp-b13046", "llama.cpp-b13046"), Some(false));
        assert_eq!(
            later("whisper.cpp-v1.10.0", "whisper.cpp-v1.9.6"),
            Some(true)
        );
        assert_eq!(later("ik_llama.cpp-b5407", "llama.cpp-b13046"), None);
        assert_eq!(
            later("master-1213-4e1f8e1", "master-1204-682da3a"),
            Some(true)
        );
    }

    #[test]
    fn version_parts_of_tags_are_found() {
        for (tag, shaped) in [
            ("b13035", "b#"),
            ("v1.8.4", "v#"),
            ("0.4.0", "#"),
            ("master-1202-711e3f3", "master-#-#"),
            ("moonshine0.1.5", "moonshine#"),
            ("thenoise-0.18.0-rocm10.1.0", "thenoise-#-rocm#"),
            ("hrx-b148", "hrx-b#"),
            ("rocm-v0.3.2", "rocm-v#"),
            ("b21", "b#"),
        ] {
            assert_eq!(shape(tag), shaped, "{tag}");
        }
    }

    #[test]
    fn engine_builds_releases_are_followed_through_its_index_per_engine() {
        let endpoints = crate::engines::ReleaseEndpoints::from_environment();
        assert_eq!(
            listing_url(&endpoints, catalog::ENGINE_BUILDS),
            catalog::ENGINE_BUILDS_INDEX
        );
        assert_eq!(
            listing_url(&endpoints, "ggml-org/llama.cpp"),
            "https://api.github.com/repos/ggml-org/llama.cpp/releases"
        );
        let cuda = Build {
            repository: catalog::ENGINE_BUILDS,
            tag: "llama.cpp-b13046",
            asset: "llama-b13046-linux-cuda-sm_120.tar.gz",
            ..build(Engine::LlamaCpp, "vulkan", None)
        };
        let releases = [
            release(
                "whisper.cpp-v1.9.7",
                "2026-12-09T00:00:00Z",
                &["whisper-v1.9.7-linux-cuda-sm_120.tar.gz"],
            ),
            release(
                "llama.cpp-b13050",
                "2026-12-08T00:00:00Z",
                &["llama-b13050-linux-cuda-sm_120.tar.gz"],
            ),
            release("llama.cpp-b13046", "2026-12-07T00:00:00Z", &[cuda.asset]),
        ];
        let update = latest(&cuda, &releases).unwrap();
        assert_eq!(update.tag, "llama.cpp-b13050");
        assert_eq!(update.asset, "llama-b13050-linux-cuda-sm_120.tar.gz");
    }

    #[test]
    fn a_newer_release_publishes_the_same_asset_under_its_version() {
        let vulkan = build(Engine::LlamaCpp, "vulkan", None);
        let releases = [
            release(
                "llama.cpp-b13100",
                "2026-12-08T00:00:00Z",
                &["llama-b13100-bin-ubuntu-vulkan-x64.tar.gz"],
            ),
            release("llama.cpp-b13046", "2026-12-01T00:00:00Z", &[vulkan.asset]),
        ];
        let update = latest(&vulkan, &releases).unwrap();
        assert_eq!(update.tag, "llama.cpp-b13100");
        assert_eq!(update.asset, "llama-b13100-bin-ubuntu-vulkan-x64.tar.gz");
        let applied = apply(vulkan, &update);
        assert_eq!(applied.tag, "llama.cpp-b13100");
        assert_eq!(applied.sha256, Some("a".repeat(64).as_str()));
        assert_eq!(applied.gpu_target, vulkan.gpu_target);
        assert!(!differs(&applied, &update));
        assert_eq!(latest(&vulkan, &releases[1..]), None);
    }

    #[test]
    fn hashes_and_gpu_targets_keep_their_place() {
        let sd = build(Engine::StableDiffusionCpp, "cuda", Some("sm_120"));
        assert_eq!(
            asset_for(&sd, "stable-diffusion.cpp-master-1210-abc1234").unwrap(),
            "sd-master-1210-abc1234-linux-cuda-sm_120.tar.gz"
        );
        let noise = build(Engine::TheNoise, "rocm", Some("gfx1151"));
        assert_eq!(
            asset_for(&noise, "thenoise-thenoise-0.19.0-rocm10.2.0").unwrap(),
            "thenoise-0.19.0-rocm10.2.0-gfx1151-x64.tar.gz"
        );
        let futo = build(Engine::Asr4all, "cpu", None);
        assert_eq!(
            asset_for(&futo, "2026.12.20-0f1e2d3c4b5a").unwrap(),
            "futo-transcribe-2026.12.20-0f1e2d3c4b5a-linux-x86_64.tar.gz"
        );
        let mistral = build(Engine::MistralRs, "cuda", Some("sm_120"));
        assert_eq!(
            asset_for(&mistral, "mistral.rs-v0.10.0").unwrap(),
            mistral.asset
        );
        assert_eq!(asset_for(&mistral, "nightly"), None);
    }

    #[test]
    fn releases_without_the_asset_or_a_digest_are_skipped() {
        let cpu = build(Engine::LlamaCpp, "cpu", None);
        let mut undigested = release(
            "llama.cpp-b13102",
            "2026-12-09T00:00:00Z",
            &["llama-b13102-bin-ubuntu-x64.tar.gz"],
        );
        undigested.assets[0].sha256 = None;
        let releases = [
            undigested,
            release(
                "llama.cpp-b13101",
                "2026-12-08T12:00:00Z",
                &["llama-b13101-bin-win-x64.zip"],
            ),
            release("other-7", "2026-12-08T06:00:00Z", &["llama-other-7.tar.gz"]),
            release(
                "llama.cpp-b13100",
                "2026-12-08T00:00:00Z",
                &["llama-b13100-bin-ubuntu-x64.tar.gz"],
            ),
        ];
        assert_eq!(latest(&cpu, &releases).unwrap().tag, "llama.cpp-b13100");
    }

    #[test]
    fn listings_drop_drafts_and_sort_newest_first() {
        let body = serde_json::json!([
            {"tag_name": "b2", "published_at": "2026-12-02T00:00:00Z", "html_url": "u2", "draft": true, "prerelease": false, "assets": []},
            {"tag_name": "b1", "published_at": "2026-12-01T00:00:00Z", "html_url": "u1", "draft": false, "prerelease": false,
             "assets": [{"name": "a", "size": 4, "digest": format!("sha256:{}", "b".repeat(64))}, {"name": "c", "size": 4, "digest": null}]},
            {"tag_name": "b3", "published_at": "2026-12-03T00:00:00Z", "html_url": "u3", "draft": false, "prerelease": true, "assets": []},
        ]);
        let releases = parse_releases(body.to_string().as_bytes()).unwrap();
        assert_eq!(
            releases
                .iter()
                .map(|release| (release.tag.as_str(), release.prerelease))
                .collect::<Vec<_>>(),
            [("b3", true), ("b1", false)]
        );
        assert_eq!(
            releases[1].assets[0].sha256.as_deref(),
            Some("b".repeat(64).as_str())
        );
        assert_eq!(releases[1].assets[1].sha256, None);
    }

    #[test]
    fn prereleases_count_only_in_a_series_without_stable_releases() {
        // ggml-org marks every b-tag a prerelease beside its stable v-tags.
        let cpu = Build {
            repository: "ggml-org/llama.cpp",
            tag: "b13035",
            asset: "llama-b13035-bin-ubuntu-x64.tar.gz",
            ..build(Engine::LlamaCpp, "cpu", None)
        };
        let prerelease = |tag: &str, published: &str| Release {
            prerelease: true,
            ..release(
                tag,
                published,
                &[&format!("llama-{tag}-bin-ubuntu-x64.tar.gz")],
            )
        };
        let mut other_series = release("v1.1.1", "2026-12-08T12:00:00Z", &["llama-v1.1.1.tar.gz"]);
        other_series.prerelease = false;
        let builds = [
            prerelease("b13101", "2026-12-09T00:00:00Z"),
            other_series,
            prerelease("b13100", "2026-12-08T00:00:00Z"),
        ];
        assert_eq!(latest(&cpu, &builds).unwrap().tag, "b13101");
        let mut stable = release(
            "b13100",
            "2026-12-08T00:00:00Z",
            &["llama-b13100-bin-ubuntu-x64.tar.gz"],
        );
        stable.prerelease = false;
        let mixed = [prerelease("b13101", "2026-12-09T00:00:00Z"), stable];
        assert_eq!(latest(&cpu, &mixed).unwrap().tag, "b13100");
    }

    #[test]
    fn each_build_follows_its_engine_project_and_vendor_hosts_are_not_followed() {
        assert_eq!(
            source(&build(Engine::Vllm, "cuda", None)),
            Some(Source::Pypi("vllm"))
        );
        assert_eq!(
            source(&build(Engine::ExLlamaV3, "rocm", Some("gfx1150"))),
            Some(Source::Github("turboderp-org/exllamav3"))
        );
        assert_eq!(
            source(&build(Engine::LlamaCpp, "vulkan", None)),
            Some(Source::Github(catalog::ENGINE_BUILDS))
        );
        assert!(!tracks(&build(Engine::Vllm, "rocm", Some("gfx1150"))));
    }

    #[test]
    fn a_newer_pypi_release_locks_its_version_at_install() {
        let cuda = build(Engine::Vllm, "cuda", None);
        let body = serde_json::json!({"info": {"version": "0.35.1"}, "releases": {"0.35.1": [{"upload_time_iso_8601": "2026-12-09T10:00:00.000000Z"}]}});
        let release = parse_pypi(body.to_string().as_bytes()).unwrap();
        assert_eq!(release.published_at, "2026-12-09T10:00:00.000000Z");
        let update = newer(&cuda, &Listing::Pypi(release.clone())).unwrap();
        assert_eq!(update.tag, "0.35.1");
        assert_eq!(update.release_url, "https://pypi.org/project/vllm/0.35.1/");
        assert_eq!(
            update.requirements.as_deref(),
            Some("vllm==0.35.1\nziglang==0.17.1\n")
        );
        let applied = apply(cuda, &update);
        assert_eq!(applied.tag, cuda.tag);
        assert_eq!(applied.asset, cuda.asset);
        assert_eq!(release_tag(&applied), "0.35.1");
        let environment = applied.environment.unwrap();
        assert_eq!(environment.version, "vllm 0.35.1 (CUDA 13.0)");
        assert!(environment.pin().starts_with("uv-compiled:3.12.16:cu130:"));
        assert!(std::ptr::eq(
            environment,
            apply(cuda, &update).environment.unwrap()
        ));
        assert!(!differs(&applied, &update));
        let same = PypiRelease {
            version: "0.34.0".into(),
            ..release
        };
        assert_eq!(newer(&cuda, &Listing::Pypi(same)), None);
    }

    #[test]
    fn a_newer_wheel_release_is_locked_by_its_digest() {
        let rocm = build(Engine::ExLlamaV3, "rocm", Some("gfx1151"));
        let releases = [release(
            "v1.8.0",
            "2026-12-10T00:00:00Z",
            &[
                "exllamav3-1.8.0+cu132.torch2.11.0-cp312-cp312-linux_x86_64.whl",
                "exllamav3-1.8.0+rocm10.0.torch2.13.0-cp312-cp312-linux_x86_64.whl",
            ],
        )];
        let update = newer(&rocm, &Listing::Github(releases.to_vec())).unwrap();
        assert_eq!(update.tag, "v1.8.0");
        let requirements = update.requirements.as_deref().unwrap();
        assert!(requirements.contains(&format!(
            "exllamav3 @ https://github.com/turboderp-org/exllamav3/releases/download/v1.8.0/exllamav3-1.8.0%2Brocm10.0.torch2.13.0-cp312-cp312-linux_x86_64.whl#sha256={}\n",
            "a".repeat(64)
        )));
        assert!(requirements.starts_with(
            "torch==2.13.0+rocm10.0.0\namd-torch-device-gfx1151==2.13.0+rocm10.0.0\n"
        ));
        assert_eq!(
            update.display.as_deref(),
            Some("exllamav3 1.8.0 + TabbyAPI 5a9afb16 (ROCm 10.0, gfx1151)")
        );
        let torch_changed = [release(
            "v1.8.0",
            "2026-12-10T00:00:00Z",
            &["exllamav3-1.8.0+rocm10.1.torch2.14.0-cp312-cp312-linux_x86_64.whl"],
        )];
        assert_eq!(newer(&rocm, &Listing::Github(torch_changed.to_vec())), None);
    }

    #[test]
    fn an_image_follows_its_series_build_number_and_keeps_the_same_layers() {
        let cuda = build(Engine::IkLlamaCpp, "cuda", Some("sm_120"));
        assert_eq!(
            source(&cuda),
            Some(Source::Registry("ghcr.io", "ikawrakow/ik-llama-cpp"))
        );
        let tags: Vec<String> = [
            "cu13-server-5325",
            "cu13-server-5400",
            "cu12-server-5500",
            "cu13-swap-5600",
            "cu13-server-5401-ab12cd3",
            "cu13-server",
        ]
        .map(str::to_owned)
        .into();
        assert_eq!(
            newest_tag(&cuda, &tags).as_deref(),
            Some("cu13-server-5400")
        );
        assert_eq!(newest_tag(&cuda, &tags[..1]), None);
        let digest = |n: u8| format!("{n:02x}").repeat(32);
        let manifest = Manifest {
            digest: digest(0xee),
            layers: (0..14u8).map(|n| (digest(n), 100 + u64::from(n))).collect(),
        };
        let update = image_update(&cuda, "cu13-server-5400", &manifest).unwrap();
        assert_eq!(update.sha256, digest(0xee));
        assert_eq!(update.archive_bytes, 102 + 106 + 112 + 113);
        let updated = apply(cuda, &update);
        assert_eq!(updated.tag, "cu13-server-5400");
        let image = updated.image.unwrap();
        assert_eq!(
            image
                .layers
                .iter()
                .map(|layer| (layer.position, layer.sha256))
                .collect::<Vec<_>>(),
            [2, 6, 12, 13]
                .map(|n| (n, digest(n as u8)))
                .map(|(n, d)| (n, &*d.leak()))
        );
        assert!(image.layers[1].keeps(std::path::Path::new(
            "usr/local/cuda-13.2/targets/x86_64-linux/lib/libcublasLt.so.13"
        )));
        assert!(!image.layers[1].keeps(std::path::Path::new("usr/lib/libcufft.so.12")));
        let mut moved = manifest.clone();
        moved.layers.pop();
        assert_eq!(image_update(&cuda, "cu13-server-5400", &moved), None);
    }

    #[test]
    fn manifests_name_their_amd64_image_and_its_gzip_layers() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let index = serde_json::json!({"manifests": [
            {"digest": format!("sha256:{}", "b".repeat(64)), "platform": {"os": "unknown", "architecture": "unknown"}},
            {"digest": digest, "platform": {"os": "linux", "architecture": "amd64"}},
        ]});
        assert!(matches!(
            parse_manifest(index.to_string().as_bytes()),
            Some(Parsed::Index(found)) if found == "a".repeat(64)
        ));
        let manifest = serde_json::json!({"layers": [
            {"digest": digest, "size": 5, "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip"},
        ]});
        assert!(matches!(
            parse_manifest(manifest.to_string().as_bytes()),
            Some(Parsed::Manifest(layers)) if layers == [("a".repeat(64), 5)]
        ));
        let zstd = serde_json::json!({"layers": [
            {"digest": digest, "size": 5, "mediaType": "application/vnd.oci.image.layer.v1.tar+zstd"},
        ]});
        assert!(parse_manifest(zstd.to_string().as_bytes()).is_none());
        assert_eq!(
            parse_tags(br#"{"name":"x","tags":["a","b"]}"#),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
    }
}
