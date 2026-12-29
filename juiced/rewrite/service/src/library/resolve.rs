//! One role for every GGUF file in a repository or folder, from its header when one was read
//! and from its name and place otherwise, and the variants those roles make.

use super::listing;
use super::quant::{self, DraftKind, Drafter, FileMeta, TableSlot, Variant};
use crate::profiles::GgufEvidence;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Headers read so far, by repository-relative path.
pub type Headers = BTreeMap<String, GgufEvidence>;

/// Header reads one repository opening may ask for. A read stops at the tokenizer, a few
/// hundred bytes for a later split part, so a repository with a table part per quant and
/// a dozen companions still settles in one opening.
pub const MAXIMUM_HEADER_READS: usize = 96;
/// Weights above this many bits per weight are unquantized exports, not a default.
const DEFAULT_MAXIMUM_BITS: f64 = 8.5;
/// File bytes also hold the header and tensors kept at 16 or 32 bits, so an 8.5-bit Q8_0
/// measures up to about 9.4 bits per weight while a 16-bit export never measures under 15.
const MEASURED_SLACK_BITS: f64 = 1.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Model,
    SplitPart,
    Projector,
    MtpSidecar,
    Drafter,
    Imatrix,
    Adapter,
    TablePart,
    ByteSplit,
    /// Could be a model or a part that fills another model's series; only its header tells.
    Pending,
    Other,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Model => "model",
            Self::SplitPart => "shard",
            Self::Projector => "projector",
            Self::MtpSidecar | Self::Drafter => "drafter",
            Self::Imatrix => "imatrix",
            Self::Adapter => "adapter",
            Self::TablePart => "table",
            Self::ByteSplit => "byte_split",
            Self::Pending => "pending",
            Self::Other => "other",
        }
    }
}

