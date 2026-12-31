//! What a client needs to register a model: per-request context, output limit and the chat
//! features its template supports. Every value names its evidence; nothing is guessed.

use crate::protocols::label;
use serde_json::{Value, json};

/// Version of the discovery fields on catalog, model list and capability entries.
pub const SCHEMA_VERSION: u32 = 1;

/// Strings a template uses to render reasoning content. Rendering it does not show that the
/// model reasons: many templates only carry earlier reasoning through the history.
const REASONING_MARKERS: [&str; 10] = [
    "enable_thinking",
    "<think>",
    "</think>",
    "reasoning_content",
    "<|channel|>",
    "[THINK]",
    "<|START_THINKING|>",
    "<seed:think>",
    "reasoning_effort",
    "thinking_budget",
];

/// Opening tags that, written after `add_generation_prompt`, start the reply in reasoning.
const REASONING_OPENERS: [&str; 4] = ["<think>", "[THINK]", "<|START_THINKING|>", "<seed:think>"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemplateFacts {
    /// The template has a reasoning switch or starts the reply in reasoning.
    pub thinking: bool,
    /// The template renders reasoning content somewhere.
    pub renders_reasoning: bool,
    /// The generation prompt opens a reasoning block.
    pub opens_reasoning: bool,
    pub thinking_control: Option<&'static str>,
    pub tools: bool,
    /// The levels the template names in a check that refuses every other word.
    pub effort_levels: Option<Vec<String>>,
    /// The level the template uses when a request names none.
    pub effort_default: Option<String>,
    /// The `reasoning_effort` word that turns thinking off.
    pub effort_off: Option<String>,
    pub digest: String,
}

fn quoted_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['\'', '"']) {
        let quote = rest.as_bytes()[start] as char;
        let Some(length) = rest[start + 1..].find(quote) else {
            break;
        };
        words.push(rest[start + 1..start + 1 + length].to_owned());
        rest = &rest[start + length + 2..];
    }
    words
}

/// The words of a `reasoning_effort not in (...)` check whose branch raises an error. Any other
/// mention of a word does not show that it is a level.
fn declared_efforts(template: &str) -> Vec<String> {
    const CHECK: &str = "reasoning_effort not in ";
    template
        .match_indices(CHECK)
        .find_map(|(at, _)| {
            let rest = &template[at + CHECK.len()..];
            let close = match rest.chars().next()? {
                '(' => ')',
                '[' => ']',
                _ => return None,
            };
            let end = rest.find(close)?;
            let branch = &rest[end..];
            let branch = &branch[..branch.find("endif").unwrap_or(branch.len())];
            branch
                .contains("raise_exception")
                .then(|| quoted_words(&rest[1..end]))
        })
        .unwrap_or_default()
}

