//! The model check: a few bounded real requests through the normal API that show whether a
//! model does its job once it runs. Chat models show their declared features and speed; other
//! types get one request whose answer is known.

use super::{Context, Failure, Result};
use serde_json::{Value, json};
use std::time::Instant;

/// A 16x16 solid red PNG.
const RED_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mP4z8BAEmIY1TCqYfhqAACQ+f8B8u7oVwAAAABJRU5ErkJggg==";

const WEATHER_TOOL: &str = r#"{"type":"function","function":{"name":"get_weather","description":"Current weather for a city.","parameters":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}}}"#;

fn step(id: &str, label: &str, passed: bool, detail: impl Into<String>, started: Instant) -> Value {
    json!({"id": id, "label": label, "status": if passed {"pass"} else {"fail"}, "detail": detail.into(), "ms": started.elapsed().as_millis() as u64})
}

fn skipped(id: &str, label: &str, detail: &str) -> Value {
    json!({"id": id, "label": label, "status": "skip", "detail": detail})
}

fn failed(id: &str, label: &str, failure: &Failure, started: Instant) -> Value {
    let detail = match failure {
        Failure::InvalidParams(message) => message.clone(),
        Failure::Route(body) => body["error"]["message"]
            .as_str()
            .unwrap_or("The request failed.")
            .to_owned(),
    };
    step(id, label, false, detail, started)
}

fn excerpt(text: &str) -> String {
    let trimmed = text.trim();
    let mut short: String = trimmed.chars().take(80).collect();
    if short.len() < trimmed.len() {
        short.push('…');
    }
    short
}

/// The thinking switch this model takes, as `(field, off, on)`, when the catalog declares one.
pub(super) fn thinking_switch(model: &Value) -> Option<(String, Value, Value)> {
    let thinking = &model["thinking"];
    if thinking["supported"] != true {
        return None;
    }
    let control = thinking["request_control"].as_str()?;
    let values = thinking["request_values"].as_array()?;
    let off = values.first()?.clone();
    let on = values.last()?.clone();
    (off != on).then(|| (control.to_owned(), off, on))
}

pub(super) fn with_switch(
    mut body: Value,
    switch: &Option<(String, Value, Value)>,
    on: bool,
) -> Value {
    if let Some((control, off_value, on_value)) = switch {
        let value = if on {
            on_value.clone()
        } else {
            off_value.clone()
        };
        match control.split_once('.') {
            Some((outer, inner)) => body[outer][inner] = value,
            None => body[control.as_str()] = value,
        }
    }
    body
}

