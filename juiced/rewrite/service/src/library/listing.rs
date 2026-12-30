//! What a hub listing row says before its repository is opened: the task, the order and a
//! size estimate, all from one `GET /api/models` page.

use super::{Task, hub::RepoSummary, quant, resolve};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Trending,
    Downloads,
    Likes,
    Updated,
    Created,
    /// Upstream order by downloads, each page re-ranked by how well the name matches the text.
    Match,
}

impl Sort {
    pub fn upstream(self) -> &'static str {
        match self {
            Self::Trending => "trendingScore",
            Self::Downloads | Self::Match => "downloads",
            Self::Likes => "likes",
            Self::Updated => "lastModified",
            Self::Created => "createdAt",
        }
    }
}

/// Parameter-count classes, applied by the hub through `num_parameters`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    Medium,
    Large,
    Huge,
}

impl Size {
    pub fn upstream(self) -> &'static str {
        match self {
            Self::Small => "max:4B",
            Self::Medium => "min:4B,max:14B",
            Self::Large => "min:14B,max:40B",
            Self::Huge => "min:40B",
        }
    }

    fn bounds(self) -> (u64, u64) {
        const BILLION: u64 = 1_000_000_000;
        match self {
            Self::Small => (0, 4 * BILLION),
            Self::Medium => (4 * BILLION, 14 * BILLION),
            Self::Large => (14 * BILLION, 40 * BILLION),
            Self::Huge => (40 * BILLION, u64::MAX),
        }
    }
}

/// Whether `left` comes before `right` in the hub's order for `sort`, which is descending; a
/// row missing the key comes last.
pub fn listed_before(sort: Sort, left: &RepoSummary, right: &RepoSummary) -> bool {
    let score = |repo: &RepoSummary| repo.trending_score.unwrap_or(f64::NEG_INFINITY);
    let order = match sort {
        Sort::Trending => score(left).total_cmp(&score(right)),
        Sort::Downloads | Sort::Match => left.downloads.cmp(&right.downloads),
        Sort::Likes => left.likes.cmp(&right.likes),
        Sort::Updated => left.last_modified.cmp(&right.last_modified),
        Sort::Created => left.created_at.cmp(&right.created_at),
    };
    order == Ordering::Greater
}

/// Whether a row's evidence puts it outside the parameter class the hub filtered by. The hub
/// filters by its own `gguf.total`, which may count one adapter or shard of a far larger model:
/// the count a name states wins when the two disagree, and the smallest build with known size
/// implies a floor at its quant's bits per weight.
pub fn outside_size(
    size: Size,
    parameters: Option<u64>,
    repo: &str,
    variants: &[quant::Variant],
) -> bool {
    let models = || {
        variants
            .iter()
            .filter(|variant| variant.roles.is_empty() && variant.checkpoint.is_none())
    };
    let names =
        std::iter::once(repo).chain(models().map(|variant| quant::basename(&variant.primary)));
    let counted = resident_parameters(parameters, names);
    let implied = models()
        .filter(|variant| variant.complete)
        .filter_map(|variant| {
            let bits = bits_per_weight(variant.label.as_deref()?)?;
            let bytes = resolve::resident_bytes(variant, variants)?;
            Some((bytes as f64 * 8.0 / bits) as u64)
        })
        .min();
    let (low, high) = size.bounds();
    let above = |count: u64| count as f64 > high as f64 * PARAMETER_SLACK;
    counted.is_some_and(|count| above(count) || (count as f64) * PARAMETER_SLACK < low as f64)
        || implied.is_some_and(above)
}

