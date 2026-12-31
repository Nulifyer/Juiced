//! Where each argument of a worker's launch command comes from, and which lower layers it
//! replaced.

use crate::config::Provider;
use crate::engines::memory::{DefaultEntry, DefaultSource};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Read from the model file's header, such as its trained context or MTP head.
    Header,
    /// A companion file chosen from the model's repository: projector, table or drafter.
    Repo,
    /// A measured recipe for this model.
    Recipe,
    /// A placement or memory decision for this machine.
    Hardware,
    /// How Juiced runs this engine: its address, model binding and declared defaults.
    Engine,
    /// What Tune measured as faster on this machine.
    Tune,
    /// Saved by the operator.
    Operator,
    /// Native Juiced's default for the model family.
    Family,
}

impl From<DefaultSource> for Source {
    fn from(source: DefaultSource) -> Self {
        match source {
            DefaultSource::Juiced => Self::Engine,
            DefaultSource::Family => Self::Family,
            DefaultSource::ModelFile => Self::Header,
            DefaultSource::Repo => Self::Repo,
            DefaultSource::Recipe => Self::Recipe,
            DefaultSource::Tuned => Self::Tune,
        }
    }
}

/// A value a lower layer offered for an option that a higher layer then set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Layer {
    pub value: Option<String>,
    pub source: Source,
    pub reason: String,
}

/// One argument of the launch command: a flag and its value, or a positional word with no
/// value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Argument {
    pub flag: String,
    pub value: Option<String>,
    pub source: Source,
    pub reason: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overridden: Vec<Layer>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Provenance(Vec<Argument>);

/// Option spellings an engine treats as one option, beyond llama.cpp's own aliases.
const ALIASES: &[&[&str]] = &[
    &["--ctx-size", "-c"],
    &["--gpu-layers", "--n-gpu-layers", "-ngl"],
    &["--threads", "-t"],
    &["--parallel", "-np"],
    &["--override-tensor", "-ot"],
    &["--tensor-split", "-ts"],
    &["--n-cpu-moe", "-ncmoe"],
    &["--cpu-moe", "-cmoe"],
    &["--model", "-m"],
    &["--mmproj", "-mm"],
    &["--fit", "-fit"],
];

fn same_option(left: &str, right: &str) -> bool {
    left == right
        || ALIASES
            .iter()
            .any(|group| group.contains(&left) && group.contains(&right))
        || (crate::engines::memory::has_flag(&[left.to_owned()], right))
}

impl Provenance {
    /// Records the argument as passed. This is the one call a new Juiced-chosen flag needs.
    pub fn push(
        &mut self,
        flag: impl Into<String>,
        value: Option<String>,
        source: Source,
        reason: impl Into<String>,
    ) {
        self.0.push(Argument {
            flag: flag.into(),
            value,
            source,
            reason: reason.into(),
            overridden: Vec::new(),
        });
    }

    /// Records a model default that was added to the command.
    pub fn push_default(&mut self, entry: &DefaultEntry) {
        self.push(
            entry.flag.clone(),
            entry.value.clone(),
            entry.source.into(),
            entry.explanation(),
        );
    }

    /// Notes what a lower layer wanted for an option the command already sets. Returns false
    /// when no argument names the option.
    pub fn overridden(
        &mut self,
        flag: &str,
        value: Option<String>,
        source: Source,
        reason: impl Into<String>,
    ) -> bool {
        let Some(argument) = self
            .0
            .iter_mut()
            .find(|argument| same_option(&argument.flag, flag))
        else {
            return false;
        };
        if argument.value == value && argument.source == source {
            return true;
        }
        argument.overridden.push(Layer {
            value,
            source,
            reason: reason.into(),
        });
        true
    }

    /// Replaces every argument naming the option with one new argument; the replaced ones
    /// become its overridden layers.
    pub fn replace(
        &mut self,
        flag: &str,
        value: Option<String>,
        source: Source,
        reason: impl Into<String>,
    ) {
        let mut overridden = Vec::new();
        self.0.retain(|argument| {
            if same_option(&argument.flag, flag) {
                overridden.extend(argument.overridden.iter().cloned());
                overridden.push(Layer {
                    value: argument.value.clone(),
                    source: argument.source,
                    reason: argument.reason.clone(),
                });
                false
            } else {
                true
            }
        });
        self.0.push(Argument {
            flag: flag.to_owned(),
            value,
            source,
            reason: reason.into(),
            overridden,
        });
    }