async fn chat_checks(context: &Context<'_>, model: &Value, id: &str) -> Vec<Value> {
    let switch = thinking_switch(model);
    let mut steps = Vec::new();

    let started = Instant::now();
    let body = with_switch(
        json!({"model": id, "max_tokens": 128, "stream": false,
               "messages": [{"role": "user", "content": "Count from 1 to 30, separated by spaces. Output only the numbers."}]}),
        &switch,
        false,
    );
    let mut decode = Value::Null;
    match context.post_once("chat/completions", body).await {
        Ok(reply) => {
            let content = reply["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("");
            decode = reply["timings"]["predicted_per_second"].clone();
            steps.push(step(
                "chat",
                "Chat",
                !content.trim().is_empty(),
                if content.trim().is_empty() {
                    "The reply was empty.".to_owned()
                } else {
                    excerpt(content)
                },
                started,
            ));
        }
        Err(failure) => steps.push(failed("chat", "Chat", &failure, started)),
    }

    if model["tool_calls"]["supported"] == true {
        let started = Instant::now();
        let tool: Value = serde_json::from_str(WEATHER_TOOL).unwrap_or_default();
        let body = with_switch(
            json!({"model": id, "max_tokens": 256, "stream": false, "tools": [tool],
                   "messages": [{"role": "user", "content": "What is the weather in Paris right now? Use the tool."}]}),
            &switch,
            false,
        );
        match context.post_once("chat/completions", body).await {
            Ok(reply) => {
                let call = &reply["choices"][0]["message"]["tool_calls"][0]["function"];
                let arguments = call["arguments"]
                    .as_str()
                    .and_then(|text| serde_json::from_str::<Value>(text).ok());
                let city = arguments.as_ref().and_then(|value| value["city"].as_str());
                let passed = call["name"] == "get_weather" && city.is_some();
                let detail = if passed {
                    format!("get_weather({})", city.unwrap_or_default())
                } else if call.is_null() {
                    "The model answered without a parsed tool call.".to_owned()
                } else {
                    "The tool call arguments did not parse as JSON with a city.".to_owned()
                };
                steps.push(step("tools", "Tool calls", passed, detail, started));
            }
            Err(failure) => steps.push(failed("tools", "Tool calls", &failure, started)),
        }
    } else {
        steps.push(skipped(
            "tools",
            "Tool calls",
            "The chat template declares no tools.",
        ));
    }

    if switch.is_some() {
        let started = Instant::now();
        let ask = |on: bool| {
            with_switch(
                json!({"model": id, "max_tokens": 384, "stream": false,
                       "messages": [{"role": "user", "content": "Is 91 a prime number? Answer yes or no."}]}),
                &switch,
                on,
            )
        };
        let reasoning = |reply: &Value| {
            reply["choices"][0]["message"]["reasoning_content"]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty())
        };
        match (
            context.post_once("chat/completions", ask(true)).await,
            context.post_once("chat/completions", ask(false)).await,
        ) {
            (Ok(on), Ok(off)) => {
                let (thinks, quiet) = (reasoning(&on), !reasoning(&off));
                let detail = match (thinks, quiet) {
                    (true, true) => "Reasoning appears with thinking on and not with it off.",
                    (false, _) => "Thinking on returned no separate reasoning.",
                    (true, false) => "Thinking off still returned reasoning.",
                };
                steps.push(step(
                    "thinking",
                    "Thinking switch",
                    thinks && quiet,
                    detail,
                    started,
                ));
            }
            (Err(failure), _) | (_, Err(failure)) => {
                steps.push(failed("thinking", "Thinking switch", &failure, started))
            }
        }
    } else {
        steps.push(skipped(
            "thinking",
            "Thinking switch",
            "The model has no thinking switch.",
        ));
    }

    if model["vision"] == true {
        let started = Instant::now();
        let body = with_switch(
            json!({"model": id, "max_tokens": 32, "stream": false,
                   "messages": [{"role": "user", "content": [
                       {"type": "text", "text": "What color is this image? Answer with one word."},
                       {"type": "image_url", "image_url": {"url": RED_PNG}}]}]}),
            &switch,
            false,
        );
        match context.post_once("chat/completions", body).await {
            Ok(reply) => {
                let content = reply["choices"][0]["message"]["content"]
                    .as_str()
                    .unwrap_or("");
                let passed = content.to_ascii_lowercase().contains("red");
                steps.push(step(
                    "vision",
                    "Image input",
                    passed,
                    if passed {
                        excerpt(content)
                    } else {
                        format!("Expected red, got: {}", excerpt(content))
                    },
                    started,
                ));
            }
            Err(failure) => steps.push(failed("vision", "Image input", &failure, started)),
        }
    } else {
        steps.push(skipped(
            "vision",
            "Image input",
            "No vision projector is attached.",
        ));
    }
    if let Some(tps) = decode.as_f64() {
        steps.push(json!({"id": "speed", "label": "Decode speed", "status": "info", "detail": format!("{tps:.1} tok/s"), "tokens_per_second": tps}));
    }
    steps
}

type Verdict = Result<(bool, String)>;

