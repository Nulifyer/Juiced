//! Optional companions of a GGUF model that Juiced binds at launch rather than through saved
//! arguments: a drafter for speculative decoding, a LoRA adapter, and leaving the vision
//! projector out for text-only use. Operators never pass `-md` or `--lora` themselves; these
//! rules decide when the attached file goes to the engine.

use crate::{
    artifacts::ArtifactRole, config::Provider, library::quant::DraftKind, profiles::GgufEvidence,
};
use std::path::Path;

/// The oldest llama.cpp build Juiced has installed. Its `-md` loads MTP, DFlash and EAGLE-3
/// drafters with `--spec-type draft-mtp`, `draft-dflash` and `draft-eagle3`, and
/// `--lora-scaled` takes `FNAME:SCALE` (checked in `common/arg.cpp` and
/// `common/speculative.cpp` at b11393 and b13046).
pub const FIRST_DRAFTER_BUILD: u32 = 11393;

/// The flag that keeps a projector out: llama.cpp's own spelling, so the engine also skips a
/// projector it would find on its own. An explicit `--mmproj` still loads beside it (b13046),
/// so Juiced leaves that out too.
pub const TEXT_ONLY: &str = "--no-mmproj";

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Supported,
    /// The engine drafts with separate files, but this build predates them.
    NeedsEngineUpdate,
    Unsupported,
}

/// Whether `provider` at build `build` (llama.cpp's `bNNNNN`, when known) can draft with a
/// separate drafter file. ik_llama.cpp, mistral.rs and Strata have no `-md` drafter path.
pub fn drafter_support(provider: Provider, build: Option<u32>) -> Support {
    match (provider, build) {
        (Provider::LlamaCpp, Some(build)) if build < FIRST_DRAFTER_BUILD => {
            Support::NeedsEngineUpdate
        }
        (Provider::LlamaCpp, _) => Support::Supported,
        _ => Support::Unsupported,
    }
}

/// Adapters load through `--lora`, which llama.cpp has had since before Juiced's first build.
pub fn adapter_support(provider: Provider) -> Support {
    match provider {
        Provider::LlamaCpp => Support::Supported,
        _ => Support::Unsupported,
    }
}

pub fn build_number(tag: &str) -> Option<u32> {
    let digits = tag.rsplit_once('b').map(|(_, digits)| digits)?;
    (!digits.is_empty() && digits.len() <= 6 && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let mut position = 0;
    let mut found = None;
    while position < args.len() {
        let argument = args[position].as_str();
        if let Some(value) = argument
            .strip_prefix(flag)
            .and_then(|rest| rest.strip_prefix('='))
        {
            found = Some(value);
        } else if argument == flag {
            found = args.get(position + 1).map(String::as_str);
        }
        position += 1;
    }
    found
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|argument| {
        argument == flag
            || argument
                .strip_prefix(flag)
                .is_some_and(|rest| rest.starts_with('='))
    })
}

pub fn text_only(args: &[String]) -> bool {
    has(args, TEXT_ONLY) || has(args, "--no-mmproj-auto")
}

pub fn without_projector(args: Vec<String>) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut position = 0;
    while position < args.len() {
        let argument = args[position].as_str();
        if matches!(argument, "--mmproj" | "-mm") {
            position += 2;
            continue;
        }
        if argument.starts_with("--mmproj=") || argument.starts_with("-mm=") {
            position += 1;
            continue;
        }
        kept.push(args[position].clone());
        position += 1;
    }
    kept
}

/// The drafting kind of an attached drafter: what its name or header says, else an MTP sidecar
/// when it shares the model's architecture. `None` lets llama.cpp detect the kind itself.
pub fn stored_draft_kind(
    name: &str,
    header: Option<&GgufEvidence>,
    target_architecture: Option<&str>,
) -> Option<DraftKind> {
    crate::library::resolve::draft_kind(name, header).or_else(|| {
        let architecture = header.and_then(|header| header.architecture.as_deref())?;
        (Some(architecture) == target_architecture).then_some(DraftKind::Mtp)
    })
}