    /// Drops the arguments naming any of `options` and lists them under `flag`'s argument, for
    /// a switch that keeps them out of the command.
    pub fn exclude(
        &mut self,
        flag: &str,
        options: &[&str],
        source: Source,
        reason: impl Into<String>,
    ) {
        let mut removed = Vec::new();
        self.0.retain(|argument| {
            if options
                .iter()
                .any(|option| same_option(&argument.flag, option))
            {
                removed.push(Layer {
                    value: argument.value.clone(),
                    source: argument.source,
                    reason: argument.reason.clone(),
                });
                false
            } else {
                true
            }
        });
        let reason = reason.into();
        match self.0.iter_mut().find(|argument| argument.flag == flag) {
            Some(argument) => {
                argument.source = source;
                argument.reason = reason;
                argument.overridden.extend(removed);
            }
            None => self.0.push(Argument {
                flag: flag.to_owned(),
                value: None,
                source,
                reason,
                overridden: removed,
            }),
        }
    }

    pub fn find(&self, flag: &str) -> Option<&Argument> {
        self.0
            .iter()
            .find(|argument| same_option(&argument.flag, flag))
    }

    pub fn arguments(&self) -> &[Argument] {
        &self.0
    }

    /// Adds a row for each flag the final command carries that no layer recorded, such as
    /// arguments an engine-specific launcher appends.
    pub fn reconcile(&mut self, adapter: Provider, final_arguments: &[String]) {
        for (flag, value) in pairs(adapter, final_arguments) {
            if !flag.starts_with('-') || self.find(&flag).is_some() {
                continue;
            }
            self.push(flag, value, Source::Engine, ENGINE_LAUNCHER);
        }
    }
}

const ENGINE_LAUNCHER: &str = "Juiced adds this when it starts this engine.";

fn negative_number(token: &str) -> bool {
    token.len() > 1
        && token.starts_with('-')
        && token[1..]
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
}

/// Splits arguments into flag/value pairs. A token that is not a flag and follows none is a
/// positional word.
pub fn pairs(adapter: Provider, arguments: &[String]) -> Vec<(String, Option<String>)> {
    use crate::runtime_arguments::{Passthrough, passthrough};
    let mut found = Vec::new();
    let mut position = 0;
    while position < arguments.len() {
        let token = &arguments[position];
        position += 1;
        if !token.starts_with('-') || negative_number(token) {
            found.push((token.clone(), None));
            continue;
        }
        if token.starts_with("--")
            && let Some((flag, value)) = token.split_once('=')
        {
            found.push((flag.to_owned(), Some(value.to_owned())));
            continue;
        }
        let next = arguments.get(position);
        let takes_value = match passthrough(adapter, token) {
            Passthrough::Accepted(0) => false,
            Passthrough::Accepted(_) | Passthrough::Companion => next.is_some(),
            _ => next.is_some_and(|next| {
                !next.starts_with('-') || negative_number(next) || next.contains('{')
            }),
        };
        if takes_value {
            found.push((token.clone(), next.cloned()));
            position += 1;
        } else {
            found.push((token.clone(), None));
        }
    }
    found
}

/// What the model's file and this machine say, for explaining Juiced's choices.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub trained_context: Option<u64>,
}

const CONTEXT_FLAGS: &[&str] = &[
    "-c",
    "--ctx-size",
    "--max-model-len",
    "--ctx",
    "--context-length",
    "--max-seq-len",
];
const SLOT_FLAGS: &[&str] = &[
    "-np",
    "--parallel",
    "--max-num-seqs",
    "--max-running-requests",
    "--concurrency",
    "--max-seqs",
];
const PARSER_FLAGS: &[&str] = &[
    "--reasoning-parser",
    "--tool-call-parser",
    "--enable-auto-tool-choice",
    "--tool-parser",
];

pub fn is_context_flag(flag: &str) -> bool {
    CONTEXT_FLAGS.contains(&flag)
}

fn member(value: &str) -> Option<&str> {
    value
        .strip_prefix("{member:")
        .and_then(|rest| rest.strip_suffix('}'))
}

fn wiring(flag: &str, value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        value.contains("{model}") || value.contains("{port}") || value.contains("{cache}")
    }) || (matches!(flag, "--host" | "--listen-ip" | "--ip") && value == Some("127.0.0.1"))
}

