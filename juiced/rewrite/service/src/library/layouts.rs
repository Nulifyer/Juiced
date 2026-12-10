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