pub fn read_header(path: &Path) -> Option<GgufEvidence> {
    let mut file = std::fs::File::open(path).ok()?;
    let bytes = file.metadata().ok()?.len();
    crate::profiles::read_gguf_evidence(&mut file, bytes, false).ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DrafterIdle {
    /// llama.cpp drafts for one request at a time in Juiced's setup; several slots run without.
    ParallelSlots,
    Engine,
    /// The operator chose a `--spec-type` with no separate draft model.
    OperatorSpecType,
}

/// Whether an attached drafter goes to the engine, and whether Juiced sets `--spec-type` from
/// its kind (an operator `--spec-type` wins).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrafterUse {
    Bound { set_spec_type: bool },
    Idle(DrafterIdle),
}

pub fn drafter_use(provider: Provider, saved: &[String], slots: u64) -> DrafterUse {
    if drafter_support(provider, None) != Support::Supported {
        return DrafterUse::Idle(DrafterIdle::Engine);
    }
    if slots > 1 {
        return DrafterUse::Idle(DrafterIdle::ParallelSlots);
    }
    match flag_value(saved, "--spec-type") {
        None => DrafterUse::Bound {
            set_spec_type: true,
        },
        Some(types)
            if types
                .split(',')
                .any(|kind| kind.trim().starts_with("draft-")) =>
        {
            DrafterUse::Bound {
                set_spec_type: false,
            }
        }
        Some(_) => DrafterUse::Idle(DrafterIdle::OperatorSpecType),
    }
}

/// One argument Juiced appends for an attached companion; the member's path replaces `member`
/// once the artifact set is bound, followed by `suffix`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Appended {
    pub flag: &'static str,
    pub member: String,
    pub suffix: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Launch {
    pub appended: Vec<Appended>,
    pub draft_kind: Option<DraftKind>,
    /// The bound drafter's kind when the operator's own `--spec-type` decides how it drafts.
    pub replaced_kind: Option<DraftKind>,
    pub drop_projector: bool,
}

/// The adapter scale Juiced writes, or `None` for llama.cpp's default of 1.
pub fn scale_suffix(scale: Option<f64>) -> Option<String> {
    scale
        .filter(|scale| scale.is_finite() && (*scale - 1.0).abs() > f64::EPSILON)
        .map(|scale| format!(":{scale}"))
}

