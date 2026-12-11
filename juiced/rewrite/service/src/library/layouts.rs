//! Repository facts a file listing cannot show: which engine runs a repository, which files
//! make one model in repositories that hold several, and the names native clients pull by.
//! Nothing here ranks or recommends a model.

use super::{
    quant,
    resolve::{self, Role},
    valid_file, valid_repo,
};
use crate::{artifacts::ArtifactRole, engines::catalog::Engine};
use serde::Deserialize;
use std::{collections::BTreeSet, sync::OnceLock};

const SEED: &str = include_str!("known_layouts.json");
const MAX_ENTRIES: usize = 256;
const MAX_COMPANIONS: usize = 12;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownLayouts {
    pub schema_version: u32,
    pub repos: Vec<KnownRepo>,
    pub aliases: Vec<Alias>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownRepo {
    pub repo: String,
    /// Runs every model file of the repository; the file format alone would pick another.
    #[serde(default)]
    pub engine: Option<Engine>,
    #[serde(default)]
    pub sets: Vec<FileSet>,
}

/// Files that are one model only together, published as one artifact set.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileSet {
    /// The native model name, also the name a pull of the set suggests.
    pub name: String,
    pub primary: String,
    pub companions: Vec<Companion>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Companion {
    pub file: String,
    pub role: ArtifactRole,
    /// Pinned for small non-LFS files, for which the hub publishes no SHA-256.
    #[serde(default)]
    pub sha256: Option<String>,
}

/// A native model name and the repository it pulls; `file` names the model where the
/// repository holds several.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alias {
    pub name: String,
    pub repo: String,
    #[serde(default)]
    pub file: Option<String>,
}

fn model_file(file: &str) -> bool {
    let name = file.to_ascii_lowercase();
    valid_file(file)
        && [".gguf", ".bin", ".onnx", ".ort", ".safetensors"]
            .iter()
            .any(|extension| name.ends_with(extension))
}

fn name(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}

fn sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn input_role(role: ArtifactRole) -> bool {
    matches!(
        role,
        ArtifactRole::Voice
            | ArtifactRole::DraftModel
            | ArtifactRole::Denoiser
            | ArtifactRole::ExternalTensor
            | ArtifactRole::Vae
            | ArtifactRole::Encoder
            | ArtifactRole::Decoder
            | ArtifactRole::Tokenizer
            | ArtifactRole::Configuration
            | ArtifactRole::Processor
    )
}

impl FileSet {
    pub fn bundle(&self, files: &[quant::FileMeta]) -> Option<quant::Variant> {
        let companions: Vec<_> = self
            .companions
            .iter()
            .map(|companion| (companion.file.clone(), companion.role))
            .collect();
        let mut variant = quant::bundle(files, &self.primary, &companions)?;
        for file in &mut variant.files {
            if file.sha256.is_none() {
                file.sha256 = self
                    .companions
                    .iter()
                    .find(|companion| companion.file == file.path)
                    .and_then(|companion| companion.sha256.clone());
            }
        }
        Some(variant)
    }
}

