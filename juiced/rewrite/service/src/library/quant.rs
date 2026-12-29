const SEPARATORS: &[u8] = b"-._/";

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileMeta {
    pub path: String,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    /// The git blob id the hub reports for a file stored outside LFS, which has no SHA-256.
    pub blob: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Variant {
    pub label: Option<String>,
    pub primary: String,
    pub files: Vec<FileMeta>,
    pub parts: u32,
    pub complete: bool,
    /// Per-file artifact-set roles for companion bundles; empty for single files and splits.
    pub roles: Vec<crate::artifacts::ArtifactRole>,
    /// Artifact-set member names when they differ from the repository basenames.
    pub names: Vec<String>,
    pub checkpoint: Option<super::checkpoint::Kind>,
    /// The commit of a variant published on another branch than the repository default.
    pub revision: Option<String>,
    /// A missing part of the name series that a separate table file fills; its chosen file is
    /// in `files`.
    pub table: Option<TableSlot>,
    /// Vision projectors this variant can run with, best match first; none are in `files`.
    pub projectors: Vec<FileMeta>,
    /// Why the variant can't be downloaded and run as published.
    pub unsupported: Option<&'static str>,
    /// Whether the model carries an MTP head; `None` until a header or name says.
    pub mtp: Option<bool>,
    /// The tensor tables of every model file, summed, once each was read in full.
    pub tensors: Option<crate::tensors::TensorStats>,
    /// Separate drafter files this variant can draft with, best match first; none are in
    /// `files` until a pull chooses one.
    pub drafters: Vec<Drafter>,
    /// The drafter a pull adds unless told otherwise: `None` when the repository offers
    /// drafters of several kinds, or only MTP sidecars beside a model that may carry its own head.
    pub default_drafter: Option<usize>,
    /// What the primary file's header says it is, once read.
    pub header: Option<ModelHeader>,
}

/// A model file's architecture and whether it is a language model: llama.cpp loads a model
/// only when its header carries `<architecture>.context_length`. An `encoder` (attention not
/// causal) reads text but writes none, as a reranker or an embedding model does.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ModelHeader {
    pub architecture: String,
    pub language: bool,
    pub encoder: bool,
    pub pooling: Option<u64>,
}

/// How llama.cpp drafts with a separate drafter file: the `--spec-type` it needs.
#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DraftKind {
    Mtp,
    Dflash,
    Eagle3,
}