/// Splits the adapters out of a listing's variants. Without headers, a lone GGUF is an adapter
/// when its name says `lora` or `adapter` as a word, or when it has no quantization in its
/// name in a repository the hub says is an adapter of its base model.
pub(super) fn listed_adapters(
    summary: &RepoSummary,
    variants: Vec<quant::Variant>,
) -> (Vec<quant::Variant>, Vec<resolve::Adapter>) {
    let declared = summary.base_relation.as_deref() == Some("adapter");
    let (adapters, builds): (Vec<_>, Vec<_>) = variants.into_iter().partition(|variant| {
        let name = quant::basename(&variant.primary).to_ascii_lowercase();
        let named = name
            .split(|character: char| !character.is_ascii_alphanumeric())
            .any(|word| word == "lora" || word == "adapter");
        variant.files.len() == 1
            && variant.roles.is_empty()
            && variant.checkpoint.is_none()
            && variant.table.is_none()
            && quant::split_part(&variant.primary).is_none()
            && name.ends_with(".gguf")
            && (named || declared && variant.label.is_none())
    });
    let adapters = adapters
        .into_iter()
        .map(|variant| resolve::Adapter {
            file: variant.files[0].clone(),
            architecture: summary.architecture.clone(),
            adapter_type: None,
            alpha: None,
            base_model: summary.base_models.first().cloned(),
        })
        .collect();
    (builds, adapters)
}

/// Architectures of GGUF image models, which carry no context length.
const IMAGE_ARCHITECTURES: &[&str] = &["flux", "sd1", "sdxl", "sd3", "qwen_image", "z_image"];

/// GGUF architectures llama.cpp serves as embedding models.
const EMBEDDING_ARCHITECTURES: &[&str] = &[
    "bert",
    "nomic-bert",
    "nomic-bert-moe",
    "jina-bert-v2",
    "jina-bert-v3",
    "modern-bert",
    "neo-bert",
];

/// Encoder-only GGUF architectures no Juiced engine serves, though they declare a context
/// length: text encoders for image models, token classifiers and vision towers.
const ENCODER_ARCHITECTURES: &[&str] = &[
    "t5encoder",
    "deberta",
    "deberta-v2",
    "roberta",
    "xlm-roberta",
    "distilbert",
    "electra",
    "clip",
    "siglip",
];

/// Whether a repository's GGUF architecture is an encoder no Juiced engine serves.
pub fn unserved_encoder(summary: &RepoSummary) -> bool {
    summary
        .architecture
        .as_deref()
        .is_some_and(encoder_architecture)
}

/// Architectures of GGUF video models no Juiced engine serves with the files Juiced can pair.
const UNSERVED_VIDEO_ARCHITECTURES: &[&str] =
    &["hyvid", "hunyuan_video", "ltxv", "mochi", "cogvideox"];

/// Whether the hub's summary describes a model whose answer is not text: a GGUF architecture
/// with no context length that is a video model's, or whose pipeline names no task Juiced knows.
pub fn unserved_media(summary: &RepoSummary) -> bool {
    summary.context_length.is_none()
        && summary.architecture.as_deref().is_some_and(|architecture| {
            !video_architecture(architecture) && summary.pipeline_tag.is_some()
                || UNSERVED_VIDEO_ARCHITECTURES
                    .contains(&architecture.to_ascii_lowercase().as_str())
        })
}