fn vector(row: &Value) -> Vec<f64> {
    row["embedding"]
        .as_array()
        .map(|values| values.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default()
}

fn cosine(left: &[f64], right: &[f64]) -> Option<f64> {
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let scale = (dot(left, left) * dot(right, right)).sqrt();
    (left.len() == right.len() && scale > 0.0).then(|| dot(left, right) / scale)
}

/// Two sentences that say the same must score closer than one about something else.
fn judge_embeddings(reply: &Value) -> (bool, String) {
    let row = |index: usize| {
        reply["data"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["index"] == index))
            .map(vector)
            .unwrap_or_default()
    };
    let (first, same, other) = (row(0), row(1), row(2));
    match (cosine(&first, &same), cosine(&first, &other)) {
        (Some(same), Some(other)) => (
            same > other,
            format!("Similar sentences score {same:.2}, unrelated ones {other:.2}."),
        ),
        _ => (false, "The vectors were empty or of unequal length.".into()),
    }
}

async fn embeds(context: &Context<'_>, id: &str) -> Verdict {
    let input = [
        "The cat is sleeping on the sofa.",
        "A cat is asleep on the couch.",
        "Interest rates rose again last month.",
    ];
    let reply = context
        .post("embeddings", json!({"model": id, "input": input}))
        .await?;
    Ok(judge_embeddings(&reply))
}

const RERANK_ANSWER: u64 = 1;

fn judge_ranking(reply: &Value) -> (bool, String) {
    let best = reply["results"].as_array().and_then(|rows| {
        rows.iter()
            .filter_map(|row| Some((row["index"].as_u64()?, row["relevance_score"].as_f64()?)))
            .max_by(|left, right| left.1.total_cmp(&right.1))
    });
    match best {
        Some((RERANK_ANSWER, _)) => (true, "The document with the answer came first.".into()),
        Some(_) => (false, "A document without the answer came first.".into()),
        None => (false, "The reply ranked no documents.".into()),
    }
}

async fn ranks(context: &Context<'_>, id: &str) -> Verdict {
    let documents = [
        "The cat slept on the warm windowsill.",
        "Espresso is brewed by forcing hot water through ground coffee.",
        "Rain is expected tomorrow afternoon.",
    ];
    let reply = context
        .post(
            "rerank",
            json!({"model": id, "query": "How do I brew coffee with hot water", "documents": documents}),
        )
        .await?;
    Ok(judge_ranking(&reply))
}