/// Why Juiced chose this argument when it added the model.
pub fn juiced_reason(flag: &str, value: Option<&str>, facts: Facts) -> (Source, String) {
    let number = value.and_then(|value| value.parse::<u64>().ok());
    if CONTEXT_FLAGS.contains(&flag) {
        if number.is_some() && number == facts.trained_context {
            return (
                Source::Header,
                "The context the model was trained for, from its file header.".into(),
            );
        }
        return (
            Source::Hardware,
            "The largest context that fit this machine's memory budget when the model was added, at most 32,768 tokens."
                .into(),
        );
    }
    let text = match flag {
        "-ngl" | "--gpu-layers" | "--n-gpu-layers" if value == Some("0") => {
            return (
                Source::Hardware,
                "The engine build runs on the CPU, so no layers go to a GPU.".into(),
            );
        }
        "-ngl" | "--gpu-layers" | "--n-gpu-layers" => {
            return (Source::Hardware, "Every layer goes on the GPU.".into());
        }
        "-t" | "--threads" => {
            return (Source::Hardware, "One thread per physical CPU core.".into());
        }
        "--kv-cache-memory-bytes" | "--mem-fraction-static" => {
            return (
                Source::Hardware,
                "KV cache sized to this machine's memory budget when the model was added.".into(),
            );
        }
        "--enforce-eager" => {
            return (
                Source::Hardware,
                "ROCm builds start this engine without graph capture.".into(),
            );
        }
        "--ssd-streaming" => {
            return (
                Source::Hardware,
                "Experts stream from disk because the whole model does not fit in memory.".into(),
            );
        }
        "--vae-tiling" | "--diffusion-fa" => {
            return (
                Source::Hardware,
                "Saves GPU memory on Vulkan builds.".into(),
            );
        }
        "--require-gpu" => {
            return (
                Source::Hardware,
                "The engine runs on this machine's GPU.".into(),
            );
        }
        "--served-model-name" | "--alias" => "The name clients use for this model.",
        "--slots" => "Lets Juiced read the engine's slots for the console.",
        "--jinja" => "Uses the chat template stored in the model file.",
        "--metrics" => "Reports engine counters such as speculative-decoding acceptance.",
        _ if SLOT_FLAGS.contains(&flag) => {
            "How many requests Juiced lets this engine serve at once."
        }
        _ if PARSER_FLAGS.contains(&flag) => {
            return (
                Source::Family,
                "The reasoning or tool parser for this checkpoint's architecture.".into(),
            );
        }
        _ => "Juiced's launch setting for this engine.",
    };
    (Source::Engine, text.into())
}

fn operator_reason(adapter: Provider, flag: &str) -> String {
    if let Some(setting) = crate::engine_settings::settings(adapter)
        .iter()
        .find(|setting| crate::engine_settings::manages_setting(setting, flag))
    {
        return format!("Saved in the engine settings ({}).", setting.label);
    }
    if crate::profiles::option_field(flag).is_some() {
        "Saved in the launch settings.".into()
    } else {
        "Saved as an extra argument.".into()
    }
}

fn companion_reason(flag: &str, name: &str) -> String {
    match flag {
        "--mmproj" | "-mm" => format!("Vision projector {name}, chosen from the repository."),
        "--ple" | "--shard" => format!("N-gram table {name}, chosen from the repository."),
        "-md" | "--model-draft" => format!("Draft model {name}, chosen from the repository."),
        "--lora" | "--lora-scaled" => format!("Adapter {name}, chosen from the repository."),
        _ => format!("Companion file {name}, chosen from the repository."),
    }
}