/// Whether a file's name says it is a text encoder or VAE an image model loads beside its own
/// weights.
pub fn names_image_companion(path: &str) -> bool {
    let name = quant::basename(path)
        .to_ascii_lowercase()
        .replace(['-', '.'], "_");
    [
        "clip_l_",
        "clip_g_",
        "t5xxl_",
        "t5_xxl_",
        "umt5_xxl_",
        "ae_",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        || name.split('_').any(|word| word == "vae")
        || name.contains("text_encoder")
}

/// Whether a GGUF architecture is a diffusion image model's.
pub fn image_architecture(architecture: &str) -> bool {
    IMAGE_ARCHITECTURES.contains(&architecture.to_ascii_lowercase().as_str())
}

/// Whether a GGUF architecture is a video model's that Juiced serves.
pub fn video_architecture(architecture: &str) -> bool {
    architecture.eq_ignore_ascii_case("wan")
}

/// Whether a Wan file's name says it needs an input Juiced doesn't pass: the other half of a
/// high-noise and low-noise pair, a CLIP vision encoder, an audio encoder or a control clip.
pub fn names_partial_video(path: &str) -> bool {
    let name = quant::basename(path)
        .to_ascii_lowercase()
        .replace(['-', '.', ' '], "_");
    [
        "high_noise",
        "highnoise",
        "low_noise",
        "lownoise",
        "chrono_edit",
    ]
    .iter()
    .any(|part| name.contains(part))
        || name.split('_').any(|word| {
            [
                "i2v", "s2v", "flf2v", "fun", "animate", "vace", "camera", "scail",
            ]
            .contains(&word)
        })
}

/// Whether a GGUF architecture is an encoder no Juiced engine serves.
pub fn encoder_architecture(architecture: &str) -> bool {
    ENCODER_ARCHITECTURES.contains(&architecture.to_ascii_lowercase().as_str())
}

/// Whether the hub's GGUF summary describes a projector rather than the repository's models.
/// The hub summarises one file, and a projector's architecture is `clip`; beside model files
/// by name, that summary says nothing about them.
pub fn summarises_projector<'a>(
    summary: &RepoSummary,
    files: impl IntoIterator<Item = &'a str>,
) -> bool {
    if !summary
        .architecture
        .as_deref()
        .is_some_and(|architecture| architecture.eq_ignore_ascii_case("clip"))
    {
        return false;
    }
    let (mut projector, mut model) = (false, false);
    for file in files {
        if !quant::basename(file)
            .to_ascii_lowercase()
            .ends_with(".gguf")
        {
            continue;
        }
        match resolve::name_role(file) {
            resolve::Role::Projector => projector = true,
            resolve::Role::Model | resolve::Role::SplitPart => model = true,
            _ => {}
        }
    }
    projector && model
}

/// The task of a listed repository. The pipeline tag decides when it names one Juiced runs,
/// except that a checkpoint must ship a chat format to chat;
/// an untagged GGUF of an embedding architecture is an embedding model, an encoder Juiced
/// doesn't serve has no task, and any other with a context length is a language model, so
/// chat.
pub fn classify(summary: &RepoSummary) -> Option<Task> {
    classify_files(
        summary,
        summary.siblings.iter().flatten().map(String::as_str),
    )
}

/// [`classify`] for a repository whose file names are known apart from the summary.
pub fn classify_files<'a>(
    summary: &RepoSummary,
    files: impl IntoIterator<Item = &'a str>,
) -> Option<Task> {
    if let Some(task) = summary
        .pipeline_tag
        .as_deref()
        .and_then(Task::from_pipeline)
    {
        // A checkpoint without a chat format, such as Florence-2 or an OCR model driven by task
        // prompts, can't serve chat; a GGUF chats through llama.cpp's own template handling.
        let checkpoint = summary.formats.is_some_and(|formats| !formats.gguf);
        if task == Task::Chat && checkpoint && summary.chat_format == Some(false) {
            return None;
        }
        // Cross-encoders such as bge-reranker-v2-m3 are published as text classifiers.
        if task == Task::Classify && !checkpoint && summary.causal == Some(false) {
            return Some(Task::Rerank);
        }
        return Some(task);
    }
    if summary.pipeline_tag.is_none() && summarises_projector(summary, files) {
        return Some(Task::Chat);
    }
    if summary.pipeline_tag.is_some() || unserved_encoder(summary) {
        return None;
    }
    if summary.architecture.as_deref().is_some_and(|architecture| {
        EMBEDDING_ARCHITECTURES.contains(&architecture.to_ascii_lowercase().as_str())
    }) {
        return Some(Task::Embeddings);
    }
    let tagged = |name: &str| summary.tags.iter().any(|tag| tag == name);
    if tagged("sentence-transformers") || tagged("feature-extraction") {
        return Some(Task::Embeddings);
    }
    if summary.context_length.is_some() {
        return Some(Task::Chat);
    }
    let architecture = summary.architecture.as_deref()?.to_ascii_lowercase();
    if video_architecture(&architecture) {
        return Some(Task::Video);
    }
    IMAGE_ARCHITECTURES
        .contains(&architecture.as_str())
        .then_some(Task::Image)
}