/// `(stem, part, parts)` of a raw byte split such as `model.Q4_K_M.gguf.part1of3`, which must
/// be joined before any engine can read it.
pub fn byte_split(path: &str) -> Option<(&str, u32, u32)> {
    let name = quant::basename(path);
    let lower = name.to_ascii_lowercase();
    let marker = lower.rfind(".gguf.part")?;
    let (part, parts) = lower[marker + 10..].split_once("of")?;
    let digits = |text: &str| {
        !text.is_empty() && text.len() <= 3 && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !digits(part) || !digits(parts) {
        return None;
    }
    let (part, parts): (u32, u32) = (part.parse().ok()?, parts.parse().ok()?);
    (part >= 1 && part <= parts && parts > 1).then(|| (&name[..marker], part, parts))
}

fn in_folder(path: &str, folder: &str) -> bool {
    path.split('/')
        .rev()
        .skip(1)
        .any(|segment| segment.eq_ignore_ascii_case(folder))
}

/// The role a file's name and place give it.
pub fn name_role(path: &str) -> Role {
    if byte_split(path).is_some() {
        return Role::ByteSplit;
    }
    let name = quant::basename(path).to_ascii_lowercase();
    if !name.ends_with(".gguf") {
        return if name.starts_with("ggml-") && name.ends_with(".bin") {
            Role::Model
        } else {
            Role::Other
        };
    }
    if name.contains("imatrix") {
        Role::Imatrix
    } else if name.contains("mmproj") {
        Role::Projector
    } else if ["dflash-", "dspark-", "eagle3-"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || name == "dflash.gguf"
    {
        Role::Drafter
    } else if name.starts_with("mtp-") || name.contains("-mtp-ud-") || in_folder(path, "mtp") {
        Role::MtpSidecar
    } else if quant::split_part(path).is_some() {
        Role::SplitPart
    } else {
        Role::Model
    }
}

/// The role of one file: what its header says when it was read, its name otherwise.
pub fn role(path: &str, header: Option<&GgufEvidence>) -> Role {
    let named = name_role(path);
    let Some(header) = header else {
        return named;
    };
    if matches!(named, Role::ByteSplit | Role::Other) {
        return named;
    }
    match header.general_type.as_deref() {
        Some("imatrix") => return Role::Imatrix,
        Some("adapter") => return Role::Adapter,
        Some("mmproj") => return Role::Projector,
        _ => {}
    }
    match header.architecture.as_deref() {
        Some("clip") => Role::Projector,
        Some("dflash") => Role::Drafter,
        None if header.split_no.is_some_and(|part| part > 0) => {
            if quant::split_part(path).is_some() {
                Role::SplitPart
            } else {
                Role::TablePart
            }
        }
        // Image GGUFs often declare no architecture; the image path decides what runs them.
        None => named,
        Some(_) if matches!(named, Role::MtpSidecar | Role::Drafter) => named,
        Some(_) if quant::split_part(path).is_some() => Role::SplitPart,
        Some(_) => Role::Model,
    }
}

/// Every file's role. A lone model-named GGUF in a repository with a name series missing
/// parts may be the table that fills it, so without its header it is pending until a header
/// pass has `settled` the repository; a file that pass could not read is then taken by its name.
pub fn roles(files: &[FileMeta], headers: &Headers, settled: bool) -> Vec<Role> {
    let incomplete = !settled && !missing_series(files).is_empty();
    let kin = kin_headers(files, headers);
    files
        .iter()
        .map(|file| {
            let header = headers.get(&file.path);
            let borrowed = header
                .is_none()
                .then(|| kin_header(&file.path, &kin))
                .flatten()
                .map(|kin| role(&file.path, Some(kin)))
                .filter(|role| matches!(role, Role::Projector | Role::Drafter | Role::Imatrix));
            if let Some(borrowed) = borrowed {
                return borrowed;
            }
            match role(&file.path, header) {
                Role::Model
                    if header.is_none()
                        && incomplete
                        && quant::basename(&file.path)
                            .to_ascii_lowercase()
                            .ends_with(".gguf") =>
                {
                    Role::Pending
                }
                other => other,
            }
        })
        .collect()
}

/// Name series (prefix, parts) that lack at least one part.
fn missing_series(files: &[FileMeta]) -> Vec<(String, u32)> {
    let mut series: BTreeMap<(String, u32), BTreeSet<u32>> = BTreeMap::new();
    for file in files {
        if let Some((prefix, part, parts)) = quant::split_part(&file.path) {
            series
                .entry((prefix.to_owned(), parts))
                .or_default()
                .insert(part);
        }
    }
    series
        .into_iter()
        .filter(|((_, parts), present)| present.len() < *parts as usize)
        .map(|(key, _)| key)
        .collect()
}

/// The name series of a lone model-named GGUF: its folder and stem without the quantization
/// token, so `X-Q4_K_M.gguf` and `X-Q8_0.gguf` share one while `X-Encoder-F16.gguf` and
/// `X-DFlash2-BF16.gguf` each have their own. `None` for any other file.
fn lone_series(path: &str) -> Option<String> {
    if name_role(path) != Role::Model
        || !quant::basename(path)
            .to_ascii_lowercase()
            .ends_with(".gguf")
    {
        return None;
    }
    let stem = series_stem(quant::basename(path));
    let stem = match quant::quant_span(stem) {
        Some((start, end)) => format!("{}\u{0}{}", &stem[..start], &stem[end..]),
        None => stem.to_owned(),
    };
    Some(format!("{}/{}", directory(path), stem).to_ascii_lowercase())
}

/// One read header per lone name series. Files of one series are one model's quantizations or
/// one companion's precisions, so the first header read stands for the series' unread files.
fn kin_headers<'a>(files: &[FileMeta], headers: &'a Headers) -> BTreeMap<String, &'a GgufEvidence> {
    let mut kin = BTreeMap::new();
    for file in files {
        if let (Some(series), Some(header)) = (lone_series(&file.path), headers.get(&file.path)) {
            kin.entry(series).or_insert(header);
        }
    }
    kin
}

fn kin_header<'a>(
    path: &str,
    kin: &BTreeMap<String, &'a GgufEvidence>,
) -> Option<&'a GgufEvidence> {
    kin.get(&lone_series(path)?).copied()
}