fn declared_default(template: &str) -> Option<String> {
    [
        "reasoning_effort if reasoning_effort is not none else ",
        "reasoning_effort if reasoning_effort is defined else ",
        "reasoning_effort if reasoning_effort else ",
        "reasoning_effort | default(",
        "reasoning_effort|default(",
        "set reasoning_effort = ",
    ]
    .iter()
    .find_map(|form| {
        template.match_indices(form).find_map(|(at, _)| {
            let rest = &template[at + form.len()..];
            rest.starts_with(['\'', '"'])
                .then(|| quoted_words(rest).into_iter().next())
                .flatten()
                .filter(|word| EFFORT_SCALE.contains(&word.as_str()))
        })
    })
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn template_facts(template: &str) -> TemplateFacts {
    let renders_reasoning = REASONING_MARKERS
        .iter()
        .any(|marker| template.contains(marker));
    let opens_reasoning = template
        .rfind("add_generation_prompt")
        .map(|start| &template[start..])
        .is_some_and(|prompt| REASONING_OPENERS.iter().any(|tag| prompt.contains(tag)));
    let thinking_control = if template.contains("enable_thinking") {
        Some("chat_template_kwargs.enable_thinking")
    } else if template.contains("reasoning_effort") {
        Some("reasoning_effort")
    } else {
        None
    };
    let declared = declared_efforts(template);
    let levels: Vec<String> = EFFORT_SCALE
        .iter()
        .filter(|level| declared.iter().any(|word| word == *level))
        .map(|level| (*level).to_owned())
        .collect();
    let compares = |word: &str| {
        ["'", "\""]
            .iter()
            .any(|quote| template.contains(&format!("reasoning_effort == {quote}{word}{quote}")))
    };
    TemplateFacts {
        effort_levels: (!levels.is_empty()).then_some(levels),
        effort_default: declared_default(template),
        effort_off: ["none", "off"]
            .into_iter()
            .find(|word| declared.iter().any(|declared| declared == word) || compares(word))
            .map(str::to_owned),
        digest: digest(template.as_bytes()),
        thinking: thinking_control.is_some()
            || opens_reasoning
            || template.contains("thinking_budget"),
        renders_reasoning,
        opens_reasoning,
        thinking_control,
        tools: template.contains("tools") && template.contains("tool_call"),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchFacts {
    pub context: Option<u64>,
    /// `None` means llama-server chooses: four slots sharing one unified cache.
    pub slots: Option<u64>,
    pub kv_unified: Option<bool>,
    pub kv_per_slot: Option<u64>,
    pub predict: Option<u64>,
    pub template_override: bool,
    pub inline_template: Option<String>,
    /// The value of the last `--chat-template` or `--chat-template-file`.
    pub template_source: Option<String>,
    pub jinja: bool,
    pub thinking: Option<&'static str>,
    pub effort: Option<String>,
}

const VALUE_FLAGS: [&str; 16] = [
    "-c",
    "--ctx-size",
    "-np",
    "--parallel",
    "--kv-unified-per-slot",
    "-n",
    "--predict",
    "--n-predict",
    "--chat-template",
    "--chat-template-file",
    "-rea",
    "--reasoning",
    "--reasoning-budget",
    "--chat-template-kwargs",
    "--reasoning-format",
    "--model",
];

fn positive(value: &str) -> Option<u64> {
    value.parse::<u64>().ok().filter(|value| *value > 0)
}

impl LaunchFacts {
    pub fn read(args: &[String]) -> Self {
        let mut facts = Self {
            jinja: true,
            ..Self::default()
        };
        let mut budget_off = false;
        let mut kwargs_thinking = None;
        let mut position = 0;
        while position < args.len() {
            let (flag, inline) = args[position]
                .split_once('=')
                .map_or((args[position].as_str(), None), |(flag, value)| {
                    (flag, Some(value))
                });
            if !VALUE_FLAGS.contains(&flag) {
                match flag {
                    "-kvu" | "--kv-unified" => facts.kv_unified = Some(true),
                    "-no-kvu" | "--no-kv-unified" => facts.kv_unified = Some(false),
                    "--jinja" => facts.jinja = true,
                    "--no-jinja" => facts.jinja = false,
                    _ => {}
                }
                position += 1;
                continue;
            }
            let value = inline.or_else(|| args.get(position + 1).map(String::as_str));
            position += if inline.is_some() { 1 } else { 2 };
            let Some(value) = value else { break };
            match flag {
                "-c" | "--ctx-size" => facts.context = positive(value),
                "-np" | "--parallel" => facts.slots = positive(value),
                "--kv-unified-per-slot" => facts.kv_per_slot = positive(value),
                "-n" | "--predict" | "--n-predict" => facts.predict = positive(value),
                "--chat-template" => {
                    facts.template_override = true;
                    facts.template_source = Some(value.to_owned());
                    facts.inline_template =
                        (value.contains("{%") || value.contains("{{")).then(|| value.to_owned());
                }
                "--chat-template-file" => {
                    facts.template_override = true;
                    facts.template_source = Some(value.to_owned());
                    facts.inline_template = None;
                }
                "-rea" | "--reasoning" => {
                    facts.thinking = match value {
                        "on" | "true" | "1" | "enabled" => Some("on"),
                        "off" | "false" | "0" | "disabled" => Some("off"),
                        _ => None,
                    }
                }
                "--reasoning-budget" => budget_off = value == "0",
                "--chat-template-kwargs" => {
                    let kwargs = serde_json::from_str::<Value>(value).unwrap_or_default();
                    kwargs_thinking = kwargs["enable_thinking"]
                        .as_bool()
                        .map(|enabled| if enabled { "on" } else { "off" });
                    facts.effort = kwargs["reasoning_effort"].as_str().map(str::to_owned);
                }
                _ => {}
            }
        }
        facts.thinking = facts
            .thinking
            .or(budget_off.then_some("off"))
            .or(kwargs_thinking);
        facts
    }
}

fn pad(tokens: u64) -> u64 {
    tokens.div_ceil(256).saturating_mul(256)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPlan {
    pub slots: u64,
    pub unified: bool,
    pub per_request: Option<u64>,
    /// The engine sizes the context itself (`--fit` may shrink it below the training size).
    pub automatic: bool,
}

/// Mirrors llama-server: the total is padded to 256 tokens, then split between slots unless the
/// cache is unified, then capped by `--kv-unified-per-slot` and the training context.
pub fn context_plan(launch: &LaunchFacts, trained: Option<u64>) -> ContextPlan {
    let slots = launch.slots.unwrap_or(4);
    let unified = launch.kv_unified.unwrap_or(launch.slots.is_none());
    let (total, automatic) = match (launch.context, launch.kv_per_slot) {
        (Some(context), _) => (Some(context), false),
        (None, Some(per_slot)) => (Some(per_slot.saturating_mul(slots)), false),
        (None, None) => (trained, true),
    };
    let per_request = total.map(|total| {
        let padded = pad(total);
        let sequence = if unified {
            padded
        } else {
            pad(padded / slots).max(256)
        };
        let capped = launch
            .kv_per_slot
            .map_or(sequence, |limit| sequence.min(limit));
        trained.map_or(capped, |trained| capped.min(trained))
    });
    ContextPlan {
        slots,
        unified,
        per_request,
        automatic,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineFacts {
    pub per_request: Option<u64>,
    pub slots: Option<u64>,
    pub template: Option<TemplateFacts>,
    pub tools: Option<bool>,
    pub vision: Option<bool>,
    /// Effort values the template renders distinctly, from `chat_template_caps`. Empty when the
    /// engine found none, `None` when it does not report them.
    pub effort_levels: Option<Vec<String>>,
    pub effort_policy: Option<EffortPolicy>,
}

/// Reads the llama-server `/props` fields that describe one request: the slot context
/// (`default_generation_settings.n_ctx`), the effective chat template and its rendered caps.
pub fn engine_facts(props: &Value) -> EngineFacts {
    let number = |value: Option<&Value>| value.and_then(Value::as_u64).filter(|value| *value > 0);
    let template = props
        .get("chat_template")
        .and_then(Value::as_str)
        .filter(|template| !template.is_empty())
        .map(template_facts);
    let caps = props.get("chat_template_caps");
    let tools = caps.and_then(|caps| {
        Some(caps.get("supports_tools")?.as_bool()? && caps.get("supports_tool_calls")?.as_bool()?)
    });
    EngineFacts {
        per_request: number(props.pointer("/default_generation_settings/n_ctx")),
        slots: number(props.get("total_slots")),
        tools: tools.or(template.as_ref().map(|facts| facts.tools)),
        template,
        vision: props.pointer("/modalities/vision").and_then(Value::as_bool),
        effort_levels: caps
            .and_then(|caps| caps.get("reasoning_effort_levels"))
            .and_then(Value::as_array)
            .map(|levels| {
                levels
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            }),
        effort_policy: caps.and_then(|caps| effort_policy(caps, props)),
    }
}

/// What a loaded template does with `reasoning_effort`, from llama-server's own probe of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffortPolicy {
    levels: Vec<String>,
    /// The template of a model that refuses levels: a word it quotes is one it may accept.
    strict_template: Option<String>,
}

fn effort_policy(caps: &Value, props: &Value) -> Option<EffortPolicy> {
    let words = |key: &str| -> Vec<String> {
        caps.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let levels = words("reasoning_effort_levels");
    if levels.is_empty() {
        return None;
    }
    let strict = !words("reasoning_effort_rejected").is_empty();
    Some(EffortPolicy {
        levels,
        strict_template: props["chat_template"]
            .as_str()
            .filter(|_| strict)
            .map(str::to_owned),
    })
}

pub(crate) const EFFORT_SCALE: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

pub(crate) fn thinking_off(word: &str) -> bool {
    matches!(word.trim().to_ascii_lowercase().as_str(), "none" | "off")
}

impl EffortPolicy {
    /// The word to send for `requested`, or `None` when the template cannot take it.
    /// Between two equally near levels the higher one wins.
    fn resolve(&self, requested: &str) -> Option<String> {
        let word = requested.trim().to_ascii_lowercase();
        if thinking_off(&word) || self.levels.contains(&word) {
            return Some(word);
        }
        let rank = |word: &str| EFFORT_SCALE.iter().position(|level| *level == word);
        if let Some(wanted) = rank(&word)
            && let Some((_, level)) = self
                .levels
                .iter()
                .filter_map(|level| Some((rank(level)?, level)))
                .min_by_key(|(at, _)| (at.abs_diff(wanted), std::cmp::Reverse(*at)))
        {
            return Some(level.clone());
        }
        let Some(template) = &self.strict_template else {
            return Some(requested.to_owned());
        };
        [requested, &word]
            .into_iter()
            .find(|word| {
                template.contains(&format!("'{word}'")) || template.contains(&format!("\"{word}\""))
            })
            .map(str::to_owned)
    }
}

/// Where a model's levels are known from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LevelSource {
    Engine,
    Remembered,
    Template,
}

impl LevelSource {
    pub fn name(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Remembered => "remembered",
            Self::Template => "template",
        }
    }
}

/// Every way a client can ask this model to think, each with the request fields that ask for it.
pub fn thinking_choices(facts: &TemplateFacts, levels: &[String]) -> Vec<Value> {
    let switch = facts.thinking_control == Some("chat_template_kwargs.enable_thinking");
    let turn = |on: bool| json!({"chat_template_kwargs": {"enable_thinking": on}});
    let choice = |value: &str, request: Value| json!({"value": value, "request": request});
    // Some engines count "none" as a level.
    let off = levels.iter().find(|level| thinking_off(level));
    let levels: Vec<&String> = levels.iter().filter(|level| !thinking_off(level)).collect();
    if switch && levels.len() < 2 {
        return vec![choice("none", turn(false)), choice("on", turn(true))];
    }
    let mut choices = Vec::new();
    if switch {
        choices.push(choice("none", turn(false)));
    } else if let Some(word) = off.or(facts.effort_off.as_ref()) {
        choices.push(choice("none", json!({"reasoning_effort": word})));
    }
    choices.extend(levels.iter().map(|level| {
        // A launch can turn thinking off, and a level alone does not turn it back on.
        let mut request = if switch { turn(true) } else { json!({}) };
        request["reasoning_effort"] = json!(level);
        choice(level, request)
    }));
    if choices.len() > 1 {
        choices
    } else {
        Vec::new()
    }
}

/// The listed choice a level comes to, by the rule that maps a request's level.
pub fn nearest_choice(listed: &[String], level: &str) -> Option<String> {
    let has = |value: &str| listed.iter().any(|choice| choice == value);
    if thinking_off(level) {
        return has("none").then(|| "none".to_owned());
    }
    if has("on") {
        return Some("on".to_owned());
    }
    let policy = EffortPolicy {
        levels: listed
            .iter()
            .filter(|choice| *choice != "none")
            .cloned()
            .collect(),
        strict_template: None,
    };
    policy.resolve(level).filter(|level| has(level))
}

/// The choice a request gets when it says nothing about thinking, or `None` when nothing says.
/// `saved` is the level Juiced adds to such a request.
pub fn default_choice(
    facts: &TemplateFacts,
    levels: &[String],
    launch: &LaunchFacts,
    saved: Option<&str>,
) -> Option<String> {
    let listed: Vec<String> = thinking_choices(facts, levels)
        .iter()
        .filter_map(|choice| choice["value"].as_str().map(str::to_owned))
        .collect();
    let level = saved.or(match launch.thinking {
        Some("off") => Some("none"),
        _ => launch.effort.as_deref(),
    });
    if let Some(level) = level {
        return nearest_choice(&listed, level);
    }
    let own = facts.effort_default.as_deref().unwrap_or("on");
    listed
        .iter()
        .find(|choice| *choice == own || *choice == "on")
        .cloned()
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct EffortChange {
    pub body: Option<Vec<u8>>,
    pub warnings: Vec<String>,
}

const EFFORT_PLACES: [&str; 3] = [
    "/reasoning_effort",
    "/chat_template_kwargs/reasoning_effort",
    "/reasoning/effort",
];

fn remove_effort(body: &mut Value) {
    for (parent, key) in [
        ("", "reasoning_effort"),
        ("/chat_template_kwargs", "reasoning_effort"),
        ("/reasoning", "effort"),
    ] {
        if let Some(object) = body.pointer_mut(parent).and_then(Value::as_object_mut) {
            object.remove(key);
        }
    }
}

/// Fits a request's reasoning level to the loaded template. `ignored` is set for a level that
/// came from another protocol: without a policy the engine never sees it, since some refuse the
/// field, and the text says why. An explicit thinking switch wins over a level that contradicts it, because templates
/// raise an error for the pair. `Err` carries the message for a word the template cannot take.
pub fn fit_effort(
    body: &[u8],
    policy: Option<&EffortPolicy>,
    ignored: Option<&str>,
) -> Result<EffortChange, String> {
    let unchanged = Ok(EffortChange::default());
    if !contains(body, b"effort\"") || (policy.is_none() && ignored.is_none()) {
        return unchanged;
    }
    let Ok(mut value) = serde_json::from_slice::<Value>(body) else {
        return unchanged;
    };
    let requested: Vec<(&str, String)> = EFFORT_PLACES
        .iter()
        .filter_map(|place| Some((*place, value.pointer(place)?.as_str()?.to_owned())))
        .collect();
    let Some((_, first)) = requested.first() else {
        return unchanged;
    };
    let mut warnings = Vec::new();
    let mut changed = false;
    let Some(policy) = policy else {
        warnings.push(format!(
            "Ignored effort {}: {}",
            label(first),
            ignored.unwrap_or_default()
        ));
        remove_effort(&mut value);
        return Ok(EffortChange {
            body: serde_json::to_vec(&value).ok(),
            warnings,
        });
    };
    let switch = value
        .pointer("/chat_template_kwargs/enable_thinking")
        .and_then(Value::as_bool);
    let reads_switch = policy
        .strict_template
        .as_ref()
        .is_some_and(|template| template.contains("enable_thinking"));
    let conflict = switch
        .filter(|_| reads_switch)
        .is_some_and(|on| requested.iter().any(|(_, word)| thinking_off(word) == on));
    // llama-server reads `none` only at the top level; inside the kwargs the template raises.
    let kwargs_off = value
        .pointer(EFFORT_PLACES[1])
        .and_then(Value::as_str)
        .is_some_and(thinking_off);
    if kwargs_off && reads_switch && switch.is_none() {
        remove_effort(&mut value);
        value["chat_template_kwargs"]["enable_thinking"] = Value::Bool(false);
        changed = true;
    } else if conflict {
        warnings.push("Ignored effort: the thinking switch in this request overrides it".into());
        remove_effort(&mut value);
        changed = true;
    } else {
        // A model launched with thinking off refuses a level unless the request turns it on.
        if reads_switch
            && switch.is_none()
            && !requested.iter().any(|(_, word)| thinking_off(word))
            && let Some(kwargs) = value.as_object_mut().and_then(|body| {
                body.entry("chat_template_kwargs")
                    .or_insert_with(|| Value::Object(serde_json::Map::new()))
                    .as_object_mut()
            })
        {
            kwargs.insert("enable_thinking".into(), Value::Bool(true));
            changed = true;
        }
        for (place, word) in requested {
            let Some(level) = policy.resolve(&word) else {
                return Err(format!(
                    "Reasoning effort {} is not a level this model has. Use {}, or none to turn thinking off.",
                    label(&word),
                    policy.levels.join(", ")
                ));
            };
            if level != word {
                if !level.eq_ignore_ascii_case(word.trim()) {
                    let note = format!(
                        "Used effort {level}: this model has no {}",
                        label(&word.trim().to_ascii_lowercase())
                    );
                    if !warnings.contains(&note) {
                        warnings.push(note);
                    }
                }
                *value.pointer_mut(place).expect("place was read") = Value::String(level);
                changed = true;
            }
        }
    }
    Ok(EffortChange {
        body: changed.then(|| serde_json::to_vec(&value).ok()).flatten(),
        warnings,
    })
}

/// Fields a client may use to steer thinking; any of them means it chose for itself.
const THINKING_BUDGETS: [&str; 3] = [
    "/thinking_budget_tokens",
    "/reasoning_budget",
    "/reasoning_budget_tokens",
];

/// The sampler values a recipe can set, by the names llama-server reads.
pub const SAMPLER_FIELDS: [&str; 6] = [
    "temperature",
    "top_p",
    "top_k",
    "min_p",
    "presence_penalty",
    "repeat_penalty",
];

/// Whether this request's reply starts with reasoning, or `None` when nothing says so.
/// `launched` is the thinking switch in the launch arguments.
fn thinks(body: &Value, facts: &EngineFacts, launched: Option<&str>) -> Option<bool> {
    if let Some(on) = body
        .pointer("/chat_template_kwargs/enable_thinking")
        .and_then(Value::as_bool)
    {
        return Some(on);
    }
    if let Some(level) = EFFORT_PLACES
        .iter()
        .find_map(|place| body.pointer(place)?.as_str())
    {
        return Some(!thinking_off(level));
    }
    if let Some(budget) = THINKING_BUDGETS
        .iter()
        .find_map(|place| body.pointer(place)?.as_i64())
    {
        return Some(budget != 0);
    }
    let template = facts.template.as_ref()?;
    if !template.thinking {
        return Some(false);
    }
    match launched {
        Some(launched) => Some(launched == "on"),
        None => (template.opens_reasoning
            || template.thinking_control == Some("chat_template_kwargs.enable_thinking"))
        .then_some(true),
    }
}

/// Adds the recipe's sampler for this request's thinking state. A request that sets any sampler
/// value keeps its own: published sets are meant to be used whole. Returns the values added.
pub fn fill_sampling(
    body: &[u8],
    facts: &EngineFacts,
    launched: Option<&str>,
    sampling: &crate::engines::recipes::Sampling,
) -> Option<(Vec<u8>, serde_json::Map<String, Value>)> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let chosen = SAMPLER_FIELDS
        .iter()
        .chain(&[
            "repetition_penalty",
            "frequency_penalty",
            "typical_p",
            "samplers",
            "mirostat",
        ])
        .any(|field| value.get(field).is_some_and(|value| !value.is_null()));
    if chosen {
        return None;
    }
    let set = if thinks(&value, facts, launched)? {
        sampling.thinking.as_ref()
    } else {
        sampling.no_thinking.as_ref()
    }?;
    value.as_object_mut()?.extend(set.clone());
    Some((serde_json::to_vec(&value).ok()?, set.clone()))
}

/// Runs a request at `level`, dropping whatever it says about thinking itself. `None` when the
/// loaded template cannot take the level.
pub fn force_effort(
    body: &[u8],
    facts: &EngineFacts,
    level: &str,
    responses: bool,
) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    remove_effort(&mut value);
    let fields = value.as_object_mut()?;
    for budget in THINKING_BUDGETS {
        fields.remove(&budget[1..]);
    }
    if let Some(kwargs) = fields
        .get_mut("chat_template_kwargs")
        .and_then(Value::as_object_mut)
    {
        kwargs.remove("enable_thinking");
    }
    fill_effort(&serde_json::to_vec(&value).ok()?, facts, level, responses)
}

/// Adds the model's default thinking level to a request that says nothing about thinking.
/// `None` leaves the request alone, also when the loaded template cannot take the level.
pub fn fill_effort(
    body: &[u8],
    facts: &EngineFacts,
    level: &str,
    responses: bool,
) -> Option<Vec<u8>> {
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let chosen = EFFORT_PLACES
        .iter()
        .chain(&THINKING_BUDGETS)
        .chain(&["/chat_template_kwargs/enable_thinking"])
        .any(|place| value.pointer(place).is_some_and(|value| !value.is_null()));
    if chosen {
        return None;
    }
    let switch = facts
        .template
        .as_ref()
        .and_then(|facts| facts.thinking_control)
        == Some("chat_template_kwargs.enable_thinking");
    if thinking_off(level) && switch {
        let kwargs = object_entry(&mut value, "chat_template_kwargs")?;
        kwargs.insert("enable_thinking".into(), Value::Bool(false));
        return serde_json::to_vec(&value).ok();
    }
    let level = facts.effort_policy.as_ref()?.resolve(level)?;
    if responses {
        object_entry(&mut value, "reasoning")?.insert("effort".into(), Value::String(level));
    } else {
        value
            .as_object_mut()?
            .insert("reasoning_effort".into(), Value::String(level));
    }
    serde_json::to_vec(&value).ok()
}

fn object_entry<'a>(
    body: &'a mut Value,
    key: &str,
) -> Option<&'a mut serde_json::Map<String, Value>> {
    let entry = body.as_object_mut()?.entry(key).or_insert(Value::Null);
    if entry.is_null() {
        *entry = Value::Object(serde_json::Map::new());
    }
    entry.as_object_mut()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Native clients send `enable_thinking` or `thinking` at the top level; llama-server reads only
/// `chat_template_kwargs.enable_thinking`. A value already in `chat_template_kwargs` wins.
pub fn normalize_thinking(body: &[u8]) -> Option<Vec<u8>> {
    if !contains(body, b"thinking\"") {
        return None;
    }
    let mut value: Value = serde_json::from_slice(body).ok()?;
    let object = value.as_object_mut()?;
    if !object.contains_key("enable_thinking") && !object.contains_key("thinking") {
        return None;
    }
    let requested = |value: Option<&Value>| match value? {
        Value::Bool(enabled) => Some(*enabled),
        Value::Object(thinking) => match thinking.get("type")?.as_str()? {
            "enabled" => Some(true),
            "disabled" => Some(false),
            _ => None,
        },
        _ => None,
    };
    let enabled = requested(object.get("enable_thinking")).or(requested(object.get("thinking")));
    object.remove("enable_thinking");
    object.remove("thinking");
    if let Some(enabled) = enabled {
        let kwargs = object
            .entry("chat_template_kwargs")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(kwargs) = kwargs.as_object_mut() {
            kwargs
                .entry("enable_thinking")
                .or_insert(Value::Bool(enabled));
        }
    }
    serde_json::to_vec(&value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn per_request_context_follows_llama_server_slot_arithmetic() {
        let plan = |values: &[&str], trained| {
            context_plan(&LaunchFacts::read(&args(values)), trained).per_request
        };
        assert_eq!(
            plan(&["--ctx-size", "262144", "--parallel", "2"], Some(262144)),
            Some(131072)
        );
        assert_eq!(plan(&["-c", "1000", "-np", "3"], Some(4096)), Some(512));
        assert_eq!(
            plan(&["--ctx-size=256", "--parallel", "1"], Some(128)),
            Some(128)
        );
        assert_eq!(plan(&["--ctx-size", "8192"], Some(32768)), Some(8192));
        assert_eq!(
            plan(
                &["--ctx-size", "8192", "--parallel", "4", "--kv-unified"],
                None
            ),
            Some(8192)
        );
        assert_eq!(
            plan(
                &[
                    "--parallel",
                    "2",
                    "--kv-unified",
                    "--kv-unified-per-slot",
                    "3000"
                ],
                Some(32768)
            ),
            Some(3000)
        );
        let automatic = context_plan(&LaunchFacts::read(&args(&["--parallel", "2"])), Some(4096));
        assert!(automatic.automatic);
        assert_eq!(automatic.per_request, Some(2048));
        assert_eq!(plan(&["--parallel", "2"], None), None);
    }

    #[test]
    fn a_recipe_sampler_follows_the_thinking_state_and_yields_to_any_client_sampler() {
        let sampling: crate::engines::recipes::Sampling = serde_json::from_value(json!({
            "thinking": {"temperature": 1.0}, "no_thinking": {"temperature": 0.7, "top_p": 0.8},
            "reason": "", "evidence": {"kind": "publisher"}
        }))
        .unwrap();
        let facts = |template: &str| engine_facts(&json!({ "chat_template": template }));
        let switch = facts("{% if enable_thinking %}<think>{% endif %}");
        let filled = |facts: &EngineFacts, body: Value, launched: Option<&str>| {
            fill_sampling(body.to_string().as_bytes(), facts, launched, &sampling)
                .map(|(_, values)| Value::from(values))
        };
        let on = Some(json!({"temperature": 1.0}));
        let off = Some(json!({"temperature": 0.7, "top_p": 0.8}));
        for (body, launched, expected) in [
            (json!({}), None, &on),
            (json!({}), Some("off"), &off),
            (json!({"reasoning_effort": "none"}), None, &off),
            (json!({"reasoning_effort": "low"}), Some("off"), &on),
            (json!({"reasoning": {"effort": "none"}}), None, &off),
            (json!({"thinking_budget_tokens": 0}), None, &off),
            (
                json!({"chat_template_kwargs": {"enable_thinking": false}}),
                None,
                &off,
            ),
            (json!({"temperature": null}), None, &on),
            (json!({"temperature": 0}), None, &None),
            (json!({"frequency_penalty": 0.5}), None, &None),
        ] {
            assert_eq!(&filled(&switch, body.clone(), launched), expected, "{body}");
        }
        assert_eq!(filled(&facts("plain"), json!({}), None), off);
        assert_eq!(
            filled(&facts("{{ reasoning_effort }}"), json!({}), None),
            None
        );
        assert_eq!(filled(&EngineFacts::default(), json!({}), None), None);
    }

    #[test]
    fn a_saved_level_fills_only_requests_silent_about_thinking() {
        let facts = engine_facts(&json!({
            "chat_template": "{% if enable_thinking %}{% endif %}{{ reasoning_effort }}",
            "chat_template_caps": {"reasoning_effort_levels": ["low", "high", "xhigh"]}
        }));
        let fill = |body: Value, level: &str, responses| {
            fill_effort(body.to_string().as_bytes(), &facts, level, responses)
                .map(|body| serde_json::from_slice::<Value>(&body).unwrap())
        };
        assert_eq!(
            fill(
                json!({"model": "m", "reasoning_effort": null}),
                "low",
                false
            )
            .unwrap(),
            json!({"model": "m", "reasoning_effort": "low"})
        );
        assert_eq!(
            fill(json!({"reasoning": {"summary": "auto"}}), "max", true).unwrap(),
            json!({"reasoning": {"summary": "auto", "effort": "xhigh"}})
        );
        assert_eq!(
            fill(json!({"chat_template_kwargs": {"x": 1}}), "none", false).unwrap(),
            json!({"chat_template_kwargs": {"x": 1, "enable_thinking": false}})
        );
        for silent in [
            json!({"reasoning_effort": "high"}),
            json!({"reasoning": {"effort": "high"}}),
            json!({"chat_template_kwargs": {"enable_thinking": true}}),
            json!({"chat_template_kwargs": {"reasoning_effort": "high"}}),
            json!({"thinking_budget_tokens": 100}),
        ] {
            assert_eq!(fill(silent.clone(), "low", false), None, "{silent}");
        }
        let plain = engine_facts(&json!({"chat_template": "{{ messages }}"}));
        assert_eq!(fill_effort(b"{}", &plain, "low", false), None);
        assert_eq!(fill_effort(b"{}", &plain, "none", false), None);
    }

    #[test]
    fn launch_thinking_and_template_overrides_are_read() {
        let facts = LaunchFacts::read(&args(&[
            "--chat-template-kwargs",
            r#"{"enable_thinking":false}"#,
            "--predict",
            "4096",
            "--no-jinja",
        ]));
        assert_eq!(facts.thinking, Some("off"));
        assert_eq!(facts.predict, Some(4096));
        assert!(!facts.jinja);
        assert_eq!(
            LaunchFacts::read(&args(&["--reasoning", "on"])).thinking,
            Some("on")
        );
        assert_eq!(
            LaunchFacts::read(&args(&["--reasoning-budget", "0"])).thinking,
            Some("off")
        );
        let inline = LaunchFacts::read(&args(&[
            "--chat-template",
            "{% for m in messages %}{% endfor %}",
        ]));
        assert!(inline.template_override && inline.inline_template.is_some());
        let named = LaunchFacts::read(&args(&["--chat-template", "chatml"]));
        assert!(named.template_override && named.inline_template.is_none());
    }

    #[test]
    fn template_markers_name_thinking_and_tools() {
        let qwen = "{%- if tools %}{{ tool_call }}{% endif %}{%- if enable_thinking is defined and enable_thinking is false %}<think>\n\n</think>{% endif %}";
        let facts = template_facts(qwen);
        assert!(facts.thinking && facts.renders_reasoning && facts.tools);
        assert_eq!(
            facts.thinking_control,
            Some("chat_template_kwargs.enable_thinking")
        );
        let plain = "{% for message in messages %}<|im_start|>{{ message.role }}{% endfor %}";
        assert_eq!(
            template_facts(plain),
            TemplateFacts {
                digest: digest(plain.as_bytes()),
                ..TemplateFacts::default()
            }
        );
        assert_eq!(
            template_facts("{{ reasoning_effort }}<|channel|>analysis").thinking_control,
            Some("reasoning_effort")
        );
    }

    #[test]
    fn rendering_reasoning_is_not_evidence_that_the_model_reasons() {
        let history = "{% for m in messages %}{% if m.reasoning_content %}[THINK]{{ m.reasoning_content }}[/THINK]{% endif %}{{ m.content }}{% endfor %}{% if add_generation_prompt %}[INST]{% endif %}";
        let facts = template_facts(history);
        assert!(facts.renders_reasoning && !facts.opens_reasoning && !facts.thinking);
        assert_eq!(facts.thinking_control, None);
        let opens = "{% for m in messages %}{{ m.content.split('</think>')[-1] }}{% endfor %}{% if add_generation_prompt %}<|Assistant|><think>\n{% endif %}";
        let facts = template_facts(opens);
        assert!(facts.opens_reasoning && facts.thinking);
        assert_eq!(facts.thinking_control, None);
    }

    #[test]
    fn engine_caps_carry_reasoning_effort_levels() {
        let facts = engine_facts(
            &json!({"chat_template_caps": {"supports_tools": true, "supports_tool_calls": true, "reasoning_effort_levels": ["low", "medium", "high"]}}),
        );
        assert_eq!(
            facts.effort_levels,
            Some(vec!["low".into(), "medium".into(), "high".into()])
        );
        let none = engine_facts(&json!({"chat_template_caps": {"reasoning_effort_levels": []}}));
        assert_eq!(none.effort_levels, Some(vec![]));
        assert_eq!(engine_facts(&json!({})).effort_levels, None);
    }

    const QWEN4: &str = "{%- if reasoning_effort is defined and reasoning_effort is not none and reasoning_effort not in ('xhigh', 'high', 'low', 'off') %}{{ raise_exception('bad') }}{%- endif %}{%- set effort = reasoning_effort if reasoning_effort is not none else 'high' %}{%- if enable_thinking is false %}{%- set effort = 'off' %}{%- endif %}<think>";

    fn values(choices: &[Value]) -> Vec<&str> {
        choices
            .iter()
            .map(|choice| choice["value"].as_str().unwrap())
            .collect()
    }

    fn words(levels: &[&str]) -> Vec<String> {
        levels.iter().map(|level| (*level).to_owned()).collect()
    }

    #[test]
    fn a_template_that_refuses_other_words_names_its_levels() {
        let facts = template_facts(QWEN4);
        assert_eq!(facts.effort_levels, Some(words(&["low", "high", "xhigh"])));
        assert_eq!(facts.effort_default.as_deref(), Some("high"));
        for silent in [
            "{{ reasoning_effort }}{% if reasoning_effort == 'high' %}{% endif %}",
            "{% if reasoning_effort not in ('low', 'high') %}{% set reasoning_effort = 'low' %}{% endif %}",
            "{% if reasoning_effort not in allowed %}{{ raise_exception('bad') }}{% endif %}",
            "{% if reasoning_effort not in (",
        ] {
            assert_eq!(template_facts(silent).effort_levels, None, "{silent}");
        }
    }

    #[test]
    fn thinking_is_one_list_of_choices() {
        let qwen = template_facts(QWEN4);
        let levels = qwen.effort_levels.clone().unwrap();
        let choices = thinking_choices(&qwen, &levels);
        assert_eq!(values(&choices), ["none", "low", "high", "xhigh"]);
        assert_eq!(
            choices[0]["request"],
            json!({"chat_template_kwargs": {"enable_thinking": false}})
        );
        assert_eq!(
            choices[1]["request"],
            json!({"chat_template_kwargs": {"enable_thinking": true}, "reasoning_effort": "low"})
        );
        for few in [words(&[]), words(&["high"])] {
            assert_eq!(values(&thinking_choices(&qwen, &few)), ["none", "on"]);
        }

        let gpt = template_facts("{{ reasoning_effort }}<|channel|>analysis");
        let three = words(&["low", "medium", "high"]);
        assert_eq!(
            values(&thinking_choices(&gpt, &three)),
            ["low", "medium", "high"]
        );
        assert!(thinking_choices(&gpt, &[]).is_empty());
        let off = template_facts("{% if reasoning_effort == 'none' %}{% endif %}<think>");
        assert_eq!(
            thinking_choices(&off, &three)[0],
            json!({"value": "none", "request": {"reasoning_effort": "none"}})
        );
        let counted = words(&["none", "low", "high"]);
        assert_eq!(
            values(&thinking_choices(&gpt, &counted)),
            ["none", "low", "high"]
        );
        assert_eq!(
            values(&thinking_choices(&qwen, &counted)),
            ["none", "low", "high"]
        );
        assert!(thinking_choices(&template_facts("plain"), &[]).is_empty());
    }

    #[test]
    fn the_default_choice_is_what_a_silent_request_gets() {
        let qwen = template_facts(QWEN4);
        let levels = qwen.effort_levels.clone().unwrap();
        let of = |flags: &[&str], saved| {
            default_choice(&qwen, &levels, &LaunchFacts::read(&args(flags)), saved)
        };
        assert_eq!(of(&[], None).as_deref(), Some("high"));
        assert_eq!(of(&[], Some("medium")).as_deref(), Some("high"));
        assert_eq!(of(&[], Some("off")).as_deref(), Some("none"));
        assert_eq!(of(&["--reasoning", "off"], None).as_deref(), Some("none"));
        assert_eq!(
            of(&["--reasoning", "off"], Some("low")).as_deref(),
            Some("low")
        );
        let kwargs = ["--chat-template-kwargs", r#"{"reasoning_effort":"low"}"#];
        assert_eq!(of(&kwargs, None).as_deref(), Some("low"));

        let launch = LaunchFacts::read(&[]);
        assert_eq!(
            default_choice(&qwen, &[], &launch, Some("low")).as_deref(),
            Some("on")
        );
        let gpt = template_facts("{{ reasoning_effort }}<|channel|>analysis");
        assert_eq!(
            default_choice(&gpt, &words(&["low", "high"]), &launch, None),
            None
        );
    }

    #[test]
    fn native_thinking_fields_become_template_kwargs() {
        let normalized = |body: Value| {
            normalize_thinking(body.to_string().as_bytes())
                .map(|bytes| serde_json::from_slice::<Value>(&bytes).unwrap())
        };
        assert_eq!(
            normalized(json!({"model":"m","enable_thinking":false,"messages":[]})).unwrap(),
            json!({"model":"m","messages":[],"chat_template_kwargs":{"enable_thinking":false}})
        );
        assert_eq!(
            normalized(json!({"model":"m","thinking":{"type":"enabled","budget_tokens":10}}))
                .unwrap()["chat_template_kwargs"],
            json!({"enable_thinking":true})
        );
        assert_eq!(
            normalized(json!({"enable_thinking":true,"thinking":false,"chat_template_kwargs":{"enable_thinking":false,"x":1}}))
                .unwrap()["chat_template_kwargs"],
            json!({"enable_thinking":false,"x":1})
        );
        assert_eq!(
            normalized(json!({"messages":[{"role":"assistant","thinking":"kept"}]})),
            None
        );
        assert_eq!(
            normalized(json!({"chat_template_kwargs":{"enable_thinking":true}})),
            None
        );
    }

    #[test]
    fn engine_props_prefer_rendered_caps() {
        let facts = engine_facts(&json!({
            "default_generation_settings":{"n_ctx":4096},"total_slots":2,
            "chat_template":"{% if tools %}{{ tool_calls }}{% endif %}",
            "chat_template_caps":{"supports_tools":false,"supports_tool_calls":true},
            "modalities":{"vision":true}
        }));
        assert_eq!(facts.per_request, Some(4096));
        assert_eq!(facts.slots, Some(2));
        assert_eq!(facts.tools, Some(false));
        assert_eq!(facts.vision, Some(true));
        assert_eq!(engine_facts(&json!({})), EngineFacts::default());
    }

    fn policy(levels: &[&str], rejected: &[&str], template: &str) -> EffortPolicy {
        engine_facts(&json!({
            "chat_template": template,
            "chat_template_caps": {
                "reasoning_effort_levels": levels, "reasoning_effort_rejected": rejected
            }
        }))
        .effort_policy
        .unwrap()
    }

    fn strict() -> EffortPolicy {
        policy(
            &["low", "high", "xhigh"],
            &["minimal", "medium", "max"],
            "{% if enable_thinking %}{% endif %}{% if reasoning_effort not in ('xhigh', 'high', 'low', 'off', 'Turbo') %}",
        )
    }

    fn fitted(body: Value, policy: Option<&EffortPolicy>, translated: bool) -> (Value, usize) {
        let ignored = translated.then_some("no levels");
        let change = fit_effort(body.to_string().as_bytes(), policy, ignored).unwrap();
        let sent = change
            .body
            .map_or(body, |bytes| serde_json::from_slice(&bytes).unwrap());
        (sent, change.warnings.len())
    }

    #[test]
    fn a_missing_level_becomes_the_nearest_one_the_model_has() {
        let strict = strict();
        for (asked, sent, warnings) in [
            ("minimal", "low", 1),
            ("low", "low", 0),
            ("medium", "high", 1),
            ("high", "high", 0),
            ("HIGH", "high", 0),
            ("xhigh", "xhigh", 0),
            ("max", "xhigh", 1),
            ("none", "none", 0),
            ("off", "off", 0),
            ("Turbo", "Turbo", 0),
        ] {
            let mut expected = json!({"reasoning_effort": sent});
            if !matches!(sent, "none" | "off") {
                expected["chat_template_kwargs"] = json!({"enable_thinking": true});
            }
            assert_eq!(
                fitted(json!({"reasoning_effort": asked}), Some(&strict), false),
                (expected, warnings),
                "{asked}"
            );
        }
        assert_eq!(
            fitted(
                json!({"reasoning": {"effort": "medium", "summary": "auto"}}),
                Some(&strict),
                false
            )
            .0,
            json!({"reasoning": {"effort": "high", "summary": "auto"}, "chat_template_kwargs": {"enable_thinking": true}})
        );
        assert_eq!(
            fitted(
                json!({"chat_template_kwargs": {"reasoning_effort": "max"}}),
                Some(&strict),
                false
            )
            .0,
            json!({"chat_template_kwargs": {"reasoning_effort": "xhigh", "enable_thinking": true}})
        );
        for off in ["none", "off"] {
            assert_eq!(
                fitted(
                    json!({"chat_template_kwargs": {"reasoning_effort": off}}),
                    Some(&strict),
                    false
                ),
                (
                    json!({"chat_template_kwargs": {"enable_thinking": false}}),
                    0
                )
            );
        }
        let error = fit_effort(br#"{"reasoning_effort":"bogus"}"#, Some(&strict), None);
        assert!(error.unwrap_err().contains("low, high, xhigh"));
    }

    #[test]
    fn a_lenient_template_keeps_words_of_its_own_and_its_unrelated_switch() {
        let lenient = policy(&["low", "medium", "high"], &[], "{{ reasoning_effort }}");
        for (asked, sent) in [("xhigh", "high"), ("minimal", "low"), ("ultra", "ultra")] {
            assert_eq!(
                fitted(json!({"reasoning_effort": asked}), Some(&lenient), false).0,
                json!({"reasoning_effort": sent})
            );
        }
        let unranked = policy(&["deep", "quick"], &[], "{{ reasoning_effort }}");
        let body = json!({"reasoning_effort": "medium"});
        assert_eq!(fitted(body.clone(), Some(&unranked), false), (body, 0));
        let body =
            json!({"reasoning_effort": "low", "chat_template_kwargs": {"enable_thinking": false}});
        assert_eq!(
            fitted(body.clone(), Some(&lenient), false),
            (body.clone(), 0)
        );
        assert_eq!(
            fitted(body, Some(&strict()), false),
            (
                json!({"chat_template_kwargs": {"enable_thinking": false}}),
                1
            )
        );
    }

    #[test]
    fn a_model_without_levels_gets_only_the_level_its_client_sent_natively() {
        let body = json!({"model": "m", "reasoning_effort": "medium"});
        assert_eq!(fitted(body.clone(), None, false), (body.clone(), 0));
        assert_eq!(fitted(body, None, true), (json!({"model": "m"}), 1));
        let talk = json!({"messages": [{"content": "\"effort\""}]});
        assert_eq!(fitted(talk.clone(), Some(&strict()), true), (talk, 0));
    }
}