impl KnownLayouts {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1
            || self.repos.is_empty()
            || self.repos.len() > MAX_ENTRIES
            || self.aliases.len() > MAX_ENTRIES
        {
            return Err("Unsupported known layouts schema".into());
        }
        let mut repos = BTreeSet::new();
        let mut names = BTreeSet::new();
        for known in &self.repos {
            let fail = |reason: &str| Err(format!("Known repository {}: {reason}", known.repo));
            if !valid_repo(&known.repo) || !repos.insert(known.repo.to_ascii_lowercase()) {
                return fail("repository must be a unique owner/name identifier");
            }
            if known.engine.is_none() && known.sets.is_empty() {
                return fail("an entry pins an engine or lists file sets");
            }
            for set in &known.sets {
                if !name(&set.name) || !names.insert(set.name.to_ascii_lowercase()) {
                    return fail("set names must be unique");
                }
                if !model_file(&set.primary) {
                    return fail("a set's primary must be a model file");
                }
                let mut files = BTreeSet::from([set.primary.as_str()]);
                if set.companions.is_empty()
                    || set.companions.len() > MAX_COMPANIONS
                    || set.companions.iter().any(|companion| {
                        !valid_file(&companion.file)
                            || !files.insert(companion.file.as_str())
                            || !input_role(companion.role)
                            || companion
                                .sha256
                                .as_deref()
                                .is_some_and(|digest| !sha256(digest))
                    })
                {
                    return fail(
                        "companions need distinct repository files with model-input roles and valid pinned digests",
                    );
                }
            }
        }
        for alias in &self.aliases {
            let fail = |reason: &str| Err(format!("Alias {}: {reason}", alias.name));
            if !name(&alias.name) || !names.insert(alias.name.to_ascii_lowercase()) {
                return fail("alias names must be unique and differ from set names");
            }
            if !valid_repo(&alias.repo) {
                return fail("repository must be an owner/name identifier");
            }
            if alias
                .file
                .as_deref()
                .is_some_and(|file| !valid_file(file) || resolve::name_role(file) != Role::Model)
            {
                return fail("an alias file must be a model file");
            }
        }
        Ok(())
    }

    pub fn repo(&self, repo: &str) -> Option<&KnownRepo> {
        self.repos
            .iter()
            .find(|known| known.repo.eq_ignore_ascii_case(repo))
    }

    pub fn engine(&self, repo: &str) -> Option<Engine> {
        self.repo(repo)?.engine
    }

    pub fn sets(&self, repo: &str) -> &[FileSet] {
        self.repo(repo).map_or(&[], |known| known.sets.as_slice())
    }

    /// The repository and model file a native name pulls.
    pub fn resolve(&self, name: &str) -> Option<(&str, Option<&str>)> {
        self.repos
            .iter()
            .flat_map(|known| known.sets.iter().map(move |set| (known, set)))
            .find(|(_, set)| set.name.eq_ignore_ascii_case(name))
            .map(|(known, set)| (known.repo.as_str(), Some(set.primary.as_str())))
            .or_else(|| {
                self.aliases
                    .iter()
                    .find(|alias| alias.name.eq_ignore_ascii_case(name))
                    .map(|alias| (alias.repo.as_str(), alias.file.as_deref()))
            })
    }

    /// The repositories whose name, set names or alias names hold every search term at a word
    /// start. Only layouts a GGUF listing can't stand for are searched: the known repositories
    /// and the aliases of non-GGUF files. Aliases of GGUF repositories exist for native names
    /// only, so a search never surfaces them as picks.
    pub fn named(&self, terms: &[String]) -> Vec<&str> {
        let repos = self.repos.iter().map(|known| {
            let sets: Vec<&str> = known.sets.iter().map(|set| set.name.as_str()).collect();
            (known.repo.as_str(), sets.join(" "))
        });
        let aliases = self
            .aliases
            .iter()
            .filter(|alias| {
                alias
                    .file
                    .as_deref()
                    .is_some_and(|file| !file.to_ascii_lowercase().ends_with(".gguf"))
            })
            .map(|alias| (alias.repo.as_str(), alias.name.clone()));
        let mut found: Vec<&str> = Vec::new();
        for (repo, names) in repos.chain(aliases) {
            let words = format!("{repo} {names}").to_ascii_lowercase();
            if !terms.is_empty()
                && terms.iter().all(|term| starts_a_word(&words, term))
                && !found.iter().any(|known| known.eq_ignore_ascii_case(repo))
            {
                found.push(repo);
            }
        }
        found
    }

    /// The set a pull of `primary` from `repo` publishes, for the name it suggests.
    pub fn set_for(&self, repo: &str, primary: &str) -> Option<&FileSet> {
        self.sets(repo).iter().find(|set| set.primary == primary)
    }

    /// The bundles `files` hold: the repository's own known sets first, then any folder laid
    /// out like a known set or like one of the layouts in [`Layout`], each primary once.
    pub fn bundles(&self, repo: &str, files: &[quant::FileMeta]) -> Vec<quant::Variant> {
        let mut bundles: Vec<quant::Variant> = self
            .sets(repo)
            .iter()
            .filter_map(|set| set.bundle(files))
            .collect();
        let found = self
            .repos
            .iter()
            .flat_map(|known| &known.sets)
            .flat_map(|set| set.relocated(files))
            .chain(Layout::all().flat_map(|layout| layout.bundles(files)));
        for bundle in found {
            if !bundles.iter().any(|known| known.primary == bundle.primary) {
                bundles.push(bundle);
            }
        }
        bundles
    }

    /// The engine that runs a bundle: the pin of the known repository whose set it is laid out
    /// like, else the engine its layout names.
    pub fn bundle_engine(&self, bundle: &quant::Variant) -> Option<Engine> {
        if bundle.roles.is_empty() {
            return None;
        }
        self.repos
            .iter()
            .filter(|known| known.engine.is_some())
            .find(|known| known.sets.iter().any(|set| set.shapes(bundle)))
            .and_then(|known| known.engine)
            .or_else(|| Layout::all().find(|layout| layout.shapes(bundle))?.engine())
    }
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

impl FileSet {
    /// Companion paths relative to the primary's folder; `None` when one lies outside it.
    fn relative(&self) -> Option<Vec<(&str, ArtifactRole)>> {
        let base = folder(&self.primary);
        self.companions
            .iter()
            .map(|companion| {
                let relative = if base.is_empty() {
                    Some(companion.file.as_str())
                } else {
                    companion
                        .file
                        .strip_prefix(base)
                        .and_then(|rest| rest.strip_prefix('/'))
                };
                relative.map(|relative| (relative, companion.role))
            })
            .collect()
    }

    /// This set's layout wherever it sits in `files`, complete only: a mirror of the known
    /// repository or a copy in another folder. Pinned digests stay with the known repository.
    fn relocated(&self, files: &[quant::FileMeta]) -> Vec<quant::Variant> {
        let Some(relative) = self.relative() else {
            return Vec::new();
        };
        let name = quant::basename(&self.primary);
        files
            .iter()
            .filter(|file| quant::basename(&file.path) == name)
            .filter_map(|file| {
                let base = folder(&file.path);
                let companions: Vec<(String, ArtifactRole)> = relative
                    .iter()
                    .map(|(path, role)| (joined(base, path), *role))
                    .collect();
                let bundle = quant::bundle(files, &file.path, &companions)?;
                bundle.complete.then_some(bundle)
            })
            .collect()
    }