/// The files whose headers settle what the repository offers, in the order they matter:
/// names that say projector or MTP sidecar, lone files that may fill a series' missing part,
/// lone files whose name states no quantization (often an adapter) and one file of each other
/// lone name series, then the last part
/// of each series, which may be a table read from disk, then inner parts, then names that say
/// drafter or importance matrix. One opening reads at most [`MAXIMUM_HEADER_READS`] of them.
pub fn wanted_headers(files: &[FileMeta], headers: &Headers) -> Vec<FileMeta> {
    let incomplete = !missing_series(files).is_empty();
    let mut represented: BTreeSet<String> = kin_headers(files, headers).into_keys().collect();
    let mut wanted: Vec<(u8, &FileMeta)> = files
        .iter()
        .filter(|file| {
            !headers.contains_key(&file.path)
                && quant::basename(&file.path)
                    .to_ascii_lowercase()
                    .ends_with(".gguf")
        })
        .filter_map(|file| {
            let tier = match name_role(&file.path) {
                Role::Projector | Role::MtpSidecar => 0,
                Role::Model
                    if incomplete || label(&file.path).is_none() || adapter_name(&file.path) =>
                {
                    0
                }
                // A lone build's header, not the repository's task or the hub's summary of
                // one file, tells a language model from an encoder or a drafter.
                Role::Model if represented.insert(lone_series(&file.path)?) => 0,
                Role::SplitPart => {
                    let (_, part, parts) = quant::split_part(&file.path)?;
                    match part {
                        1 => return None,
                        last if last == parts => 1,
                        _ => 2,
                    }
                }
                Role::Drafter | Role::Imatrix => 3,
                _ => return None,
            };
            Some((tier, file))
        })
        .collect();
    wanted.sort_by_key(|(tier, _)| *tier);
    wanted.into_iter().map(|(_, file)| file.clone()).collect()
}

/// The GGUF naming convention's `LoRA` type token, or an `adapter` name: only a header read
/// tells whether such a file is an adapter or a model.
fn adapter_name(path: &str) -> bool {
    let name = quant::basename(path).to_ascii_lowercase();
    name.split(|character: char| !character.is_ascii_alphanumeric())
        .any(|token| token == "lora" || token == "adapter")
}

/// Whether a file's role can change which variants a repository offers. A drafter or an
/// importance matrix by name is never a model, so its header only confirms that.
pub fn settles_variants(path: &str) -> bool {
    !matches!(name_role(path), Role::Drafter | Role::Imatrix)
}

/// `name` without `.gguf`, a `-00001-of-00002` part suffix or a byte-split suffix.
fn series_stem(name: &str) -> &str {
    if let Some((stem, _, _)) = byte_split(name) {
        return stem;
    }
    if let Some((prefix, _, _)) = quant::split_part(name) {
        return prefix;
    }
    let dot = name.rfind('.').unwrap_or(name.len());
    match &name[dot..] {
        extension
            if extension.eq_ignore_ascii_case(".gguf")
                || extension.eq_ignore_ascii_case(".bin") =>
        {
            &name[..dot]
        }
        _ => name,
    }
}

/// The quantization token and every name token after it: `IQ3_S`, `IQ3_S-mtp`.
pub fn label(path: &str) -> Option<String> {
    let stem = series_stem(quant::basename(path));
    match quant::quant_span(stem) {
        Some((start, end)) => Some(format!(
            "{}{}",
            stem[start..end].to_ascii_uppercase(),
            &stem[end..]
        )),
        None => quant::label_for(path),
    }
}

/// The precision order of a quant label among a table's or projector's alternatives.
fn precision_rank(label: Option<&str>) -> u8 {
    match label.map(str::to_ascii_uppercase).as_deref() {
        Some("BF16") | Some("F16") => 0,
        Some("F32") => 1,
        _ => 2,
    }
}

fn directory(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// llama.cpp's `-hf` pairing: a projector in the model's folder or one of its ancestors,
/// deepest first, then 16-bit before other precisions.
fn projectors_for(primary: &str, projectors: &[&FileMeta], headers: &Headers) -> Vec<FileMeta> {
    let folder = directory(primary);
    let basename = headers
        .get(primary)
        .and_then(|header| header.basename.as_deref());
    let mut matched: Vec<(usize, u8, &FileMeta)> = projectors
        .iter()
        .filter_map(|projector| {
            let owner = directory(&projector.path);
            let ancestor = owner.is_empty()
                || folder == owner
                || folder
                    .strip_prefix(owner)
                    .is_some_and(|rest| rest.starts_with('/'));
            let other_model = basename
                .zip(
                    headers
                        .get(&projector.path)
                        .and_then(|header| header.basename.as_deref()),
                )
                .is_some_and(|(model, companion)| !model.eq_ignore_ascii_case(companion));
            (ancestor && !other_model).then(|| {
                let depth = if owner.is_empty() {
                    0
                } else {
                    owner.split('/').count()
                };
                let label = quant::label_for(&projector.path);
                (depth, precision_rank(label.as_deref()), *projector)
            })
        })
        .collect();
    matched.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(left.1.cmp(&right.1))
            .then(left.2.path.cmp(&right.2.path))
    });
    matched
        .into_iter()
        .map(|(_, _, file)| file.clone())
        .collect()
}