impl DraftKind {
    pub fn spec_type(self) -> &'static str {
        match self {
            Self::Mtp => "draft-mtp",
            Self::Dflash => "draft-dflash",
            Self::Eagle3 => "draft-eagle3",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Mtp => "mtp",
            Self::Dflash => "dflash",
            Self::Eagle3 => "eagle3",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Drafter {
    pub file: FileMeta,
    pub kind: DraftKind,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TableSlot {
    /// The 1-based part of the series the table fills.
    pub part: u32,
    pub parts: u32,
    /// Files of one tensor set at different precisions, highest precision first.
    pub candidates: Vec<FileMeta>,
}

impl Variant {
    /// Bytes of the files the model's layers load from: the series parts, not a table part
    /// or a projector.
    pub fn model_bytes(&self) -> Option<u64> {
        let table = self.table_file().map(|file| file.path.as_str());
        self.files
            .iter()
            .filter(|file| Some(file.path.as_str()) != table)
            .try_fold(0u64, |total, file| total.checked_add(file.bytes?))
    }
    pub fn table_file(&self) -> Option<&FileMeta> {
        let table = self.table.as_ref()?;
        self.files
            .iter()
            .find(|file| table.candidates.iter().any(|known| known.path == file.path))
    }
    pub fn bytes(&self) -> Option<u64> {
        self.files
            .iter()
            .try_fold(0u64, |total, file| total.checked_add(file.bytes?))
    }
    /// Every file has a size and either a published SHA-256 or, for a small file kept outside
    /// LFS, a git blob id the pull checks before it learns the SHA-256.
    pub fn verifiable(&self) -> bool {
        self.complete
            && self.files.iter().all(|file| {
                file.bytes.is_some_and(|bytes| bytes > 0)
                    && (file.sha256.is_some()
                        || (file.blob.is_some()
                            && file
                                .bytes
                                .is_some_and(|bytes| bytes <= super::checkpoint::SMALL_FILE_BYTES)))
            })
    }
}

/// Files a listing keeps: weights the resolver classifies and the companions a catalog bundle
/// may name.
pub fn is_listed_file(path: &str) -> bool {
    let name = basename(path).to_ascii_lowercase();
    name.ends_with(".gguf")
        || (name.starts_with("ggml-") && name.ends_with(".bin"))
        || super::resolve::byte_split(path).is_some()
        || name.ends_with(".onnx")
        || name.ends_with(".ort")
        || name.ends_with(".safetensors")
        || name.ends_with(".bin")
        || matches!(
            name.as_str(),
            "streaming_config.json" | "tokenizer.json" | "tokens.txt"
        )
}

pub fn bundle(
    files: &[FileMeta],
    primary: &str,
    companions: &[(String, crate::artifacts::ArtifactRole)],
) -> Option<Variant> {
    let find = |path: &str| files.iter().find(|file| file.path == path).cloned();
    let mut members = vec![find(primary)?];
    let mut roles = vec![crate::artifacts::ArtifactRole::Model];
    let mut complete = true;
    for (path, role) in companions {
        match find(path) {
            Some(file) => {
                members.push(file);
                roles.push(*role);
            }
            None => complete = false,
        }
    }
    let label = label_for(primary).or_else(|| {
        let extension = basename(primary).rsplit_once('.')?.1;
        (!extension.is_empty() && extension.len() <= 16).then(|| extension.to_ascii_uppercase())
    });
    Some(Variant {
        label,
        primary: primary.to_owned(),
        files: members,
        parts: 1,
        complete,
        roles,
        ..Variant::default()
    })
}

pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The quantization a label builds on: unsloth's dynamic `UD-` builds and `_XL` mixes keep
/// their base preset's main tensor type, so `UD-Q6_K_XL` compares as `Q6_K`.
pub fn base_label(label: &str) -> String {
    let label = label.to_ascii_uppercase();
    let label = label
        .strip_prefix("UD-")
        .or_else(|| label.strip_prefix("UD_"))
        .unwrap_or(&label);
    label
        .strip_suffix("_XXL")
        .or_else(|| label.strip_suffix("_XL"))
        .unwrap_or(label)
        .to_owned()
}

pub fn quant_label(name: &str) -> Option<String> {
    quant_span(name).map(|(start, end)| name[start..end].to_ascii_uppercase())
}

/// The byte range of the first quantization token in `name`.
pub fn quant_span(name: &str) -> Option<(usize, usize)> {
    let upper = name.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    for start in 0..bytes.len() {
        if start > 0 && !SEPARATORS.contains(&bytes[start - 1]) {
            continue;
        }
        for end in candidates(bytes, start) {
            if end == bytes.len() || SEPARATORS.contains(&bytes[end]) {
                return Some((start, end));
            }
        }
    }
    None
}

fn candidates(bytes: &[u8], start: usize) -> Vec<usize> {
    let mut ends = Vec::new();
    let rest = &bytes[start..];
    if rest.starts_with(b"UD-") || rest.starts_with(b"UD_") {
        core(bytes, start + 3, &mut ends);
    }
    core(bytes, start, &mut ends);
    ends
}

fn digits(bytes: &[u8], at: usize) -> Option<usize> {
    let count = bytes[at.min(bytes.len())..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    (count > 0).then_some(at + count)
}

fn literal(bytes: &[u8], at: usize, text: &[u8]) -> Option<usize> {
    bytes
        .get(at..)
        .filter(|rest| rest.starts_with(text))
        .map(|_| at + text.len())
}

fn suffix(bytes: &[u8], at: usize, options: &[&[u8]]) -> Vec<usize> {
    let Some(after) = literal(bytes, at, b"_") else {
        return Vec::new();
    };
    let mut ends: Vec<usize> = options
        .iter()
        .filter_map(|option| literal(bytes, after, option))
        .collect();
    ends.sort_unstable_by(|left, right| right.cmp(left));
    ends
}

fn core(bytes: &[u8], at: usize, ends: &mut Vec<usize>) {
    if let Some(end) = literal(bytes, at, b"NVFP4").or_else(|| literal(bytes, at, b"F8_E4M3")) {
        ends.push(end);
        return;
    }
    if let Some(after) = literal(bytes, at, b"MXFP").and_then(|at| digits(bytes, at)) {
        if let Some(moe) = literal(bytes, after, b"_MOE") {
            ends.push(moe);
        }
        ends.push(after);
        return;
    }
    if let Some(end) = literal(bytes, at, b"BF16")
        .or_else(|| literal(bytes, at, b"F16"))
        .or_else(|| literal(bytes, at, b"F32"))
    {
        ends.push(end);
        return;
    }
    if let Some(after) = literal(bytes, at, b"IQ").and_then(|at| digits(bytes, at)) {
        ends.extend(suffix(
            bytes,
            after,
            &[b"XXS", b"XS", b"NL", b"M", b"S", b"L"],
        ));
        ends.push(after);
        return;
    }
    let Some(after) = literal(bytes, at, b"Q").and_then(|at| digits(bytes, at)) else {
        return;
    };
    let mut minor = Vec::new();
    if let Some(end) = literal(bytes, after, b"_").and_then(|at| {
        bytes
            .get(at)
            .filter(|byte| byte.is_ascii_digit())
            .map(|_| at + 1)
    }) {
        minor.push(end);
    }
    minor.push(after);
    for position in minor {
        let mut kinds = Vec::new();
        if let Some(end) = literal(bytes, position, b"_K") {
            kinds.push(end);
        }
        kinds.push(position);
        for kind in kinds {
            ends.extend(suffix(bytes, kind, &[b"XXL", b"XL", b"M", b"S", b"L"]));
            ends.push(kind);
        }
    }
}

pub fn split_part(path: &str) -> Option<(&str, u32, u32)> {
    let name = basename(path);
    let stem_length = name
        .len()
        .checked_sub(5)
        .filter(|length| name.as_bytes()[*length..].eq_ignore_ascii_case(b".gguf"))?;
    let stem = &name[..stem_length];
    let marker = stem.len().checked_sub(15)?;
    let tail = &stem.as_bytes()[marker..];
    if tail[0] != b'-'
        || &tail[6..10] != b"-of-"
        || !tail[1..6].iter().all(u8::is_ascii_digit)
        || !tail[10..15].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let index: u32 = stem[marker + 1..marker + 6].parse().ok()?;
    let total: u32 = stem[marker + 10..].parse().ok()?;
    if index == 0 || total == 0 || index > total {
        return None;
    }
    let prefix = path.len() - name.len() + marker;
    Some((&path[..prefix], index, total))
}

pub(super) fn label_for(path: &str) -> Option<String> {
    quant_label(basename(path)).or_else(|| quant_label(path))
}
