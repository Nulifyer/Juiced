//! Compares release tags and reads container image manifests.

use super::catalog::{Build, Image, Layer};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{Mutex, OnceLock},
};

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

/// `build` with the layers and digest of its image's published manifest, when that manifest
/// has the pinned layout.
pub fn from_manifest(build: Build, manifest: &Manifest) -> Option<Build> {
    let image = build.image?;
    if manifest.layers.len() != image.layer_count {
        return None;
    }
    let layers = image
        .layers
        .iter()
        .map(|layer| manifest.layers.get(layer.position).cloned())
        .collect::<Option<Vec<_>>>()?;
    Some(Build {
        archive_bytes: layers.iter().map(|(_, bytes)| bytes).sum(),
        sha256: Some(intern(&manifest.digest)),
        image: Some(image_for(image, &layers)),
        ..build
    })
}

/// Whether a build installed from release `installed` should move to this version of Juiced's
/// `pinned` release. A release later than the pinned one stays.
pub fn behind(pinned: &str, installed: &str) -> bool {
    pinned != installed && later(pinned, installed) != Some(false)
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

/// Whether release `candidate` is later than `installed` in the same series: tags of the same
/// shape compare their version numbers in order. `None` when they cannot be compared.
fn later(candidate: &str, installed: &str) -> Option<bool> {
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

/// Catalog builds hold `'static` text. Names read at runtime are kept once per process.
pub(super) fn intern(value: &str) -> &'static str {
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
    fn a_build_is_behind_an_older_or_differently_named_release_but_not_a_later_one() {
        assert!(behind("llama.cpp-b13800", "llama.cpp-b13729"));
        assert!(behind("llama.cpp-b13800", "b13729"));
        assert!(!behind("llama.cpp-b13800", "llama.cpp-b13800"));
        assert!(!behind("llama.cpp-b13800", "llama.cpp-b13900"));
        assert!(behind(
            "stable-diffusion.cpp-master-1352-400a530",
            "stable-diffusion.cpp-master-1221-9e2415c"
        ));
        assert!(!behind("0.34.0", "0.35.1"));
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
    fn a_published_manifest_fills_the_pinned_layers() {
        let cuda = build(Engine::IkLlamaCpp, "cuda", Some("sm_120"));
        let digest = |n: u8| format!("{n:02x}").repeat(32);
        let manifest = Manifest {
            digest: digest(0xee),
            layers: (0..14u8).map(|n| (digest(n), 100 + u64::from(n))).collect(),
        };
        let updated = from_manifest(cuda, &manifest).unwrap();
        assert_eq!(updated.sha256, Some(&*digest(0xee).leak()));
        assert_eq!(updated.archive_bytes, 102 + 106 + 112 + 113);
        assert_eq!(updated.tag, cuda.tag);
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
        assert!(from_manifest(cuda, &moved).is_none());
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
    }
}