/// The drafting kind of a drafter file: DFlash by its architecture (llama.cpp's `draft-dflash`
/// also runs DFlash2, DSpark and LiliCorr heads), EAGLE-3 by name, an MTP sidecar by name or
/// folder. `None` for every other file.
pub fn draft_kind(path: &str, header: Option<&GgufEvidence>) -> Option<DraftKind> {
    let architecture = header.and_then(|header| header.architecture.as_deref());
    match role(path, header) {
        Role::Drafter | Role::MtpSidecar if architecture == Some("dflash") => {
            Some(DraftKind::Dflash)
        }
        Role::MtpSidecar => Some(DraftKind::Mtp),
        Role::Drafter
            if quant::basename(path)
                .to_ascii_lowercase()
                .starts_with("eagle3-")
                || architecture.is_some_and(|name| name.contains("eagle3")) =>
        {
            Some(DraftKind::Eagle3)
        }
        Role::Drafter => Some(DraftKind::Dflash),
        _ => None,
    }
}

fn shared_depth(left: &str, right: &str) -> usize {
    let folders = |path: &str| -> Vec<String> {
        directory(path)
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    };
    folders(left)
        .iter()
        .zip(folders(right).iter())
        .take_while(|(left, right)| left == right)
        .count()
}

/// Every drafter for a model, ranked as llama.cpp's `-hf` sidecar search ranks them: the
/// deepest folder shared with the model, then the model's exact quantization, then the nearest
/// bits per weight, then the path. Quantizations compare by the preset they build on, so
/// `UD-Q6_K_XL` matches `Q6_K` and `Q4_K` matches `Q4_K_M`. The best is the default only when all drafters are one kind,
/// since choosing between MTP and DFlash drafting is the user's call, and an MTP sidecar is
/// the default only beside a model known to have no MTP head of its own.
fn drafters_for(
    primary: &str,
    mtp: Option<bool>,
    drafters: &[Drafter],
) -> (Vec<Drafter>, Option<usize>) {
    let target = quant::label_for(primary).map(|label| listing::preset_name(&label));
    let target_bits = target.as_deref().and_then(listing::bits_per_weight);
    let mut ranked: Vec<(usize, bool, f64, &Drafter)> = drafters
        .iter()
        .map(|drafter| {
            let label =
                quant::label_for(&drafter.file.path).map(|label| listing::preset_name(&label));
            let exact = target.is_some() && label == target;
            let distance = match (
                target_bits,
                label.as_deref().and_then(listing::bits_per_weight),
            ) {
                (None, _) => 0.0,
                (Some(target), Some(bits)) => (target - bits).abs(),
                (Some(_), None) => f64::INFINITY,
            };
            (
                shared_depth(primary, &drafter.file.path),
                exact,
                distance,
                drafter,
            )
        })
        .collect();
    ranked.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(right.1.cmp(&left.1))
            .then(left.2.total_cmp(&right.2))
            .then(left.3.file.path.cmp(&right.3.file.path))
    });
    let ranked: Vec<Drafter> = ranked
        .into_iter()
        .map(|(_, _, _, drafter)| drafter.clone())
        .collect();
    let kinds: BTreeSet<DraftKind> = ranked.iter().map(|drafter| drafter.kind).collect();
    let default = match kinds.iter().collect::<Vec<_>>().as_slice() {
        [DraftKind::Mtp] if mtp != Some(false) => None,
        [_] => Some(0),
        _ => None,
    };
    (ranked, default)
}