/// The provenance of a profile's saved arguments (its template, with launch options applied
/// and placeholders unresolved). `origin` is the template as Juiced built it when the model was
/// added; an argument that differs from it was saved later by the operator.
pub fn template(
    adapter: Provider,
    arguments: &[String],
    origin: Option<&[String]>,
    facts: Facts,
) -> Provenance {
    let origin = origin.map(|origin| pairs(adapter, origin));
    let mut provenance = Provenance::default();
    for (flag, value) in pairs(adapter, arguments) {
        if let Some(name) = value.as_deref().and_then(member) {
            let reason = companion_reason(&flag, name);
            provenance.push(flag, value, Source::Repo, reason);
            continue;
        }
        if wiring(&flag, value.as_deref()) || (!flag.starts_with('-') && value.is_none()) {
            provenance.push(
                flag,
                value,
                Source::Engine,
                "How Juiced starts the worker privately and points it at the model.",
            );
            continue;
        }
        let registered = origin.as_ref().and_then(|origin| {
            origin
                .iter()
                .find(|(registered, _)| same_option(registered, &flag))
        });
        match (registered, &origin) {
            (Some((_, registered)), _) if *registered == value => {
                let (source, reason) = juiced_reason(&flag, value.as_deref(), facts);
                provenance.push(flag, value, source, reason);
            }
            (Some((registered_flag, registered)), _) => {
                let (source, reason) = juiced_reason(registered_flag, registered.as_deref(), facts);
                let mut argument = Argument {
                    reason: operator_reason(adapter, &flag),
                    flag,
                    value,
                    source: Source::Operator,
                    overridden: Vec::new(),
                };
                argument.overridden.push(Layer {
                    value: registered.clone(),
                    source,
                    reason,
                });
                provenance.0.push(argument);
            }
            (None, Some(_)) => {
                let reason = operator_reason(adapter, &flag);
                provenance.push(flag, value, Source::Operator, reason);
            }
            (None, None) if matches!(flag.as_str(), "--slots" | "--jinja") => {
                let (source, reason) = juiced_reason(&flag, value.as_deref(), facts);
                provenance.push(flag, value, source, reason);
            }
            (None, None) => provenance.push(
                flag,
                value,
                Source::Operator,
                "Saved with this model. It was added before Juiced recorded its own choices, so this may also be one of them.",
            ),
        }
    }
    if let Some(trained) = facts.trained_context
        && let Some(argument) = provenance
            .0
            .iter_mut()
            .find(|argument| CONTEXT_FLAGS.contains(&argument.flag.as_str()))
        && argument.value.as_deref() != Some(trained.to_string().as_str())
    {
        argument.overridden.push(Layer {
            value: Some(trained.to_string()),
            source: Source::Header,
            reason: "The context the model was trained for, from its file header.".into(),
        });
    }
    provenance
}

/// Where a model's weights go when they do not all fit in GPU memory.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Placement {
    /// CPU builds and engines that place no layers keep their launch as is.
    #[default]
    NotApplicable,
    /// `llama-fit-params` found that every layer fits on the GPU.
    Fits { reason: String },
    /// Juiced passes `llama-fit-params`' placement explicitly.
    Applied {
        #[serde(flatten)]
        placement: crate::engines::memory::FitPlacement,
        reason: String,
    },
    /// The engine places the layers itself at load, leaving `margin_mib` free on each GPU.
    Engine { margin_mib: u64, reason: String },
    /// A higher layer (operator, Tune or a recipe) set the placement, so Juiced leaves it.
    Kept { source: Source, reason: String },
    /// `llama-fit-params` was missing or failed; the launch keeps today's placement.
    Unavailable { code: String, reason: String },
}

const FIT_OFF: &str = "Juiced passes llama-fit-params' placement itself, so the engine does not change it again at load.";

