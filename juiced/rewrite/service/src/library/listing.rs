//! What a hub listing row says before its repository is opened: the task, the order and a
//! size estimate, all from one `GET /api/models` page.

use super::{Task, hub::RepoSummary, quant};
use serde::{Deserialize, Serialize};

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
}

/// Architectures of GGUF image models, which carry no context length.
const IMAGE_ARCHITECTURES: &[&str] = &["flux", "sd1", "sdxl", "sd3", "qwen_image", "z_image"];

/// The task of a listed repository. The pipeline tag decides when it names one Juiced runs;
/// an untagged GGUF with a context length is a language model, so chat.
pub fn classify(summary: &RepoSummary) -> Option<Task> {
    if let Some(task) = summary
        .pipeline_tag
        .as_deref()
        .and_then(Task::from_pipeline)
    {
        return Some(task);
    }
    if summary.pipeline_tag.is_some() {
        return None;
    }
    let tagged = |name: &str| summary.tags.iter().any(|tag| tag == name);
    if tagged("sentence-transformers") || tagged("feature-extraction") {
        return Some(Task::Embeddings);
    }
    if summary.context_length.is_some() {
        return Some(Task::Chat);
    }
    let architecture = summary.architecture.as_deref()?.to_ascii_lowercase();
    IMAGE_ARCHITECTURES
        .contains(&architecture.as_str())
        .then_some(Task::Image)
}

/// Average bits per weight of llama.cpp's quantization presets, from `llama-quantize`'s
/// published sizes. Files mix tensor types, so this only estimates.
fn bits_per_weight(label: &str) -> Option<f64> {
    let label = label.to_ascii_uppercase();
    let label = label.strip_prefix("UD-").unwrap_or(&label);
    let base = label
        .strip_suffix("_XL")
        .map(|stem| format!("{stem}_M"))
        .unwrap_or_else(|| label.to_owned());
    Some(match base.as_str() {
        "F32" => 32.0,
        "F16" | "BF16" => 16.0,
        "Q8_0" => 8.5,
        "Q6_K" => 6.56,
        "Q5_1" => 6.0,
        "Q5_K_M" => 5.69,
        "Q5_K_S" | "Q5_0" => 5.54,
        "Q4_1" => 5.0,
        "Q4_K_M" => 4.89,
        "Q4_K_S" => 4.58,
        "Q4_0" | "IQ4_NL" => 4.5,
        "IQ4_XS" | "MXFP4" => 4.25,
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
        "IQ2_XXS" | "TQ2_0" => 2.06,
        "IQ1_M" => 1.75,
        "TQ1_0" => 1.69,
        "IQ1_S" => 1.56,
        _ => return None,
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
/// leave out n-gram tables, which run from disk.
///
/// A parameter count far below what the file names or sizes say (a hub `gguf.total` that
/// counts one shard or tensor group) is ignored: the estimate then comes from the smallest
/// known file size, or is unknown.
pub fn estimate(parameters: Option<u64>, variants: &[quant::Variant]) -> Option<Estimate> {
    let models = || {
        variants
            .iter()
            .filter(|variant| variant.roles.is_empty() && variant.unsupported.is_none())
    };
    if let Some(variant) = models()
        .filter(|variant| variant.complete && variant.model_bytes().is_some())
        .min_by_key(|variant| variant.model_bytes())
    {
        return Some(Estimate {
            bytes: variant.model_bytes()?,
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
    let Some(parameters) = parameters.filter(|count| *count > 0) else {
        return from_files();
    };
    let named = models()
        .filter_map(|variant| named_parameters(quant::basename(&variant.primary)))
        .fold(0, u64::max);
    if named > parameters.saturating_mul(PARAMETER_DOUBT) {
        return from_files();
    }
    let parameters = parameters as f64;
    let Some((label, bits)) = models()
        .filter(|variant| variant.checkpoint.is_none())
        .filter_map(|variant| {
            let label = variant.label.as_deref()?;
            Some((label, bits_per_weight(label)?))
        })
        .min_by(|left, right| left.1.total_cmp(&right.1))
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

/// How far a reported parameter count may fall below the file names or sizes before the
/// estimate stops trusting it.
const PARAMETER_DOUBT: u64 = 4;

/// The parameter count a file name states as a word, such as `35B` in `Qwen4-35B-A3B`: the
/// largest such word, so an active-parameter `A3B` never wins.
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