fn mtp(path: &str, header: Option<&GgufEvidence>) -> Option<bool> {
    if let Some(layers) = header.and_then(|header| header.nextn_predict_layers) {
        return Some(layers > 0);
    }
    let stem = series_stem(quant::basename(path)).to_ascii_lowercase();
    if stem.ends_with("-mtp") || stem.ends_with(".mtp") {
        return Some(true);
    }
    // A header read to its end without the key has no MTP head.
    header
        .is_some_and(|header| header.complete && header.architecture.is_some())
        .then_some(false)
}

/// The variants `files` offer: one per model file or complete name series, a series missing a
/// part when table files fill it, and byte splits that can't run. `settled` as for [`roles`].
pub fn variants(files: &[FileMeta], headers: &Headers, settled: bool) -> Vec<Variant> {
    let roles = roles(files, headers, settled);
    let projectors: Vec<&FileMeta> = files
        .iter()
        .zip(&roles)
        .filter(|(_, role)| **role == Role::Projector)
        .map(|(file, _)| file)
        .collect();
    let tables: Vec<&FileMeta> = files
        .iter()
        .zip(&roles)
        .filter(|(_, role)| **role == Role::TablePart)
        .map(|(file, _)| file)
        .collect();
    // A drafter published in parts would need every part; llama.cpp's `-md` takes one file.
    let drafters: Vec<Drafter> = files
        .iter()
        .zip(&roles)
        .filter(|(file, role)| {
            matches!(role, Role::MtpSidecar | Role::Drafter)
                && quant::split_part(&file.path).is_none()
                && quant::basename(&file.path)
                    .to_ascii_lowercase()
                    .ends_with(".gguf")
        })
        .filter_map(|(file, _)| {
            Some(Drafter {
                kind: draft_kind(&file.path, headers.get(&file.path))?,
                file: file.clone(),
            })
        })
        .collect();
    let mut series: BTreeMap<(String, u32), BTreeMap<u32, FileMeta>> = BTreeMap::new();
    let mut byte_splits: BTreeMap<String, BTreeMap<u32, (u32, FileMeta)>> = BTreeMap::new();
    let mut variants = Vec::new();
    for (file, role) in files.iter().zip(&roles) {
        match role {
            Role::Model => variants.push(Variant {
                primary: file.path.clone(),
                files: vec![file.clone()],
                parts: 1,
                complete: true,
                ..Variant::default()
            }),
            Role::SplitPart => {
                if let Some((prefix, part, parts)) = quant::split_part(&file.path) {
                    series
                        .entry((prefix.to_owned(), parts))
                        .or_default()
                        .entry(part)
                        .or_insert_with(|| file.clone());
                }
            }
            Role::ByteSplit => {
                if let Some((stem, part, parts)) = byte_split(&file.path) {
                    let key = format!(
                        "{}{stem}",
                        &file.path[..file.path.len() - quant::basename(&file.path).len()]
                    );
                    byte_splits
                        .entry(key)
                        .or_default()
                        .insert(part, (parts, file.clone()));
                }
            }
            _ => {}
        }
    }
    for ((_, parts), present) in series {
        let missing: Vec<u32> = (1..=parts)
            .filter(|part| !present.contains_key(part))
            .collect();
        let Some(first) = present.get(&1).cloned() else {
            continue;
        };
        let table = match missing.as_slice() {
            [part] => table_slot(&first, *part, parts, &tables, headers),
            _ => None,
        };
        let prefix = quant::split_part(quant::basename(&first.path))
            .map_or("model", |(prefix, _, _)| prefix);
        let mut files: Vec<FileMeta> = Vec::with_capacity(parts as usize);
        let mut names = Vec::with_capacity(parts as usize);
        for part in 1..=parts {
            match (present.get(&part), &table) {
                (Some(file), _) => {
                    files.push(file.clone());
                    names.push(quant::basename(&file.path).to_owned());
                }
                (None, Some(slot)) => {
                    files.push(slot.candidates[0].clone());
                    names.push(crate::engines::split::name(prefix, part, parts));
                }
                (None, None) => {}
            }
        }
        let table = table.or_else(|| {
            present
                .iter()
                .filter(|(part, _)| **part > 1)
                .find(|(_, file)| headers.get(&file.path).is_some_and(|header| header.table))
                .map(|(part, file)| TableSlot {
                    part: *part,
                    parts,
                    candidates: vec![file.clone()],
                })
        });
        if table
            .as_ref()
            .is_none_or(|slot| present.contains_key(&slot.part))
        {
            names.clear();
        }
        variants.push(Variant {
            primary: first.path.clone(),
            complete: files.len() == parts as usize,
            files,
            parts,
            names,
            table,
            ..Variant::default()
        });
    }
    for (_, parts) in byte_splits {
        let Some((total, first)) = parts.get(&1).cloned() else {
            continue;
        };
        variants.push(Variant {
            primary: first.path.clone(),
            files: parts.into_values().map(|(_, file)| file).collect(),
            parts: total,
            complete: false,
            unsupported: Some("needs_joining"),
            ..Variant::default()
        });
    }
    let kin = kin_headers(files, headers);
    for variant in &mut variants {
        let header = headers.get(&variant.primary);
        let evidence = header.or_else(|| kin_header(&variant.primary, &kin));
        variant.header = evidence.and_then(|header| {
            let language = header.context_length.is_some();
            let architecture = header.architecture.clone()?;
            (language || header.complete).then_some(quant::ModelHeader {
                architecture,
                language,
                encoder: header.causal == Some(false),
                pooling: header.pooling_type,
            })
        });
        variant.label = label(&variant.primary);
        variant.mtp = mtp(&variant.primary, header);
        variant.projectors = projectors_for(&variant.primary, &projectors, headers);
        variant.tensors = model_tensors(variant, headers);
        if variant.unsupported.is_none() {
            (variant.drafters, variant.default_drafter) =
                drafters_for(&variant.primary, variant.mtp, &drafters);
        }
    }
    distinct_labels(&mut variants);
    variants.sort_by(|left, right| left.primary.cmp(&right.primary));
    variants
}