/// `members` are the retained set's `(name, role, path)`; `scale` is the attached adapter's.
pub fn launch(
    provider: Provider,
    saved: &[String],
    slots: u64,
    members: &[(&str, ArtifactRole, &Path)],
    target_architecture: Option<&str>,
    scale: Option<f64>,
) -> Launch {
    let mut plan = Launch {
        drop_projector: text_only(saved),
        ..Launch::default()
    };
    if let Some((name, _, path)) = members
        .iter()
        .find(|(_, role, _)| *role == ArtifactRole::DraftModel)
        && let DrafterUse::Bound { set_spec_type } = drafter_use(provider, saved, slots)
    {
        plan.appended.push(Appended {
            flag: "-md",
            member: (*name).to_owned(),
            suffix: String::new(),
        });
        let kind = stored_draft_kind(name, read_header(path).as_ref(), target_architecture);
        if set_spec_type {
            plan.draft_kind = kind;
        } else {
            plan.replaced_kind = kind;
        }
    }
    if let Some((name, _, _)) = members
        .iter()
        .find(|(_, role, _)| *role == ArtifactRole::Adapter)
        && adapter_support(provider) == Support::Supported
    {
        let suffix = scale_suffix(scale);
        plan.appended.push(Appended {
            flag: if suffix.is_some() {
                "--lora-scaled"
            } else {
                "--lora"
            },
            member: (*name).to_owned(),
            suffix: suffix.unwrap_or_default(),
        });
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::test_gguf::Gguf;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn drafters_run_only_on_llama_cpp_builds_that_load_them() {
        assert_eq!(
            drafter_support(Provider::LlamaCpp, build_number("llama.cpp-b13046")),
            Support::Supported
        );
        assert_eq!(
            drafter_support(Provider::LlamaCpp, build_number("b9000")),
            Support::NeedsEngineUpdate
        );
        assert_eq!(
            drafter_support(Provider::LlamaCpp, None),
            Support::Supported
        );
        for provider in [Provider::IkLlamaCpp, Provider::MistralRs, Provider::Strata] {
            assert_eq!(drafter_support(provider, None), Support::Unsupported);
            assert_eq!(adapter_support(provider), Support::Unsupported);
        }
        assert_eq!(build_number("llama.cpp-b13046"), Some(13046));
        assert_eq!(build_number("v1.2"), None);
    }

    #[test]
    fn an_operator_spec_type_wins_and_parallel_slots_leave_the_drafter_out() {
        let saved = args(&["--model", "{model}"]);
        assert_eq!(
            drafter_use(Provider::LlamaCpp, &saved, 1),
            DrafterUse::Bound {
                set_spec_type: true
            }
        );
        assert_eq!(
            drafter_use(Provider::LlamaCpp, &saved, 4),
            DrafterUse::Idle(DrafterIdle::ParallelSlots)
        );
        assert_eq!(
            drafter_use(Provider::IkLlamaCpp, &saved, 1),
            DrafterUse::Idle(DrafterIdle::Engine)
        );
        assert_eq!(
            drafter_use(
                Provider::LlamaCpp,
                &args(&["--spec-type", "draft-dflash"]),
                1
            ),
            DrafterUse::Bound {
                set_spec_type: false
            }
        );
        assert_eq!(
            drafter_use(Provider::LlamaCpp, &args(&["--spec-type=ngram-mod"]), 1),
            DrafterUse::Idle(DrafterIdle::OperatorSpecType)
        );
    }

    #[test]
    fn the_drafter_kind_comes_from_its_name_header_or_shared_architecture() {
        let dflash = Gguf::model("dflash", None, 40).evidence(false);
        let sidecar = Gguf::model("qwen35", None, 18).evidence(false);
        assert_eq!(
            stored_draft_kind("draft.gguf", Some(&dflash), Some("qwen35")),
            Some(DraftKind::Dflash)
        );
        assert_eq!(
            stored_draft_kind("mtp-Model-Q8_0.gguf", None, None),
            Some(DraftKind::Mtp)
        );
        assert_eq!(
            stored_draft_kind("draft.gguf", Some(&sidecar), Some("qwen35")),
            Some(DraftKind::Mtp)
        );
        assert_eq!(
            stored_draft_kind("eagle3-Model.gguf", None, Some("llama")),
            Some(DraftKind::Eagle3)
        );
        assert_eq!(
            stored_draft_kind("draft.gguf", Some(&sidecar), Some("llama")),
            None
        );
    }

    #[test]
    fn text_only_drops_every_projector_binding() {
        let saved = args(&[
            "--model",
            "/m.gguf",
            "--mmproj",
            "/p.gguf",
            "-mm=/q.gguf",
            "--no-mmproj",
        ]);
        assert!(text_only(&saved));
        assert_eq!(
            without_projector(saved),
            args(&["--model", "/m.gguf", "--no-mmproj"])
        );
        assert!(!text_only(&args(&["--mmproj", "/p.gguf"])));
    }

    #[test]
    fn adapters_bind_with_their_scale_and_drafters_with_their_kind() {
        let directory = tempfile::tempdir().unwrap();
        let draft = directory.path().join("dflash-Model-Q8_0.gguf");
        std::fs::write(&draft, Gguf::model("dflash", None, 40).file(1, 512)).unwrap();
        let lora = directory.path().join("lora.gguf");
        std::fs::write(&lora, b"GGUF").unwrap();
        let members = [
            (
                "dflash-Model-Q8_0.gguf",
                ArtifactRole::DraftModel,
                draft.as_path(),
            ),
            ("lora.gguf", ArtifactRole::Adapter, lora.as_path()),
        ];
        let plan = launch(
            Provider::LlamaCpp,
            &[],
            1,
            &members,
            Some("qwen35"),
            Some(0.5),
        );
        assert_eq!(plan.draft_kind, Some(DraftKind::Dflash));
        assert_eq!(
            plan.appended,
            [
                Appended {
                    flag: "-md",
                    member: "dflash-Model-Q8_0.gguf".into(),
                    suffix: String::new()
                },
                Appended {
                    flag: "--lora-scaled",
                    member: "lora.gguf".into(),
                    suffix: ":0.5".into()
                },
            ]
        );
        let unscaled = launch(Provider::LlamaCpp, &[], 4, &members, None, Some(1.0));
        assert_eq!(
            unscaled.appended,
            [Appended {
                flag: "--lora",
                member: "lora.gguf".into(),
                suffix: String::new()
            }],
            "several slots leave the drafter out"
        );
        assert_eq!(
            launch(Provider::IkLlamaCpp, &[], 1, &members, None, None),
            Launch::default()
        );
    }
}
