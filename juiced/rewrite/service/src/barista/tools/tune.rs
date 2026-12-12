//! Tune: measures a llama.cpp model's launch choices on this host through the normal settings
//! and chat routes and keeps a choice only when it is clearly faster and answers as well as the
//! current settings. Each trial is saved as the model's tuned launch layer, so the operator's own
//! settings are never written; the winners become that layer.

use super::check::{thinking_switch, with_switch};
use super::{Context, Failure, Result};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Reports progress as `{step, candidates}` while Tune runs.
pub(crate) type Progress = Arc<dyn Fn(Value) + Send + Sync>;

const CODE: &str = r#"from dataclasses import dataclass
from math import pi, sqrt


@dataclass
class Circle:
    radius: float

    def area(self) -> float:
        return pi * self.radius ** 2

    def perimeter(self) -> float:
        return 2 * pi * self.radius


@dataclass
class Rectangle:
    width: float
    height: float

    def area(self) -> float:
        return self.width * self.height

    def perimeter(self) -> float:
        return 2 * (self.width + self.height)

    def diagonal(self) -> float:
        return sqrt(self.width ** 2 + self.height ** 2)


@dataclass
class Triangle:
    a: float
    b: float
    c: float

    def area(self) -> float:
        s = (self.a + self.b + self.c) / 2
        return sqrt(s * (s - self.a) * (s - self.b) * (s - self.c))

    def perimeter(self) -> float:
        return self.a + self.b + self.c


def total_area(shapes) -> float:
    return sum(shape.area() for shape in shapes)


def largest(shapes):
    return max(shapes, key=lambda shape: shape.area())
"#;

#[derive(Clone, Copy, Debug, Default)]
struct Speed {
    prefill: f64,
    decode: f64,
    rewrite: f64,
    /// Tokens per second across every slot busy at once, when the model has more than one.
    together: Option<f64>,
}

impl Speed {
    fn json(&self) -> Value {
        let round = |value: f64| (value * 10.0).round() / 10.0;
        json!({"prefill_tps": round(self.prefill), "decode_tps": round(self.decode), "rewrite_tps": round(self.rewrite), "together_tps": self.together.map(round)})
    }

    /// Whether this keeps at least `share` of `best`'s speed with every slot busy.
    fn holds_together(self, best: Speed, share: f64) -> bool {
        match (self.together, best.together) {
            (Some(speed), Some(best)) => speed >= best * share,
            _ => true,
        }
    }
}

/// What the model wrote for each measured request.
#[derive(Clone, Debug, Default)]
struct Replies {
    prompt: String,
    chat: String,
    rewrite: String,
}

/// Which measured requests the model answered correctly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Correct {
    prompt: bool,
    chat: bool,
    rewrite: bool,
}

impl Correct {
    fn of(replies: &Replies, marker: u32) -> Self {
        Self {
            prompt: replies.prompt.contains("Rectangle")
                && replies.prompt.contains(&marker.to_string()),
            chat: counts_correctly(&replies.chat),
            rewrite: without_fence(&replies.rewrite)
                == without_fence(&CODE.replace("perimeter", "circumference")),
        }
    }

    /// The answers the current settings got right and this trial got wrong. A model that cannot
    /// answer one of them at all is not held to it.
    fn lost(self, baseline: Correct) -> Vec<&'static str> {
        [
            (baseline.prompt && !self.prompt, "prompt question"),
            (baseline.chat && !self.chat, "counting"),
            (baseline.rewrite && !self.rewrite, "code rewrite"),
        ]
        .into_iter()
        .filter_map(|(lost, name)| lost.then_some(name))
        .collect()
    }

    fn json(self) -> Value {
        json!({"prompt": self.prompt, "chat": self.chat, "rewrite": self.rewrite})
    }
}