/// The tensor tables of a complete variant's model files, summed, when every one was read.
/// A table part is left out: its bytes never count as the model's.
fn model_tensors(variant: &Variant, headers: &Headers) -> Option<crate::tensors::TensorStats> {
    if !variant.complete || variant.unsupported.is_some() {
        return None;
    }
    let table = variant.table_file().map(|file| file.path.as_str());
    let read: Vec<&crate::tensors::TensorStats> = variant
        .files
        .iter()
        .filter(|file| Some(file.path.as_str()) != table)
        .map(|file| headers.get(&file.path)?.tensors.as_ref())
        .collect::<Option<_>>()?;
    Some(crate::tensors::TensorStats::merge(&read))
}

/// A LoRA or other adapter GGUF: never a variant, attached to an installed model of the same
/// architecture instead.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Adapter {
    pub file: FileMeta,
    pub architecture: Option<String>,
    pub adapter_type: Option<String>,
    pub alpha: Option<String>,
    pub base_model: Option<String>,
}

/// The files whose headers say they are adapters.
pub fn adapters(files: &[FileMeta], headers: &Headers) -> Vec<Adapter> {
    files
        .iter()
        .filter_map(|file| {
            let header = headers.get(&file.path)?;
            (role(&file.path, Some(header)) == Role::Adapter).then(|| Adapter {
                file: file.clone(),
                architecture: header.architecture.clone(),
                adapter_type: header.adapter_type.clone(),
                alpha: header.lora_alpha.clone(),
                base_model: header.base_model.clone(),
            })
        })
        .collect()
}

/// Table files whose headers say they are part `part` of `parts` with no architecture of
/// their own, all one tensor set at different precisions.
fn table_slot(
    first: &FileMeta,
    part: u32,
    parts: u32,
    tables: &[&FileMeta],
    headers: &Headers,
) -> Option<TableSlot> {
    let wanted = headers
        .get(&first.path)
        .and_then(|header| header.split_tensors);
    let mut candidates: Vec<(&FileMeta, &GgufEvidence)> = tables
        .iter()
        .filter_map(|file| Some((*file, headers.get(&file.path)?)))
        .filter(|(_, header)| {
            header.split_count == Some(u64::from(parts))
                && header.split_no == Some(u64::from(part - 1))
                && header.architecture.is_none()
                && wanted.is_none_or(|count| header.split_tensors == Some(count))
        })
        .collect();
    let (_, sample) = candidates.first()?;
    if candidates.iter().any(|(_, header)| {
        header.split_tensors != sample.split_tensors || header.tensor_count != sample.tensor_count
    }) {
        return None;
    }
    candidates.sort_by(|left, right| {
        right
            .0
            .bytes
            .cmp(&left.0.bytes)
            .then(left.0.path.cmp(&right.0.path))
    });
    Some(TableSlot {
        part,
        parts,
        candidates: candidates
            .into_iter()
            .map(|(file, _)| file.clone())
            .collect(),
    })
}