/// Average bits per weight of llama.cpp's quantization presets, from `llama-quantize`'s
/// published sizes. Files mix tensor types, so this only estimates.
pub(super) fn bits_per_weight(label: &str) -> Option<f64> {
    preset_bits(&preset_name(label))
}

/// The preset a label names: its [`quant::base_label`], with a bare K-quant such as `Q4_K`
/// naming llama-quantize's medium mix as `llama-quantize` aliases it.
pub(super) fn preset_name(label: &str) -> String {
    let base = quant::base_label(label);
    if base.ends_with("_K") && preset_bits(&base).is_none() {
        let medium = format!("{base}_M");
        if preset_bits(&medium).is_some() {
            return medium;
        }
    }
    base
}

/// Average bits per weight of a preset name or a ggml type: block bytes over block size for
/// the types llama.cpp b13046 lists in `ggml_type`.
fn preset_bits(label: &str) -> Option<f64> {
    Some(match label {
        "F32" => 32.0,
        "F16" | "BF16" => 16.0,
        "F8_E4M3" => 8.0,
        "Q8_0" => 8.5,
        "Q6_K" => 6.56,
        "Q5_1" => 6.0,
        "Q5_K_M" => 5.69,
        "Q5_K_S" | "Q5_0" => 5.54,
        "Q4_1" => 5.0,
        "Q4_K_M" => 4.89,
        "Q4_K_S" => 4.58,
        "Q4_0" | "IQ4_NL" => 4.5,
        "NVFP4" => 4.5,
        "IQ4_XS" | "MXFP4" | "MXFP4_MOE" => 4.25,
        "Q3_K_L" => 4.27,
        "Q3_K_M" => 3.91,
        "IQ3_M" => 3.66,
        "Q3_K_S" => 3.5,
        "IQ3_S" => 3.44,
        "IQ3_XS" => 3.3,
        "Q2_K" | "Q2_K_M" => 3.0,
        "IQ3_XXS" => 3.06,
        "Q2_K_S" => 2.8,
        "IQ2_M" => 2.7,
        "IQ2_S" => 2.5,
        "IQ2_XS" => 2.31,
        "Q2_0" => 2.25,
        "IQ2_XXS" | "TQ2_0" => 2.06,
        "IQ1_M" => 1.75,
        "TQ1_0" => 1.69,
        "IQ1_S" => 1.56,
        "Q1_0" => 1.125,
        _ => return None,
    })
}