/// Half of the clip's words are enough: this proves the path, not the model's accuracy.
fn judge_transcript(text: &str) -> (bool, String) {
    let words = |text: &str| -> Vec<String> {
        text.split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (heard, spoken) = (words(text), words(super::verify::SPEECH_CHECK_TEXT));
    let found = spoken.iter().filter(|word| heard.contains(word)).count();
    let detail = if heard.is_empty() {
        "The transcript was empty.".into()
    } else {
        format!("Heard: {}", excerpt(text))
    };
    (found * 2 >= spoken.len(), detail)
}

async fn transcribes(context: &Context<'_>, model: &Value, id: &str) -> Verdict {
    let text = super::verify::transcribe_clip(context, model, id).await?;
    Ok(judge_transcript(&text))
}

/// Quieter than this, about -40 dB, the audio counts as silent.
const AUDIBLE: u16 = 328;

fn judge_speech(wav: &[u8]) -> (bool, String) {
    let Some(audio) = crate::audio::decode_wav(wav) else {
        return (false, "The reply was not WAV audio.".into());
    };
    let seconds = audio.samples.len() as f64 / f64::from(audio.rate.max(1));
    let peak = audio
        .samples
        .iter()
        .map(|sample| sample.unsigned_abs())
        .max();
    if peak.unwrap_or(0) < AUDIBLE {
        (false, format!("{seconds:.1} s of silence."))
    } else if !(0.5..=15.0).contains(&seconds) {
        (
            false,
            format!("{seconds:.1} s of audio for one short sentence."),
        )
    } else {
        (true, format!("{seconds:.1} s of speech."))
    }
}

async fn speaks(context: &Context<'_>, id: &str) -> Verdict {
    let wav = super::verify::speak(context, id, super::verify::SPEECH_CHECK_TEXT).await?;
    Ok(judge_speech(&wav))
}

/// Runs the check for one registered model and returns `{model, checked_at_ms, steps, passed}`.
pub(super) async fn run(context: &Context<'_>, id: &str) -> Result<Value> {
    let model = context.model(id).await?;
    if model["policy"] == "disabled" {
        return Err(Failure::new(
            "model_disabled",
            format!("{id} is Disabled. Set it to On demand or Hot to check it."),
            409,
        ));
    }
    let started = Instant::now();
    let operations: Vec<&str> = model["operations"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let steps = if operations.contains(&"chat/completions") {
        chat_checks(context, &model, id).await
    } else {
        let (step_id, label, outcome) = match super::inspect::task_of(&model) {
            "embeddings" => ("meaning", "Meaning", embeds(context, id).await),
            "reranking" => ("order", "Order", ranks(context, id).await),
            "transcription" => ("words", "Words", transcribes(context, &model, id).await),
            "tts" => ("audio", "Audio", speaks(context, id).await),
            _ => (
                "request",
                "Request",
                super::verify::test_once(context, id)
                    .await
                    .map(|summary| (true, summary)),
            ),
        };
        vec![match outcome {
            Ok((passed, detail)) => step(step_id, label, passed, detail, started),
            Err(failure) => failed(step_id, label, &failure, started),
        }]
    };
    let passed = steps.iter().all(|step| step["status"] != "fail");
    let checked_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64);
    Ok(
        json!({"schema_version": 1, "model": id, "checked_at_ms": checked_at_ms, "seconds": started.elapsed().as_secs_f64(), "passed": passed, "steps": steps}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeddings_pass_only_when_the_similar_pair_scores_closer() {
        let reply = |rows: [[f64; 2]; 3]| {
            let data: Vec<Value> = rows
                .iter()
                .enumerate()
                .map(|(index, row)| json!({"index": index, "embedding": row}))
                .collect();
            json!({"data": data})
        };
        assert!(judge_embeddings(&reply([[1.0, 0.1], [1.0, 0.2], [0.0, 1.0]])).0);
        assert!(!judge_embeddings(&reply([[1.0, 0.0], [0.0, 1.0], [1.0, 0.1]])).0);
        assert!(!judge_embeddings(&reply([[0.5, 0.5]; 3])).0);
        assert!(!judge_embeddings(&reply([[0.0, 0.0]; 3])).0);
        assert!(!judge_embeddings(&json!({"data": []})).0);
    }

    #[test]
    fn a_ranking_passes_by_score_whatever_order_the_rows_come_in() {
        let row = |index: u64, score: f64| json!({"index": index, "relevance_score": score});
        let reply = |rows: [Value; 3]| json!({"results": rows});
        assert!(judge_ranking(&reply([row(0, -9.0), row(1, 3.0), row(2, -8.0)])).0);
        assert!(!judge_ranking(&reply([row(0, 4.0), row(1, 3.0), row(2, -8.0)])).0);
        assert!(!judge_ranking(&json!({"results": []})).0);
    }

    #[test]
    fn a_transcript_needs_half_of_the_spoken_words() {
        assert!(judge_transcript("just seeing if this is working").0);
        assert!(judge_transcript("Seeing if it is working!").0);
        assert!(!judge_transcript("Thank you for watching.").0);
        assert!(!judge_transcript(" ").0);
    }

    #[test]
    fn speech_must_be_audible_and_of_a_plausible_length() {
        let tone =
            |level: i16, seconds: usize| crate::audio::wav(&vec![level; 24_000 * seconds], 24_000);
        assert!(judge_speech(&tone(8_000, 2)).0);
        assert!(!judge_speech(&tone(10, 2)).0);
        assert!(!judge_speech(&tone(8_000, 40)).0);
        assert!(!judge_speech(&tone(8_000, 0)).0);
        assert!(!judge_speech(b"not audio").0);
    }
}