/// Variants sharing a label are told apart by their file name, then by their path.
fn distinct_labels(variants: &mut [Variant]) {
    let mut seen: BTreeMap<Option<String>, usize> = BTreeMap::new();
    for variant in variants.iter() {
        *seen.entry(variant.label.clone()).or_default() += 1;
    }
    for variant in variants.iter_mut() {
        if variant.label.is_some() && seen[&variant.label] > 1 {
            variant.label = Some(series_stem(quant::basename(&variant.primary)).to_owned());
        }
    }
    let mut seen: BTreeMap<Option<String>, usize> = BTreeMap::new();
    for variant in variants.iter() {
        *seen.entry(variant.label.clone()).or_default() += 1;
    }
    for variant in variants.iter_mut() {
        let directory = directory(&variant.primary);
        if variant.label.is_some() && seen[&variant.label] > 1 && !directory.is_empty() {
            variant.label = Some(format!(
                "{directory}/{}",
                series_stem(quant::basename(&variant.primary))
            ));
        }
    }
}

/// A copy of `variant` that fills its table slot with `candidate`.
pub fn with_table(variant: &Variant, candidate: &str) -> Option<Variant> {
    let slot = variant.table.as_ref()?;
    let chosen = slot.candidates.iter().find(|file| file.path == candidate)?;
    let current = variant.table_file()?.path.clone();
    let mut copy = variant.clone();
    for file in &mut copy.files {
        if file.path == current {
            *file = chosen.clone();
        }
    }
    Some(copy)
}

/// Memory the host rule sizes a default against.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Host {
    pub gpu_bytes: Option<u64>,
    pub ram_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DefaultPick {
    pub index: usize,
    /// Whether the variant fits this host; `false` means nothing did and this is the smallest.
    pub fits: bool,
}

/// Bits per weight from the parameter count, or a 16- and 32-bit export by name.
fn above_default_bits(bytes: u64, variant: &Variant, parameters: Option<u64>) -> bool {
    if let Some(parameters) = parameters {
        return bytes as f64 * 8.0 / parameters as f64 > DEFAULT_MAXIMUM_BITS + MEASURED_SLACK_BITS;
    }
    matches!(
        quant::label_for(&variant.primary).as_deref(),
        Some("BF16" | "F16" | "F32")
    )
}

/// The table a build with no table part of its own most likely holds inside its files: the
/// table a sibling build publishes as a part, at the nearest precision, scaled to the build's
/// own precision but no lower than [`INSIDE_TABLE_MINIMUM_BITS`], and smaller than the build.
pub fn inside_table_bytes(variant: &Variant, variants: &[Variant]) -> Option<u64> {
    if variant.table.is_some() || variant.checkpoint.is_some() || !variant.roles.is_empty() {
        return None;
    }
    let model = variant.model_bytes()?;
    let bits = |label: Option<&str>| label.and_then(listing::bits_per_weight);
    let own = bits(variant.label.as_deref())?.max(INSIDE_TABLE_MINIMUM_BITS);
    variants
        .iter()
        .filter_map(|sibling| {
            let slot = sibling.table.as_ref()?;
            Some(slot.candidates.iter().map(move |file| (sibling, file)))
        })
        .flatten()
        .filter_map(|(sibling, file)| {
            let precision = bits(quant::label_for(&file.path).as_deref())
                .or_else(|| bits(sibling.label.as_deref()))?;
            let scaled = file.bytes? as f64 * (own / precision).min(1.0);
            Some(((own - precision).abs(), scaled.round() as u64))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)))
        .map(|(_, bytes)| bytes)
        .filter(|bytes| *bytes < model)
}

/// llama.cpp keeps embedding tables at about 4.5 bits per weight or more in its lowest-bit
/// builds: bartowski's single-file Qwen4-35B-A3B IQ1_M is about unsloth's IQ1_M plus its IQ4_NL
/// table.
const INSIDE_TABLE_MINIMUM_BITS: f64 = 4.5;