/// The reply to "the numbers from 1 to 150" is that sequence, possibly cut off by the token
/// limit.
fn counts_correctly(text: &str) -> bool {
    let expected = (1..=150)
        .map(|number: u32| number.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    said.len() >= 40 && expected.starts_with(&said)
}

fn without_fence(text: &str) -> String {
    let text = text.trim();
    let body = match text.strip_prefix("```") {
        Some(rest) => rest.split_once('\n').map_or("", |(_, code)| code),
        None => text,
    };
    let body = body.trim_end();
    let body = body.strip_suffix("```").unwrap_or(body);
    body.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .to_owned()
}

/// How much of the same text two runs wrote, from 0 to 1, ignoring order. Settings that only
/// change arithmetic order should stay close to 1 at temperature 0.
fn agreement(left: &str, right: &str) -> f64 {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for word in left.split_whitespace() {
        *counts.entry(word).or_default() += 1;
    }
    let total = left.split_whitespace().count() + right.split_whitespace().count();
    if total == 0 {
        return 1.0;
    }
    let mut shared = 0;
    for word in right.split_whitespace() {
        if let Some(count) = counts.get_mut(word)
            && *count > 0
        {
            *count -= 1;
            shared += 1;
        }
    }
    2.0 * shared as f64 / total as f64
}

/// Below this, a kept setting is reported as having changed the replies.
const AGREEMENT_NOTICE: f64 = 0.8;

#[derive(Clone, Debug)]
struct Trial {
    speed: Speed,
    replies: Replies,
    correct: Correct,
    /// Answers the current settings got right and this trial got wrong.
    lost: Vec<&'static str>,
    agreement: f64,
}

struct Run<'c, 'a> {
    context: &'c Context<'a>,
    id: String,
    path: String,
    switch: Option<(String, Value, Value)>,
    runtime_package: Value,
    previous: Value,
    /// Marks this run's trials, so cleanup replaces only a trial this run saved.
    run_id: String,
    deadline: tokio::time::Instant,
    /// The settings revision Tune's own last save produced; any other change stops Tune.
    revision: Option<u64>,
    candidates: Vec<Value>,
    progress: Progress,
    /// A number hidden in the middle of the long prompt; the model must find it.
    marker: u32,
    /// The current settings' measurement, which every trial is checked against.
    baseline: Option<Trial>,
    /// Requests sent at once to measure speed with every slot busy, at most 8.
    slots: usize,
}

fn tps(reply: &Value, key: &str) -> f64 {
    reply["timings"][key].as_f64().unwrap_or(0.0)
}

/// A trial is saved as the tuned layer, never as the operator's settings, and carries the
/// tuned result it replaced so an interrupted run can be put back after a restart.
fn is_trial(tuned: &Value) -> bool {
    tuned["measurements"]["trial"] == true
}

/// The tuned result the operator last had, looking through a trial an interrupted run left.
fn settled(tuned: &Value) -> Value {
    if is_trial(tuned) {
        tuned["measurements"]["previous"].clone()
    } else {
        tuned.clone()
    }
}

fn restore_body(previous: &Value) -> Value {
    if previous.is_object() {
        json!({"tuned": previous, "apply": "reload"})
    } else {
        json!({"clear_tuned": true, "apply": "reload"})
    }
}

impl Run<'_, '_> {
    fn report(&self, step: &str) {
        (self.progress)(json!({"step": step, "candidates": self.candidates}));
    }

    async fn current_revision(&self) -> Result<u64> {
        let options = self.context.get(&self.path).await?;
        options["revision"].as_u64().ok_or_else(|| {
            Failure::new(
                "tune_options_unreadable",
                "The model settings have no revision.",
                502,
            )
        })
    }

    /// Saves through the settings route at Tune's own revision, waiting out a worker that is
    /// briefly busy with a client request.
    async fn save(&mut self, body: Value) -> Result<()> {
        let expected = match self.revision {
            Some(revision) => revision,
            None => self.current_revision().await?,
        };
        let mut attempt = 0;
        loop {
            let mut body = body.clone();
            body["expected_revision"] = json!(expected);
            match self.context.post(&self.path, body).await {
                Err(Failure::Route(error))
                    if error["error"]["code"] == "worker_busy" && attempt < 40 =>
                {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(Failure::Route(error)) if error["error"]["code"] == "revision_conflict" => {
                    return Err(Failure::new(
                        "tune_interrupted",
                        "The model settings changed while Tune ran, so Tune stopped. Your changes are kept.",
                        409,
                    ));
                }
                Err(error) => return Err(error),
                Ok(view) => {
                    self.revision = view["revision"].as_u64();
                    return Ok(());
                }
            }
        }
    }

    /// Greedy and seeded, so every trial answers the same requests the same way and drafting
    /// sees the same text.
    async fn chat(&self, content: String, max_tokens: u32) -> Result<Value> {
        let body = with_switch(
            json!({"model": self.id, "max_tokens": max_tokens, "stream": false,
                   "temperature": 0, "seed": 42,
                   "messages": [{"role": "user", "content": content}]}),
            &self.switch,
            false,
        );
        tokio::time::timeout_at(
            self.deadline,
            self.context.post_once("chat/completions", body),
        )
        .await
        .unwrap_or_else(|_| Err(timed_out()))
    }

    /// Unloads the model, waiting out requests a client is still sending it; returns why the
    /// model stayed loaded, if it did. A Hot model stays loaded by design.
    async fn unload(&self) -> Option<String> {
        let mut busy = 0;
        loop {
            match self
                .context
                .post("unload", json!({"model_name": self.id}))
                .await
            {
                Ok(_) => return None,
                // A Hot model stays loaded by design; an evicted one is already unloaded.
                Err(Failure::Route(error))
                    if matches!(
                        error["error"]["code"].as_str(),
                        Some("worker_hot" | "model_not_loaded")
                    ) =>
                {
                    return None;
                }
                Err(Failure::Route(error))
                    if error["error"]["code"] == "worker_busy" && busy < 40 =>
                {
                    busy += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(failure) => {
                    let message = failure.error()["message"]
                        .as_str()
                        .unwrap_or("the unload failed")
                        .to_owned();
                    return Some(format!(
                        "{} stayed loaded after Tune, although it was not loaded before: {message}",
                        self.id
                    ));
                }
            }
        }
    }

    /// Puts back the tuned result this run replaced, unless the saved layer is no longer one
    /// of this run's trials: an operator's own change to it stays.
    async fn put_back(&mut self) -> Result<()> {
        let mut attempt = 0;
        loop {
            let options = self.context.get(&self.path).await?;
            let tuned = &options["tuned"];
            if !is_trial(tuned) || tuned["measurements"]["run"] != self.run_id.as_str() {
                return Ok(());
            }
            self.revision = options["revision"].as_u64();
            match self.save(restore_body(&self.previous)).await {
                // Another change landed between the read and the save; read again.
                Err(failure) if failure.code() == "tune_interrupted" && attempt < 3 => attempt += 1,
                result => return result,
            }
        }
    }

    /// Launches with `arguments` as the tuned layer, measures prompt, chat and code-rewrite speed,
    /// and checks the answers against the current settings' (the first measurement).
    /// Fills every slot with the same counting request and returns the tokens per second they
    /// write together, which is what concurrent clients such as coding agents get.
    async fn together(&self, nonce: u128) -> Result<Option<f64>> {
        if self.slots < 2 {
            return Ok(None);
        }
        let started = tokio::time::Instant::now();
        let replies = futures_util::future::try_join_all((0..self.slots).map(|slot| {
            self.chat(
                format!("[{nonce} {slot}] Write the numbers from 1 to 150 separated by spaces. Output only the numbers."),
                320,
            )
        }))
        .await?;
        let tokens: f64 = replies
            .iter()
            .map(|reply| reply["usage"]["completion_tokens"].as_f64().unwrap_or(0.0))
            .sum();
        let seconds = started.elapsed().as_secs_f64();
        Ok((tokens > 0.0 && seconds > 0.0).then_some(tokens / seconds))
    }

    async fn measure(&mut self, label: &str, arguments: &[String]) -> Result<Trial> {
        if tokio::time::Instant::now() >= self.deadline {
            return Err(timed_out());
        }
        self.report(&format!("Measuring {label}"));
        let trial = json!({
            "arguments": arguments, "runtime_package": self.runtime_package, "measured_at_ms": now_ms(),
            "measurements": {"trial": true, "run": self.run_id, "previous": self.previous},
        });
        self.save(json!({"tuned": trial, "apply": "reload"}))
            .await?;
        self.chat("Reply with OK.".into(), 4).await?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        let prompt = format!(
            "[{label} {nonce}]\n{}TUNE_MARKER = {}\n\n{}\nIn one short sentence, which class has a diagonal method, and what is TUNE_MARKER?",
            CODE.repeat(4),
            self.marker,
            CODE.repeat(4)
        );
        let prompt = self.chat(prompt, 32).await?;
        let chat = self
            .chat(format!("[{nonce}] Write the numbers from 1 to 150 separated by spaces. Output only the numbers."), 320)
            .await?;
        let rewrite = self
            .chat(
                format!("[{nonce}] Return this Python file unchanged except rename the method `perimeter` to `circumference` everywhere. Output only the code.\n\n```python\n{CODE}```"),
                1200,
            )
            .await?;
        let together = self.together(nonce).await?;
        let speed = Speed {
            prefill: tps(&prompt, "prompt_per_second"),
            decode: tps(&chat, "predicted_per_second"),
            rewrite: tps(&rewrite, "predicted_per_second"),
            together,
        };
        if [speed.prefill, speed.decode, speed.rewrite]
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
        {
            return Err(Failure::new(
                "tune_no_timings",
                format!(
                    "The engine reported no speed for {label}, so Tune cannot compare settings."
                ),
                502,
            ));
        }
        let text = |reply: &Value| {
            reply["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        };
        let replies = Replies {
            prompt: text(&prompt),
            chat: text(&chat),
            rewrite: text(&rewrite),
        };
        let correct = Correct::of(&replies, self.marker);
        let (lost, agreement) = match &self.baseline {
            Some(baseline) => (
                correct.lost(baseline.correct),
                agreement(
                    &format!("{}\n{}", replies.chat, replies.rewrite),
                    &format!("{}\n{}", baseline.replies.chat, baseline.replies.rewrite),
                ),
            ),
            None => (Vec::new(), 1.0),
        };
        let mut candidate = json!({
            "label": label, "speed": speed.json(), "correct": correct.json(),
            "agreement": (agreement * 100.0).round() / 100.0,
        });
        if !lost.is_empty() {
            candidate["wrong"] = json!(lost);
        }
        self.candidates.push(candidate);
        self.report(&format!("Measured {label}"));
        let trial = Trial {
            speed,
            replies,
            correct,
            lost,
            agreement,
        };
        if self.baseline.is_none() {
            self.baseline = Some(trial.clone());
        }
        Ok(trial)
    }
}

/// Tune reloads the model about six times and sends a few long requests each time.
const TUNE_LIMIT: std::time::Duration = std::time::Duration::from_secs(45 * 60);

fn timed_out() -> Failure {
    Failure::new(
        "tune_timeout",
        "Tune took longer than 45 minutes and stopped.",
        504,
    )
}

fn options_path(id: &str) -> String {
    format!("models/{}/options", super::encode(id))
}

/// Runs Tune for `id` and saves its result as the model's tuned layer. Trials change only that
/// layer, so the operator's settings and extra arguments are never written.
pub(super) async fn run(context: &Context<'_>, id: &str, progress: Progress) -> Result<Value> {
    let model = context.model(id).await?;
    let path = options_path(id);
    let options = context.get(&path).await?;
    if options["provider"] != "llama-cpp" || options["model_defaults"]["available"] != true {
        return Err(Failure::new(
            "tune_unsupported",
            "Tune measures llama.cpp models with their own settings; this model's engine or settings store is not supported.",
            409,
        ));
    }
    if options["model_defaults"]["enabled"] != true {
        return Err(Failure::new(
            "tune_needs_defaults",
            format!(
                "Tune results apply through Juiced defaults, which are off for {id}. Turn them on to tune it."
            ),
            409,
        ));
    }
    if model["policy"] == "disabled" {
        return Err(Failure::new(
            "model_disabled",
            format!("{id} is Disabled. Set it to On demand or Hot to tune it."),
            409,
        ));
    }
    let was_loaded = model["loaded"] == true;
    let mut run = Run {
        context,
        id: id.to_owned(),
        path,
        switch: thinking_switch(&model),
        runtime_package: model["runtime_package"].clone(),
        previous: settled(&options["tuned"]),
        run_id: format!("{:x}", now_ms()),
        deadline: tokio::time::Instant::now() + TUNE_LIMIT,
        revision: options["revision"].as_u64(),
        candidates: Vec::new(),
        progress,
        marker: (now_ms() % 90_000) as u32 + 10_000,
        baseline: None,
        slots: options["physical_slots"].as_u64().unwrap_or(1).clamp(1, 8) as usize,
    };
    let outcome = search(&mut run, &options).await;
    run.report("Saving the result");
    let stayed_loaded = if was_loaded { None } else { run.unload().await };
    let saved = match &outcome {
        Ok(result) if !result["arguments"].as_array().is_none_or(Vec::is_empty) => {
            let body = json!({
                "tuned": {"arguments": result["arguments"], "runtime_package": run.runtime_package, "measured_at_ms": now_ms(), "measurements": result["measurements"]},
                "apply": "reload",
            });
            run.save(body).await
        }
        Ok(_) => {
            run.save(json!({"clear_tuned": true, "apply": "reload"}))
                .await
        }
        Err(_) => Ok(()),
    };
    let failure = match (outcome, saved) {
        (Ok(mut result), Ok(())) => {
            if let Some(warning) = stayed_loaded {
                result["warning"] = json!(match result["warning"].as_str() {
                    Some(first) => format!("{first} {warning}"),
                    None => warning,
                });
            }
            return Ok(result);
        }
        (Ok(_), Err(failure)) | (Err(failure), _) => failure,
    };
    // A failed final reload rolls back to the last trial, so cleanup follows either failure.
    let put_back = run.put_back().await;
    if put_back.is_ok() && stayed_loaded.is_none() {
        return Err(failure);
    }
    let error = failure.error();
    let mut message = error["message"]
        .as_str()
        .unwrap_or("Tune failed.")
        .to_owned();
    if put_back.is_err() {
        message.push_str(" The earlier tuned result could not be put back yet; Juiced restores it when the service next starts.");
    }
    if let Some(warning) = stayed_loaded {
        message.push(' ');
        message.push_str(&warning);
    }
    Err(Failure::new(
        error["code"].as_str().unwrap_or("tune_failed"),
        message,
        error["status"].as_u64().map_or(500, |status| status as u16),
    ))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

fn saved_flag(options: &Value, field: Option<&str>, extra: &[String], flags: &[&str]) -> bool {
    field.is_some_and(|field| !options["saved"][field].is_null())
        || extra.iter().any(|argument| {
            let name = argument
                .split_once('=')
                .map_or(argument.as_str(), |(name, _)| name);
            flags.contains(&name)
        })
}

/// The value of a Juiced default the launch applies now, ignoring an earlier Tune result.
fn launched_value(options: &Value, flag: &str) -> Option<u64> {
    options["model_defaults"]["entries"]
        .as_array()?
        .iter()
        .find(|entry| {
            entry["flag"] == flag
                && entry["source"] != "tuned"
                && (entry["state"] == "applied" || entry["state"] == "shadowed")
        })?["value"]
        .as_str()?
        .parse()
        .ok()
}

/// A larger physical batch must speed up the prompt clearly without slowing chat.
fn batch_kept(speed: Speed, best: Speed) -> bool {
    speed.prefill >= best.prefill * 1.08
        && speed.decode >= best.decode * 0.97
        && speed.holds_together(best, 0.97)
}

/// Flash attention must clearly help the prompt or chat and hurt neither.
fn flash_kept(speed: Speed, best: Speed) -> bool {
    let gain = speed.prefill >= best.prefill * 1.05 || speed.decode >= best.decode * 1.03;
    let loss = speed.prefill < best.prefill * 0.97 || speed.decode < best.decode * 0.97;
    gain && !loss && speed.holds_together(best, 0.97)
}

/// Speculation trades chat for rewrite speed, so it must win on both together. Drafting also
/// spends compute that busy slots would otherwise share, so it may not cost them much.
fn speculation_kept(speed: Speed, best: Speed) -> bool {
    speed.decode * speed.rewrite >= best.decode * best.rewrite * 1.10
        && speed.holds_together(best, 0.95)
}

/// Greedy search: physical batch, then flash attention, then speculative decoding, each kept
/// only with a clear gain, no meaningful loss and no answer the current settings got right
/// turning wrong. Options the operator saved are not tried.
async fn search(run: &mut Run<'_, '_>, options: &Value) -> Result<Value> {
    let extra: Vec<String> =
        serde_json::from_value(options["extra_args"].clone()).unwrap_or_default();
    let base = run.measure("current settings", &[]).await?.speed;
    let mut best = base;
    let mut kept_agreement = 1.0f64;
    let mut arguments: Vec<String> = Vec::new();

    if !saved_flag(
        options,
        Some("ubatch_size"),
        &extra,
        &["--ubatch-size", "-ub"],
    ) {
        let current = launched_value(options, "--ubatch-size")
            .or_else(|| options["defaults"]["ubatch_size"].as_u64())
            .unwrap_or(512);
        let mut winner: Option<(u64, Trial)> = None;
        for size in [1024u64, 2048, 4096]
            .into_iter()
            .filter(|size| *size > current)
            .take(2)
        {
            let trial = ["--ubatch-size".to_owned(), size.to_string()];
            let measured = run
                .measure(&format!("physical batch {size}"), &trial)
                .await?;
            if measured.lost.is_empty()
                && batch_kept(measured.speed, best)
                && winner
                    .as_ref()
                    .is_none_or(|(_, held)| measured.speed.prefill > held.speed.prefill)
            {
                winner = Some((size, measured));
            }
        }
        if let Some((size, measured)) = winner {
            arguments.extend(["--ubatch-size".to_owned(), size.to_string()]);
            best = measured.speed;
            kept_agreement = kept_agreement.min(measured.agreement);
        }
    }

    if !saved_flag(
        options,
        Some("flash_attention"),
        &extra,
        &["--flash-attn", "-fa"],
    ) {
        let mut trial = arguments.clone();
        trial.extend(["--flash-attn".to_owned(), "on".to_owned()]);
        let measured = run.measure("flash attention on", &trial).await?;
        if measured.lost.is_empty() && flash_kept(measured.speed, best) {
            arguments = trial;
            best = measured.speed;
            kept_agreement = kept_agreement.min(measured.agreement);
        }
    }

    if !saved_flag(options, Some("speculative"), &extra, &["--spec-type"]) {
        // The speculation a launch without tuning uses: a recipe's, or none.
        let current = options["model_defaults"]["entries"]
            .as_array()
            .and_then(|entries| {
                entries.iter().find(|entry| {
                    entry["flag"] == "--spec-type"
                        && entry["source"] != "tuned"
                        && (entry["state"] == "applied" || entry["state"] == "shadowed")
                })
            })
            .and_then(|entry| entry["value"].as_str())
            .unwrap_or("none")
            .to_owned();
        let alternative = if current == "none" {
            "ngram-simple"
        } else {
            "none"
        };
        let mut trial = arguments.clone();
        trial.extend(["--spec-type".to_owned(), alternative.to_owned()]);
        let measured = run
            .measure(&format!("speculative decoding {alternative}"), &trial)
            .await?;
        if measured.lost.is_empty() && speculation_kept(measured.speed, best) {
            arguments = trial;
            best = measured.speed;
            kept_agreement = kept_agreement.min(measured.agreement);
        }
    }
    let mut result = json!({
        "arguments": arguments,
        "measurements": {"baseline": base.json(), "chosen": best.json(), "candidates": run.candidates},
    });
    if kept_agreement < AGREEMENT_NOTICE {
        result["warning"] = json!(format!(
            "The kept settings answered correctly but wrote noticeably different text ({}% the same). Check a few replies.",
            (kept_agreement * 100.0).round()
        ));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interrupted_trial_restores_the_result_it_replaced() {
        let previous = json!({"arguments": ["--ubatch-size", "1024"], "measured_at_ms": 1, "measurements": {}});
        let trial = json!({"arguments": [], "measured_at_ms": 2, "measurements": {"trial": true, "previous": previous}});
        assert!(is_trial(&trial));
        assert_eq!(settled(&trial), previous);
        assert_eq!(restore_body(&settled(&trial))["tuned"], previous);
        let first = json!({"arguments": [], "measured_at_ms": 2, "measurements": {"trial": true, "previous": null}});
        assert_eq!(restore_body(&settled(&first))["clear_tuned"], true);
        assert!(!is_trial(&previous));
        assert_eq!(settled(&previous), previous);
    }

    fn speed(prefill: f64, decode: f64, rewrite: f64) -> Speed {
        Speed {
            prefill,
            decode,
            rewrite,
            together: None,
        }
    }

    #[test]
    fn a_choice_is_kept_only_with_a_clear_gain_and_no_real_loss() {
        let base = speed(1000.0, 40.0, 40.0);
        assert!(batch_kept(speed(1100.0, 39.0, 40.0), base));
        assert!(!batch_kept(speed(1050.0, 40.0, 40.0), base));
        assert!(!batch_kept(speed(1500.0, 38.0, 40.0), base));
        assert!(flash_kept(speed(1000.0, 41.5, 40.0), base));
        assert!(!flash_kept(speed(1100.0, 38.0, 40.0), base));
        assert!(!flash_kept(speed(1020.0, 40.5, 40.0), base));
        assert!(speculation_kept(speed(1000.0, 38.0, 48.0), base));
        assert!(!speculation_kept(speed(1000.0, 30.0, 55.0), base));
        let busy = Speed {
            together: Some(70.0),
            ..base
        };
        let drafting = Speed {
            together: Some(60.0),
            ..speed(1000.0, 50.0, 60.0)
        };
        assert!(!speculation_kept(drafting, busy));
        assert!(speculation_kept(
            Speed {
                together: Some(68.0),
                ..drafting
            },
            busy
        ));
        assert!(speculation_kept(drafting, base));
    }

    #[test]
    fn batch_trials_start_above_the_size_the_launch_already_uses() {
        let options = json!({"model_defaults": {"entries": [
            {"flag": "--ubatch-size", "value": "4096", "source": "tuned", "state": "applied"},
            {"flag": "--ubatch-size", "value": "2048", "source": "juiced", "state": "shadowed"},
        ]}});
        assert_eq!(launched_value(&options, "--ubatch-size"), Some(2048));
        assert_eq!(launched_value(&json!({}), "--ubatch-size"), None);
    }

    #[test]
    fn options_the_operator_saved_are_not_tried() {
        let options = json!({"saved": {"ubatch_size": 512, "flash_attention": null}});
        assert!(saved_flag(
            &options,
            Some("ubatch_size"),
            &[],
            &["--ubatch-size", "-ub"]
        ));
        assert!(!saved_flag(
            &options,
            Some("flash_attention"),
            &[],
            &["--flash-attn", "-fa"]
        ));
        let extra = ["-fa=off".to_owned()];
        assert!(saved_flag(
            &options,
            Some("flash_attention"),
            &extra,
            &["--flash-attn", "-fa"]
        ));
        assert!(!saved_flag(&options, None, &extra, &["--spec-type"]));
    }

    fn right_replies(marker: u32) -> Replies {
        Replies {
            prompt: format!("The Rectangle class has a diagonal method; TUNE_MARKER is {marker}."),
            chat: (1..=60)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(" ")
                + " 6",
            rewrite: format!(
                "```python\n{}```\n",
                CODE.replace("perimeter", "circumference")
            ),
        }
    }

    #[test]
    fn answers_are_checked_including_a_cut_off_count_and_a_fenced_rewrite() {
        let right = right_replies(48213);
        assert_eq!(
            Correct::of(&right, 48213),
            Correct {
                prompt: true,
                chat: true,
                rewrite: true
            }
        );
        let wrong = Replies {
            prompt: "The Rectangle class.".into(),
            chat: "1 2 3 4 5 6 7 8 9 10 11 12 13 15 16 17 18 19 20 21 22".into(),
            rewrite: CODE
                .replace("perimeter", "circumference")
                .replace("pi *", "3.14 *"),
        };
        assert_eq!(Correct::of(&wrong, 48213), Correct::default());
        assert!(!counts_correctly("1 2 3"), "too short to tell");
    }

    #[test]
    fn a_trial_is_held_only_to_answers_the_current_settings_got_right() {
        let all = Correct {
            prompt: true,
            chat: true,
            rewrite: true,
        };
        let no_rewrite = Correct {
            rewrite: false,
            ..all
        };
        assert_eq!(no_rewrite.lost(all), vec!["code rewrite"]);
        assert!(no_rewrite.lost(no_rewrite).is_empty());
        assert!(all.lost(Correct::default()).is_empty());
    }

    #[test]
    fn agreement_measures_shared_text() {
        let right = right_replies(1);
        assert_eq!(agreement(&right.rewrite, &right.rewrite), 1.0);
        assert_eq!(agreement("alpha beta", "gamma delta"), 0.0);
        assert_eq!(agreement("a b c d", "a b c e"), 0.75);
        assert_eq!(agreement("", ""), 1.0);
    }

    #[test]
    fn model_ids_with_a_slash_stay_one_path_segment() {
        assert_eq!(options_path("org/model"), "models/org%2Fmodel/options");
    }
}