    /// Whether `bundle` is this set's layout: the same primary name and companion names in
    /// the same places relative to it.
    fn shapes(&self, bundle: &quant::Variant) -> bool {
        let Some(relative) = self.relative() else {
            return false;
        };
        let base = folder(&bundle.primary);
        quant::basename(&bundle.primary) == quant::basename(&self.primary)
            && bundle.files.len() == relative.len() + 1
            && relative.iter().all(|(path, role)| {
                let path = joined(base, path);
                bundle
                    .files
                    .iter()
                    .zip(&bundle.roles)
                    .any(|(file, own)| file.path == path && own == role)
            })
    }
}

/// Model layouts an engine loads that its file names show, beyond the known sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    /// Kokoro: an ONNX model beside a `voices*.bin` voice pack. A folder with `tokens.txt` is a
    /// sherpa-onnx export, whose voice file is raw floats rather than the NumPy archive
    /// Kokoros reads.
    KokoroVoices,
    /// OpenMOSS: a GGUF backbone beside its `<name>.extras.gguf` sidecar.
    MossSidecar,
}

impl Layout {
    pub fn all() -> impl Iterator<Item = Self> {
        [Self::KokoroVoices, Self::MossSidecar].into_iter()
    }

    pub fn engine(self) -> Option<Engine> {
        Some(match self {
            Self::KokoroVoices => Engine::Kokoros,
            Self::MossSidecar => Engine::OpenMoss,
        })
    }

    fn bundles(self, files: &[quant::FileMeta]) -> Vec<quant::Variant> {
        let lower = |path: &str| quant::basename(path).to_ascii_lowercase();
        let in_folder = |path: &str, base: &str| folder(path) == base;
        match self {
            Self::KokoroVoices => files
                .iter()
                .filter(|file| lower(&file.path).ends_with(".onnx"))
                .filter_map(|model| {
                    let base = folder(&model.path);
                    let siblings = || files.iter().filter(|file| in_folder(&file.path, base));
                    if siblings().any(|file| lower(&file.path) == "tokens.txt") {
                        return None;
                    }
                    let packs: Vec<&quant::FileMeta> = siblings()
                        .filter(|file| {
                            let name = lower(&file.path);
                            name.starts_with("voices") && name.ends_with(".bin")
                        })
                        .collect();
                    let pack = match packs.as_slice() {
                        [pack] => *pack,
                        _ => {
                            // With several packs, a model pairs with the pack named for the
                            // same version: kokoro-v1.1-zh.onnx with voices-v1.1-zh.bin.
                            let model_name = lower(&model.path);
                            let stem = model_name.trim_end_matches(".onnx");
                            let version = stem.split_once('-').map(|(_, rest)| rest)?;
                            *packs.iter().find(|pack| {
                                lower(&pack.path).trim_end_matches(".bin")
                                    == format!("voices-{version}")
                            })?
                        }
                    };
                    quant::bundle(
                        files,
                        &model.path,
                        &[(pack.path.clone(), ArtifactRole::Voice)],
                    )
                })
                .collect(),
            Self::MossSidecar => files
                .iter()
                .filter(|file| {
                    let name = lower(&file.path);
                    name.ends_with(".gguf") && !name.ends_with(".extras.gguf")
                })
                .filter_map(|model| {
                    let sidecar = format!("{}.extras.gguf", model.path.strip_suffix(".gguf")?);
                    files.iter().any(|file| file.path == sidecar).then(|| {
                        quant::bundle(
                            files,
                            &model.path,
                            &[(sidecar, ArtifactRole::ExternalTensor)],
                        )
                    })?
                })
                .collect(),
        }
    }

    fn shapes(self, bundle: &quant::Variant) -> bool {
        let companion = |role: ArtifactRole, suffix: &str| {
            bundle.files.len() == 2
                && bundle.roles.get(1) == Some(&role)
                && bundle.files[1].path.to_ascii_lowercase().ends_with(suffix)
        };
        match self {
            Self::KokoroVoices => {
                bundle.primary.to_ascii_lowercase().ends_with(".onnx")
                    && companion(ArtifactRole::Voice, ".bin")
            }
            Self::MossSidecar => companion(ArtifactRole::ExternalTensor, ".extras.gguf"),
        }
    }
}

/// Whether `term`, at least three characters long, begins at a word start in `words`.
fn starts_a_word(words: &str, term: &str) -> bool {
    term.len() >= 3
        && words.match_indices(term).any(|(index, _)| {
            words[..index]
                .chars()
                .next_back()
                .is_none_or(|before| !before.is_ascii_alphanumeric())
        })
}

pub fn known() -> &'static KnownLayouts {
    static KNOWN: OnceLock<KnownLayouts> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let known: KnownLayouts =
            serde_json::from_str(SEED).expect("compiled known layouts are valid JSON");
        known
            .validate()
            .expect("compiled known layouts pass their schema check");
        known
    })
}