/// The bytes a build holds in memory: its model files, less the per-layer table they hold
/// inside, which is read from disk. Exact once the tensor tables were read; until then the
/// table is estimated from a sibling's.
pub fn resident_bytes(variant: &Variant, variants: &[Variant]) -> Option<u64> {
    let model = variant.model_bytes()?;
    let table = match &variant.tensors {
        Some(tensors) => tensors.table_bytes.min(model),
        None => inside_table_bytes(variant, variants).unwrap_or(0),
    };
    Some(model - table)
}

/// Whether `bytes` plus a 15% context reserve fit the GPU, or system memory without one.
fn fits(bytes: u64, host: Host) -> bool {
    host.gpu_bytes
        .or(host.ram_bytes)
        .is_some_and(|capacity| bytes.saturating_add(bytes * 15 / 100) <= capacity)
}

/// The host rule: the highest-precision variant at or below about 8.5 bits per weight whose
/// resident bytes plus a 15% context reserve fit the GPU (system memory without one), the
/// plain build of its quant before an MTP build, and when nothing fits, the smallest. Builds
/// with a quantization label come before any without.
///
/// Bits per weight come from the larger of `parameters` and the count a file name states. A
/// count under which even the smallest build would measure far above 16 bits per weight (a hub
/// count of one adapter or shard) is ignored, and only 16- and 32-bit names are above the line.
pub fn default_variant(
    variants: &[Variant],
    host: Host,
    parameters: Option<u64>,
) -> Option<DefaultPick> {
    let eligible: Vec<(usize, &Variant, u64)> = variants
        .iter()
        .enumerate()
        .filter(|(_, variant)| {
            variant.complete
                && variant.unsupported.is_none()
                && variant.checkpoint.is_none()
                && variant.roles.is_empty()
        })
        .filter_map(|(index, variant)| Some((index, variant, resident_bytes(variant, variants)?)))
        .collect();
    // A build whose name states no quantization the rule knows has no bits per weight to judge
    // by, so it is the default only in a repository with no labelled build.
    let eligible: Vec<(usize, &Variant, u64)> = if eligible
        .iter()
        .any(|(_, variant, _)| variant.label.is_some())
    {
        eligible
            .into_iter()
            .filter(|(_, variant, _)| variant.label.is_some())
            .collect()
    } else {
        eligible
    };
    let parameters = listing::stated_parameters(
        parameters,
        variants
            .iter()
            .map(|variant| quant::basename(&variant.primary)),
    )
    .filter(|count| {
        eligible
            .iter()
            .map(|(_, _, bytes)| *bytes)
            .min()
            .is_none_or(|smallest| {
                smallest as f64 * 8.0 / *count as f64
                    <= DEFAULT_MAXIMUM_BITS * listing::PARAMETER_DOUBT as f64
            })
    });
    let extras = |variant: &Variant| usize::from(variant.table.is_some());
    let chosen = eligible
        .iter()
        .filter(|(_, variant, bytes)| {
            !above_default_bits(*bytes, variant, parameters) && fits(*bytes, host)
        })
        .max_by(|(_, left, left_bytes), (_, right, right_bytes)| {
            left_bytes
                .cmp(right_bytes)
                .then(extras(right).cmp(&extras(left)))
                .then(right.primary.cmp(&left.primary))
        });
    if let Some((index, variant, _)) = chosen {
        // Until engines report MTP support, an MTP build stays listed but not the default.
        let token = quant::label_for(&variant.primary);
        let sibling = (variant.mtp == Some(true))
            .then(|| {
                eligible.iter().find(|(_, other, bytes)| {
                    other.mtp != Some(true)
                        && quant::label_for(&other.primary) == token
                        && fits(*bytes, host)
                })
            })
            .flatten();
        return Some(DefaultPick {
            index: sibling.map_or(*index, |(index, _, _)| *index),
            fits: true,
        });
    }
    eligible
        .iter()
        .min_by(|(_, left, left_bytes), (_, right, right_bytes)| {
            left_bytes
                .cmp(right_bytes)
                .then(extras(left).cmp(&extras(right)))
                .then(left.primary.cmp(&right.primary))
        })
        .map(|(index, _, _)| DefaultPick {
            index: *index,
            fits: false,
        })
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