/// Removes every occurrence of `flags` (and their values) from `args`.
pub fn without(args: &[String], flags: &[&str]) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    let mut position = 0;
    while position < args.len() {
        let (flag, inline) = args[position]
            .split_once('=')
            .map_or((args[position].as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        if flags.contains(&flag) {
            let switch = matches!(flag, "-cmoe" | "--cpu-moe");
            position += if inline.is_some() || switch { 1 } else { 2 };
        } else {
            kept.push(args[position].clone());
            position += 1;
        }
    }
    kept
}

/// Joins every tensor override into one `-ot` at the first one's place. Current llama.cpp
/// builds keep only the last `-ot` they are given, which would drop a recipe's or operator's
/// overrides whenever a placement adds its own.
pub fn merge_overrides(args: &mut Vec<String>) {
    let mut values = Vec::new();
    let mut first = None;
    let mut kept = Vec::with_capacity(args.len());
    let mut position = 0;
    while position < args.len() {
        let (flag, inline) = args[position]
            .split_once('=')
            .map_or((args[position].as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        if matches!(flag, "-ot" | "--override-tensor") {
            first.get_or_insert(kept.len());
            match inline {
                Some(value) => values.push(value.to_owned()),
                None => values.extend(args.get(position + 1).cloned()),
            }
            position += if inline.is_some() { 1 } else { 2 };
        } else {
            kept.push(args[position].clone());
            position += 1;
        }
    }
    if let Some(at) = first.filter(|_| values.len() > 1) {
        kept.splice(at..at, ["-ot".to_owned(), values.join(",")]);
        *args = kept;
    }
}

impl Placement {
    /// Puts an applied placement into the launch: the computed GPU layers replace the saved
    /// ones, expert overrides follow any recipe or Tune overrides, and `--fit off` keeps the
    /// engine from adjusting it again.
    pub fn apply(&self, args: &mut Vec<String>, provenance: &mut Provenance) {
        if let Self::Engine { margin_mib, reason } = self {
            args.extend([
                "--fit".to_owned(),
                "--fit-margin".to_owned(),
                margin_mib.to_string(),
            ]);
            provenance.push("--fit", None, Source::Hardware, reason.clone());
            provenance.push(
                "--fit-margin",
                Some(margin_mib.to_string()),
                Source::Hardware,
                "GPU memory in MiB the engine leaves free, including what the projector needs.",
            );
            return;
        }
        let Self::Applied { placement, reason } = self else {
            return;
        };
        *args = without(
            args,
            &["-ngl", "--gpu-layers", "--n-gpu-layers", "-fit", "--fit"],
        );
        if !args.iter().any(|argument| {
            CONTEXT_FLAGS.contains(
                &argument
                    .split_once('=')
                    .map_or(argument.as_str(), |(flag, _)| flag),
            )
        }) && placement.context > 0
        {
            args.extend(["-c".to_owned(), placement.context.to_string()]);
            provenance.push(
                "-c",
                Some(placement.context.to_string()),
                Source::Hardware,
                "The context llama-fit-params left room for with this placement.",
            );
        }
        if let Some(ubatch) = placement.ubatch {
            *args = without(args, &["-ub", "--ubatch-size"]);
            args.extend(["--ubatch-size".to_owned(), ubatch.to_string()]);
            provenance.replace(
                "--ubatch-size",
                Some(ubatch.to_string()),
                Source::Hardware,
                "Juiced's larger GPU prompt batch would have moved more layers off the GPU than llama.cpp's smaller batch does.",
            );
        }
        args.extend(["-ngl".to_owned(), placement.gpu_layers.to_string()]);
        provenance.replace(
            "-ngl",
            Some(placement.gpu_layers.to_string()),
            Source::Hardware,
            reason.clone(),
        );
        if let Some(split) = &placement.tensor_split {
            args.extend(["-ts".to_owned(), split.clone()]);
            provenance.push(
                "-ts",
                Some(split.clone()),
                Source::Hardware,
                "How llama-fit-params shares the layers between GPUs.",
            );
        }
        if !placement.overrides.is_empty() {
            let value = placement.overrides.join(",");
            args.extend(["-ot".to_owned(), value.clone()]);
            provenance.push(
                "-ot",
                Some(value),
                Source::Hardware,
                "Expert weights llama-fit-params keeps in system memory so the rest fits on the GPU.",
            );
        }
        args.extend(["--fit".to_owned(), "off".to_owned()]);
        provenance.push("--fit", Some("off".into()), Source::Hardware, FIT_OFF);
    }
}

/// How a placeholder reads in the console: the model file's name, a companion's name, or a
/// note for values Juiced assigns at each start.
pub fn display(value: &str, model: &str) -> String {
    if let Some(name) = member(value) {
        return name.to_owned();
    }
    if let Some((name, suffix)) = value
        .strip_prefix("{member:")
        .and_then(|rest| rest.split_once('}'))
    {
        return format!("{name}{suffix}");
    }
    value
        .replace("{model}", model)
        .replace("{port}", "(private port)")
        .replace("{cache}", "(cache folder)")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    fn row<'a>(provenance: &'a Provenance, flag: &str) -> &'a Argument {
        provenance.find(flag).unwrap()
    }

    #[test]
    fn tensor_overrides_join_into_one_argument_in_order() {
        let mut launch = args(
            "--jinja -ot per_layer_token_embd=CPU -ngl 42 --override-tensor=blk\\.15\\.ffn_.*=CPU -ot blk\\.16\\.ffn_.*=CPU --fit off",
        );
        merge_overrides(&mut launch);
        assert_eq!(
            launch,
            args(
                "--jinja -ot per_layer_token_embd=CPU,blk\\.15\\.ffn_.*=CPU,blk\\.16\\.ffn_.*=CPU -ngl 42 --fit off"
            )
        );
        let mut single = args("-ot per_layer_token_embd=CPU --jinja");
        merge_overrides(&mut single);
        assert_eq!(single, args("-ot per_layer_token_embd=CPU --jinja"));
    }

    #[test]
    fn a_registered_argument_keeps_juiced_s_reason_and_a_changed_one_is_the_operators() {
        let origin = args(
            "--host 127.0.0.1 --port {port} --model {model} --slots --jinja --mmproj {member:mmproj-F16.gguf} -c 32768 -ngl 41 -np 1",
        );
        let saved = args(
            "--host 127.0.0.1 --port {port} --model {model} --slots --jinja --mmproj {member:mmproj-F16.gguf} -c 8192 -ngl 41 -np 1 --top-k 20",
        );
        let provenance = template(
            Provider::LlamaCpp,
            &saved,
            Some(&origin),
            Facts {
                trained_context: Some(262_144),
            },
        );
        assert_eq!(row(&provenance, "--port").source, Source::Engine);
        assert_eq!(row(&provenance, "--mmproj").source, Source::Repo);
        assert!(
            row(&provenance, "--mmproj")
                .reason
                .contains("mmproj-F16.gguf")
        );
        assert_eq!(row(&provenance, "-ngl").source, Source::Hardware);
        assert_eq!(row(&provenance, "-np").source, Source::Engine);
        assert_eq!(row(&provenance, "--top-k").source, Source::Operator);
        let context = row(&provenance, "-c");
        assert_eq!(context.source, Source::Operator);
        assert_eq!(context.value.as_deref(), Some("8192"));
        assert_eq!(
            context
                .overridden
                .iter()
                .map(|layer| (layer.value.as_deref(), layer.source))
                .collect::<Vec<_>>(),
            [
                (Some("32768"), Source::Hardware),
                (Some("262144"), Source::Header)
            ]
        );
    }

    #[test]
    fn the_trained_context_is_the_header_s_choice() {
        let saved = args("--model {model} -c 40960");
        let provenance = template(
            Provider::LlamaCpp,
            &saved,
            Some(&saved),
            Facts {
                trained_context: Some(40960),
            },
        );
        let context = row(&provenance, "-c");
        assert_eq!(context.source, Source::Header);
        assert!(context.overridden.is_empty());
    }

    #[test]
    fn engine_settings_and_vllm_parsers_carry_their_own_reasons() {
        let origin = args(
            "-I -B -m vllm.entrypoints.openai.api_server serve {model} --port {port} --max-model-len 32768 --reasoning-parser qwen3",
        );
        let mut saved = origin.clone();
        saved.extend(args("--enable-prefix-caching"));
        let provenance = template(Provider::Vllm, &saved, Some(&origin), Facts::default());
        assert_eq!(row(&provenance, "serve").source, Source::Engine);
        assert_eq!(
            row(&provenance, "--reasoning-parser").source,
            Source::Family
        );
        let caching = row(&provenance, "--enable-prefix-caching");
        assert_eq!(caching.source, Source::Operator);
        assert!(caching.reason.starts_with("Saved in the engine settings"));
    }

    #[test]
    fn without_a_registration_record_saved_values_are_the_operators() {
        let saved = args("--model {model} --slots -c 4096 --temp 0.7");
        let provenance = template(Provider::LlamaCpp, &saved, None, Facts::default());
        assert_eq!(row(&provenance, "--slots").source, Source::Engine);
        assert_eq!(row(&provenance, "-c").source, Source::Operator);
        assert_eq!(row(&provenance, "--temp").source, Source::Operator);
    }

    #[test]
    fn replace_keeps_the_earlier_value_as_an_overridden_layer() {
        let mut provenance = Provenance::default();
        provenance.push("-ngl", Some("41".into()), Source::Hardware, "Every layer.");
        provenance.replace("--gpu-layers", Some("20".into()), Source::Hardware, "Fit.");
        assert_eq!(provenance.arguments().len(), 1);
        let row = &provenance.arguments()[0];
        assert_eq!(row.value.as_deref(), Some("20"));
        assert_eq!(row.overridden[0].value.as_deref(), Some("41"));
    }

    #[test]
    fn pairs_keep_negative_values_and_split_switches() {
        let found = pairs(
            Provider::LlamaCpp,
            &args("--slots -fa on --reasoning-budget -1 --metrics serve"),
        );
        assert_eq!(
            found,
            [
                ("--slots".to_owned(), None),
                ("-fa".to_owned(), Some("on".to_owned())),
                ("--reasoning-budget".to_owned(), Some("-1".to_owned())),
                ("--metrics".to_owned(), None),
                ("serve".to_owned(), None),
            ]
        );
    }

    #[test]
    fn placeholders_read_as_names() {
        assert_eq!(
            display("{member:mmproj-F16.gguf}", "m.gguf"),
            "mmproj-F16.gguf"
        );
        assert_eq!(display("{model}", "m.gguf"), "m.gguf");
        assert_eq!(display("{port}", "m.gguf"), "(private port)");
    }
}