/// Bits per weight published builds of each llama.cpp preset measure, file bytes over the
/// model's parameter count: medians over 30 GGUF repositories trending or most downloaded on
/// Hugging Face (2026-12-10; bartowski, unsloth, mradermacher, ISTA-DASLab, ggml-org, Qwen and
/// others). Presets keep the output head, embeddings and some attention tensors at higher
/// types, so low-bit builds measure well above the preset's nominal bits.
fn published_bits_per_weight(label: &str) -> Option<f64> {
    let label = label.to_ascii_uppercase();
    let label = label.strip_prefix("UD-").unwrap_or(&label);
    Some(match label {
        "Q8_0" => 8.51,
        "Q6_K" => 6.66,
        "Q5_K_XL" => 6.05,
        "Q5_K_M" => 5.88,
        "Q5_K_S" => 5.68,
        "Q4_K_XL" => 5.25,
        "Q4_1" => 5.16,
        "Q4_K_M" => 5.05,
        "Q4_K_S" => 4.8,
        "IQ4_NL" => 4.74,
        "Q4_0" => 4.73,
        "IQ4_XS" => 4.6,
        "Q3_K_L" => 4.39,
        "IQ3_M" => 4.3,
        "Q3_K_XL" => 4.09,
        "Q3_K_M" => 4.04,
        "Q3_K_S" => 3.77,
        "IQ3_XS" => 3.77,
        "IQ3_S" => 3.58,
        "IQ3_XXS" => 3.58,
        "Q2_K" | "Q2_K_M" => 3.26,
        "IQ2_M" => 3.13,
        "IQ2_XXS" => 2.78,
        "IQ2_XS" => 2.77,
        "IQ2_S" => 2.73,
        "IQ1_M" => 2.39,
        "IQ1_S" => 2.34,
        _ => return bits_per_weight(label),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub bytes: u64,
    pub label: Option<String>,
    /// `files` when sizes came from the repository, `parameters` when estimated from the
    /// parameter count and the quant's bits per weight.
    pub basis: &'static str,
}

/// The smallest variant a row could run: exact when sizes are known, otherwise the parameter
/// count at the lowest-precision quant the repository lists. A split missing a part counts
/// toward the parameter estimate, since a listing can't tell a table slot from a gap. Sizes
/// leave out n-gram tables, which run from disk, and a GGUF whose name states no quantization,
/// which is often an adapter.
///
/// The parameter count is the one `repo` or a file name states when the hub's `gguf.total`
/// is far from it: the hub may count one shard, an adapter or an n-gram table file, and in a
/// model with per-layer tables it counts the tables too, which run from disk. Bits per weight
/// are what published builds of the smallest preset measure. When the smallest known file is
/// still far above the estimate, the estimate comes from that file.
pub fn estimate(
    repo: &str,
    parameters: Option<u64>,
    variants: &[quant::Variant],
) -> Option<Estimate> {
    let models = || {
        variants.iter().filter(|variant| {
            variant.roles.is_empty()
                && variant.unsupported.is_none()
                && (variant.label.is_some() || variant.checkpoint.is_some())
        })
    };
    let resident = |variant: &quant::Variant| super::resolve::resident_bytes(variant, variants);
    if let Some((bytes, variant)) = models()
        .filter(|variant| variant.complete)
        .filter_map(|variant| Some((resident(variant)?, variant)))
        .min_by_key(|(bytes, _)| *bytes)
    {
        return Some(Estimate {
            bytes,
            label: variant.label.clone(),
            basis: "files",
        });
    }
    let smallest_file = models()
        .filter_map(|variant| Some((variant.model_bytes()?, variant)))
        .min_by_key(|(bytes, _)| *bytes);
    let from_files = || {
        smallest_file.map(|(bytes, variant)| Estimate {
            bytes,
            label: variant.label.clone(),
            basis: "files",
        })
    };
    let names =
        std::iter::once(repo).chain(models().map(|variant| quant::basename(&variant.primary)));
    let Some(parameters) = resident_parameters(parameters, names) else {
        return from_files();
    };
    let parameters = parameters as f64;
    // The smallest preset by its nominal bits; medians over a few repositories don't keep
    // every neighbouring preset in order.
    let Some((label, bits)) = models()
        .filter(|variant| variant.checkpoint.is_none())
        .filter_map(|variant| {
            let label = variant.label.as_deref()?;
            Some((label, bits_per_weight(label)?))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
        .and_then(|(label, _)| Some((label, published_bits_per_weight(label)?)))
    else {
        return from_files();
    };
    let bytes = (parameters * bits / 8.0).round() as u64;
    if smallest_file.is_some_and(|(known, _)| known > bytes.saturating_mul(PARAMETER_DOUBT)) {
        return from_files();
    }
    Some(Estimate {
        bytes,
        label: Some(label.to_owned()),
        basis: "parameters",
    })
}

/// How far a parameter count may fall below what the files measure before it stops being
/// trusted.
pub(super) const PARAMETER_DOUBT: u64 = 4;

/// How far the hub's count may sit from a stated one and still be the same model's count.
const PARAMETER_SLACK: f64 = 1.25;

/// The parameters a listed model holds in memory: the hub's count when a name states none or
/// one close to it, the stated count otherwise.
fn resident_parameters<'a>(
    parameters: Option<u64>,
    names: impl IntoIterator<Item = &'a str>,
) -> Option<u64> {
    let named = names.into_iter().filter_map(named_parameters).max();
    let hub = parameters.filter(|count| *count > 0);
    match (hub, named) {
        (Some(hub), Some(named))
            if (hub as f64) > named as f64 * PARAMETER_SLACK
                || (hub as f64) * PARAMETER_SLACK < named as f64 =>
        {
            Some(named)
        }
        (hub, named) => hub.or(named),
    }
}

/// The larger of the hub's parameter count and the largest count one of `names` states as a
/// word, such as the 35B total of `Qwen4-35B-A3B`: an active-parameter `A3B` never wins.
pub(super) fn stated_parameters<'a>(
    parameters: Option<u64>,
    names: impl IntoIterator<Item = &'a str>,
) -> Option<u64> {
    let named = names.into_iter().filter_map(named_parameters).max();
    parameters.filter(|count| *count > 0).max(named)
}

fn named_parameters(name: &str) -> Option<u64> {
    name.split(|character: char| !character.is_ascii_alphanumeric() && character != '.')
        .filter_map(|word| {
            let (count, unit) = word.split_at(word.len().checked_sub(1)?);
            let scale = match unit {
                "B" | "b" => 1e9,
                "M" | "m" => 1e6,
                _ => return None,
            };
            let count: f64 = count.parse().ok()?;
            (count > 0.0).then_some((count * scale) as u64)
        })
        .max()
}

/// How well a repository name matches search text: 0 exact, 1 prefix, 2 a word starts with
/// it, 3 contains it, 4 otherwise.
pub fn name_rank(repo: &str, text: &str) -> u8 {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return 4;
    }
    let id = repo.to_ascii_lowercase();
    let name = id.split_once('/').map_or(id.as_str(), |(_, name)| name);
    let compact = |value: &str| {
        value
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (text, spaced) = (compact(&text), compact(name));
    if name == text || id == text || spaced == text {
        0
    } else if spaced.starts_with(&text) {
        1
    } else if spaced.contains(&format!(" {text}")) {
        2
    } else if spaced.contains(&text) || id.contains(&text) {
        3
    } else {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(json: &str) -> Vec<RepoSummary> {
        super::super::hub::parse_search(json.as_bytes(), 20, 256, None)
            .expect("recorded listing")
            .repos
    }

    fn variants(summary: &RepoSummary) -> Vec<quant::Variant> {
        let files: Vec<quant::FileMeta> = summary
            .siblings
            .iter()
            .flatten()
            .map(|path| quant::FileMeta {
                path: path.clone(),
                ..quant::FileMeta::default()
            })
            .collect();
        super::super::resolve::variants(&files, &Default::default(), false)
    }

    #[test]
    fn vision_checkpoints_chat_only_with_a_chat_format() {
        let repos = page(include_str!("fixtures/listing_vision_checkpoints.json"));
        let task = |id: &str| {
            let summary = repos.iter().find(|repo| repo.id == id).expect(id);
            classify(summary)
        };
        for id in [
            "microsoft/Florence-2-large",
            "stepfun-ai/GOT-OCR-2.0-hf",
            "google/paligemma2-3b-pt-224",
            "vikhyatk/moondream2",
            "deepseek-ai/DeepSeek-OCR",
        ] {
            assert_eq!(task(id), None, "{id} is driven by task prompts");
        }
        for id in [
            "Qwen/Qwen2.5-VL-7B-Instruct",
            "ibm-granite/granite-docling-v2-2b",
            "moonshotai/Kimi-K3.1-Pro",
            "nanonets/Nanonets-OCR-s",
        ] {
            assert_eq!(task(id), Some(Task::Chat), "{id} ships a chat format");
        }
    }

    #[test]
    fn wan_files_that_need_more_than_one_model_are_partial() {
        for (name, partial) in [
            ("HighNoise/Wan2.2-T2V-A14B-HighNoise-Q2_K.gguf", true),
            ("wan2.2_i2v_A14b_low_noise-Q4_0.gguf", true),
            ("wan2.1-i2v-14b-480p-Q4_0.gguf", true),
            ("Wan2.2-S2V-14B-Q4_0.gguf", true),
            ("Wan2.2-TI2V-5B-Q4_K_M.gguf", false),
            ("wan2.1-t2v-14b-Q4_K_M.gguf", false),
        ] {
            assert_eq!(names_partial_video(name), partial, "{name}");
        }
    }

    #[test]
    fn media_summaries_and_image_companions_are_recognized() {
        let summaries = page(
            r#"[{"id":"a/Wan","pipeline_tag":"image-to-video","gguf":{"architecture":"wan"}},
                {"id":"a/Remix","gguf":{"architecture":"wan"}},
                {"id":"a/Mochi","gguf":{"architecture":"mochi"}},
                {"id":"a/Vit","pipeline_tag":"image-feature-extraction","gguf":{"architecture":"vit"}},
                {"id":"a/Unread","gguf":{"architecture":"qwen3"}},
                {"id":"a/Chat","pipeline_tag":"reinforcement-learning","gguf":{"architecture":"qwen3","context_length":4096}}]"#,
        );
        assert_eq!(
            summaries.iter().map(unserved_media).collect::<Vec<_>>(),
            [false, false, true, true, false, false]
        );
        for name in [
            "clip_l-Q8_0.gguf",
            "x/t5xxl-F16.gguf",
            "ae.gguf",
            "flux-vae-F16.gguf",
            "qwen_text_encoder.gguf",
        ] {
            assert!(names_image_companion(name), "{name}");
        }
        for name in [
            "flux1-dev-Q4_0.gguf",
            "clip-text-large.gguf",
            "Aether-7B-Q4_K_M.gguf",
        ] {
            assert!(!names_image_companion(name), "{name}");
        }
    }

    #[test]
    fn a_listing_without_the_tokenizer_config_keeps_the_pipeline_task() {
        let mut repos = page(include_str!("fixtures/listing_vision_checkpoints.json"));
        let florence = repos
            .iter_mut()
            .find(|repo| repo.id == "microsoft/Florence-2-large")
            .unwrap();
        florence.chat_format = None;
        assert_eq!(classify(florence), Some(Task::Chat));
    }

    #[test]
    fn qwen4_listing_estimates_count_the_model_not_its_table_file() {
        let repos = page(include_str!("fixtures/listing_qwen4_gguf.json"));
        let estimate = |id: &str| {
            let summary = repos.iter().find(|repo| repo.id == id).expect(id);
            estimate(&summary.id, summary.parameters, &variants(summary)).expect(id)
        };
        // The hub's summary of the ISTA repository describes its 41 GB BF16 n-gram table
        // (20.48B parameters, no architecture); the smallest build, IQ2_S, is a 13.39 GB file.
        let ista = estimate("ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF");
        assert_eq!(ista.label.as_deref(), Some("IQ2_S"));
        assert_eq!(ista.basis, "parameters");
        let low = 1.0 - ista.bytes as f64 / 13_386_391_840.0;
        assert!((0.0..0.12).contains(&low), "{low} below the IQ2_S file");
        // unsloth's count of 56.4B includes the 20.48B per-layer table, which runs from disk;
        // its smallest build, UD-IQ1_S, holds a 9.75 GB model part in memory.
        let unsloth = estimate("unsloth/Qwen4-35B-A3B-GGUF");
        assert_eq!(unsloth.label.as_deref(), Some("UD-IQ1_S"));
        let off = unsloth.bytes as f64 / 9_752_076_384.0 - 1.0;
        assert!(off.abs() < 0.12, "{off} from the UD-IQ1_S model part");
    }

    #[test]
    fn a_hub_count_close_to_the_named_one_wins() {
        assert_eq!(
            resident_parameters(Some(30_532_122_624), ["Qwen3-Coder-30B-A3B"]),
            Some(30_532_122_624)
        );
        assert_eq!(
            resident_parameters(Some(56_376_690_560), ["Qwen4-35B-A3B"]),
            Some(35_000_000_000)
        );
        assert_eq!(
            resident_parameters(Some(26_817_024), ["Qwen4-35B-A3B"]),
            Some(35_000_000_000)
        );
        assert_eq!(
            resident_parameters(Some(4_000_000_000), ["model"]),
            Some(4_000_000_000)
        );
    }
}
