//! The context numbers of one chat or completion reply, added to the reply as
//! `juiced_context`: the slot's capacity, the prompt's tokens, how many of them the engine
//! evaluated and how many it reused from its cache, and the tokens it generated. Only numbers
//! the engine reported are given; a missing one stays absent.

use serde::Serialize;
use serde_json::Value;

pub const FIELD: &str = "juiced_context";
/// A non-streamed reply larger than this passes through unchanged.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;
/// An SSE event longer than this passes through unchanged.
const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Context {
    /// Tokens one request may hold: llama-server's per-slot `n_ctx`, or the context length a
    /// vLLM or SGLang worker was launched with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity_tokens: Option<u64>,
    /// Every prompt token, cached or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Prompt tokens the engine processed for this request (llama.cpp `timings.prompt_n`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evaluated_tokens: Option<u64>,
    /// Prompt tokens reused from the engine's cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generated_tokens: Option<u64>,
}

fn count(object: &Value, key: &str) -> Option<u64> {
    object.get(key)?.as_u64()
}

impl Context {
    pub fn is_empty(&self) -> bool {
        Self {
            capacity_tokens: None,
            ..*self
        } == Self::default()
    }

    /// Takes what one reply object or stream chunk reports. llama.cpp's `prompt_n` and
    /// `cache_n` don't overlap, so together they are the prompt when no usage says it.
    fn observe(&mut self, payload: &Value) {
        let usage = payload.get("usage").filter(|usage| usage.is_object());
        let timings = payload.get("timings").filter(|timings| timings.is_object());
        if let Some(timings) = timings {
            self.evaluated_tokens = count(timings, "prompt_n").or(self.evaluated_tokens);
            self.cached_tokens = count(timings, "cache_n").or(self.cached_tokens);
            self.generated_tokens = count(timings, "predicted_n").or(self.generated_tokens);
        }
        if let Some(usage) = usage {
            self.prompt_tokens = count(usage, "prompt_tokens").or(self.prompt_tokens);
            self.generated_tokens = count(usage, "completion_tokens").or(self.generated_tokens);
            if timings
                .and_then(|timings| count(timings, "cache_n"))
                .is_none()
            {
                self.cached_tokens = usage
                    .get("prompt_tokens_details")
                    .and_then(|details| count(details, "cached_tokens"))
                    .or(self.cached_tokens);
            }
        }
        if self.prompt_tokens.is_none()
            && let (Some(evaluated), Some(cached)) = (self.evaluated_tokens, self.cached_tokens)
        {
            self.prompt_tokens = evaluated.checked_add(cached);
        }
    }

    fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

enum Mode {
    Json(Vec<u8>),
    Events,
    Passthrough,
}

/// Adds [`FIELD`] to a reply as it streams through: to a JSON body, or to the last event of a
/// stream that carries `finish_reason` or usage. Only those events wait, and only until the
/// next event or the end, so tokens still reach the client as they come.
pub struct Annotator {
    mode: Mode,
    context: Context,
    pending: Vec<u8>,
    held: Vec<(Vec<u8>, Value)>,
}

impl Annotator {
    /// `None` for a reply that is neither JSON nor an event stream.
    pub fn new(content_type: Option<&str>, capacity: Option<u64>) -> Option<Self> {
        let kind = content_type?.to_ascii_lowercase();
        let mode = if kind.starts_with("application/json") {
            Mode::Json(Vec::new())
        } else if kind.starts_with("text/event-stream") {
            Mode::Events
        } else {
            return None;
        };
        Some(Self {
            mode,
            context: Context {
                capacity_tokens: capacity,
                ..Context::default()
            },
            pending: Vec::new(),
            held: Vec::new(),
        })
    }

    pub fn context(&self) -> Context {
        self.context
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        match &mut self.mode {
            Mode::Passthrough => bytes.to_vec(),
            Mode::Json(body) => {
                if body.len() + bytes.len() > MAX_BODY_BYTES {
                    let mut out = std::mem::take(body);
                    out.extend_from_slice(bytes);
                    self.mode = Mode::Passthrough;
                    return out;
                }
                body.extend_from_slice(bytes);
                Vec::new()
            }
            Mode::Events => {
                self.pending.extend_from_slice(bytes);
                let mut out = Vec::new();
                while let Some((end, separator)) = event_end(&self.pending) {
                    let event: Vec<u8> = self.pending.drain(..end + separator).collect();
                    self.event(event, &mut out);
                }
                if self.pending.len() > MAX_EVENT_BYTES {
                    self.flush(false, &mut out);
                    out.append(&mut self.pending);
                    self.mode = Mode::Passthrough;
                }
                out
            }
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        match std::mem::replace(&mut self.mode, Mode::Passthrough) {
            Mode::Passthrough => std::mem::take(&mut self.pending),
            Mode::Json(body) => {
                let Ok(reply) = serde_json::from_slice::<Value>(&body) else {
                    return body;
                };
                if !reply.is_object() || reply.get("error").is_some() {
                    return body;
                }
                self.context.observe(&reply);
                if self.context.is_empty() {
                    return body;
                }
                appended(&body, &self.context.value()).unwrap_or(body)
            }
            Mode::Events => {
                let mut out = Vec::new();
                self.flush(true, &mut out);
                out.append(&mut self.pending);
                out
            }
        }
    }

    fn event(&mut self, raw: Vec<u8>, out: &mut Vec<u8>) {
        let data = event_data(&raw);
        if data.as_deref() == Some("[DONE]") {
            self.flush(true, out);
            out.extend_from_slice(&raw);
            return;
        }
        let Some(payload) = data
            .and_then(|data| serde_json::from_str::<Value>(&data).ok())
            .filter(Value::is_object)
        else {
            self.flush(false, out);
            out.extend_from_slice(&raw);
            return;
        };
        self.context.observe(&payload);
        if final_chunk(&payload) {
            self.held.push((raw, payload));
            return;
        }
        self.flush(false, out);
        out.extend_from_slice(&raw);
    }

    /// Releases held events; with `last`, the final one carries the context.
    fn flush(&mut self, last: bool, out: &mut Vec<u8>) {
        let held = std::mem::take(&mut self.held);
        let count = held.len();
        for (index, (raw, payload)) in held.into_iter().enumerate() {
            let annotate = last && index + 1 == count && !self.context.is_empty();
            let annotated = (annotate && payload.get("error").is_none())
                .then(|| with_data(&raw, &self.context.value()))
                .flatten();
            out.extend_from_slice(annotated.as_deref().unwrap_or(&raw));
        }
    }
}

/// The end of the first complete event and the length of its blank-line separator.
fn event_end(bytes: &[u8]) -> Option<(usize, usize)> {
    let lf = bytes.windows(2).position(|window| window == b"\n\n");
    let crlf = bytes.windows(4).position(|window| window == b"\r\n\r\n");
    match (lf, crlf) {
        (Some(lf), Some(crlf)) if crlf < lf => Some((crlf, 4)),
        (Some(lf), _) => Some((lf, 2)),
        (None, Some(crlf)) => Some((crlf, 4)),
        (None, None) => None,
    }
}

fn event_data(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?;
    let lines: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// A JSON object's text with [`FIELD`] added before its closing brace, so everything the
/// engine sent keeps its bytes and key order.
fn appended(object: &[u8], context: &Value) -> Option<Vec<u8>> {
    let close = object.iter().rposition(|byte| *byte == b'}')?;
    let empty = object[..close]
        .iter()
        .rev()
        .find(|byte| !byte.is_ascii_whitespace())
        == Some(&b'{');
    let mut out = Vec::with_capacity(object.len() + 160);
    out.extend_from_slice(&object[..close]);
    if !empty {
        out.push(b',');
    }
    out.extend_from_slice(format!("\"{FIELD}\":{context}").as_bytes());
    out.extend_from_slice(&object[close..]);
    Some(out)
}

/// The event with the field added to its one-line JSON data. A payload split over several
/// data lines is left as it came.
fn with_data(raw: &[u8], context: &Value) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(raw).ok()?;
    let mut lines = text.split_inclusive('\n');
    let mut out = Vec::with_capacity(raw.len() + 160);
    let mut done = false;
    for line in lines.by_ref() {
        if !done && line.starts_with("data:") {
            let body = line.trim_end_matches(['\r', '\n']);
            let ending = &line[body.len()..];
            out.extend_from_slice(&appended(body.as_bytes(), context)?);
            out.extend_from_slice(ending.as_bytes());
            done = true;
        } else if line.starts_with("data:") {
            return None;
        } else {
            out.extend_from_slice(line.as_bytes());
        }
    }
    done.then_some(out)
}

/// A chunk that ends a choice or carries the request's usage: what may be the last chunk.
fn final_chunk(payload: &Value) -> bool {
    let choices = payload.get("choices").and_then(Value::as_array);
    let finished = choices.is_some_and(|choices| {
        choices
            .iter()
            .any(|choice| choice.get("finish_reason").is_some_and(Value::is_string))
    });
    let usage_only = payload.get("usage").is_some_and(Value::is_object)
        && choices.is_none_or(|choices| choices.is_empty());
    finished || usage_only
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(content_type: &str, capacity: Option<u64>, chunks: &[&[u8]]) -> (Vec<u8>, Context) {
        let mut annotator = Annotator::new(Some(content_type), capacity).unwrap();
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend(annotator.push(chunk));
        }
        let context = annotator.context();
        out.extend(annotator.finish());
        (out, context)
    }

    fn events(bytes: &[u8]) -> Vec<Value> {
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .split("\n\n")
            .filter_map(|event| event.strip_prefix("data: "))
            .filter(|data| *data != "[DONE]")
            .map(|data| serde_json::from_str(data).unwrap())
            .collect()
    }

    #[test]
    fn a_llama_cpp_reply_reports_slot_prompt_evaluated_cached_and_generated() {
        let body = json!({
            "id": "chatcmpl-1", "object": "chat.completion",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hi"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 1650, "completion_tokens": 4, "total_tokens": 1654},
            "timings": {"cache_n": 1631, "prompt_n": 19, "predicted_n": 4, "predicted_per_second": 41.5}
        });
        let bytes = serde_json::to_vec(&body).unwrap();
        let (out, _) = run(
            "application/json; charset=utf-8",
            Some(32768),
            &[&bytes[..40], &bytes[40..]],
        );
        let reply: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            reply[FIELD],
            json!({"capacity_tokens": 32768, "prompt_tokens": 1650, "evaluated_tokens": 19,
                   "cached_tokens": 1631, "generated_tokens": 4})
        );
        assert_eq!(
            reply["choices"], body["choices"],
            "the reply is otherwise unchanged"
        );
        assert_eq!(reply["timings"], body["timings"]);
    }

    #[test]
    fn the_engine_bytes_stay_as_they_came() {
        let body = br#"{"id":"c","object":"chat.completion","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":1}}"#;
        let (out, _) = run("application/json", None, &[body]);
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.starts_with(&String::from_utf8(body[..body.len() - 1].to_vec()).unwrap()),
            "{text}"
        );
        assert!(
            text.ends_with(r#","juiced_context":{"generated_tokens":1,"prompt_tokens":3}}"#),
            "{text}"
        );
        assert_eq!(
            appended(b"{ }", &json!(1)).unwrap(),
            br#"{ "juiced_context":1}"#.to_vec()
        );
    }

    #[test]
    fn a_reply_without_timings_gives_only_what_usage_says() {
        let body = json!({
            "id": "chatcmpl-2", "choices": [{"index": 0, "message": {"content": "x"}, "finish_reason": "length"}],
            "usage": {"prompt_tokens": 9, "completion_tokens": 3, "prompt_tokens_details": {"cached_tokens": 6}}
        });
        let (out, _) = run(
            "application/json",
            None,
            &[&serde_json::to_vec(&body).unwrap()],
        );
        let reply: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            reply[FIELD],
            json!({"prompt_tokens": 9, "cached_tokens": 6, "generated_tokens": 3}),
            "evaluated tokens and capacity stay absent rather than guessed"
        );

        let bare = json!({"id": "x", "choices": [{"index": 0, "message": {"content": "x"}, "finish_reason": "stop"}]});
        let bytes = serde_json::to_vec(&bare).unwrap();
        let (out, _) = run("application/json", Some(4096), &[&bytes]);
        assert_eq!(
            out, bytes,
            "a reply that reports no counts is passed through as it came"
        );
    }

    #[test]
    fn the_final_stream_chunk_carries_the_context() {
        let stream = concat!(
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"timings\":{\"prompt_n\":5,\"cache_n\":2,\"predicted_n\":9}}\n\n",
            "data: [DONE]\n\n"
        )
        .as_bytes();
        let (out, context) = run(
            "text/event-stream",
            Some(8192),
            &[&stream[..37], &stream[37..150], &stream[150..]],
        );
        let chunks = events(&out);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].get(FIELD), None);
        assert_eq!(chunks[1].get(FIELD), None);
        assert_eq!(
            chunks[2][FIELD],
            json!({"capacity_tokens": 8192, "prompt_tokens": 7, "evaluated_tokens": 5, "cached_tokens": 2, "generated_tokens": 9})
        );
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("data: [DONE]\n\n")
        );
        assert_eq!(context.cached_tokens, Some(2));
    }

    #[test]
    fn content_chunks_are_not_held_back() {
        let mut annotator = Annotator::new(Some("text/event-stream"), None).unwrap();
        let token = b"data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"},\"finish_reason\":null}]}\n\n";
        assert_eq!(annotator.push(token), token.to_vec());
        let last = b"data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        assert!(
            annotator.push(last).is_empty(),
            "a finishing chunk waits for usage"
        );
        let usage = b"data: {\"id\":\"c\",\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":8}}}\n\n";
        assert!(annotator.push(usage).is_empty());
        let out = annotator.push(b"data: [DONE]\n\n");
        let chunks = events(&out);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].get(FIELD), None);
        assert_eq!(
            chunks[1][FIELD],
            json!({"prompt_tokens": 12, "cached_tokens": 8, "generated_tokens": 2}),
            "the usage chunk that comes last carries it"
        );
    }

    #[test]
    fn errors_and_other_content_types_pass_through() {
        assert!(Annotator::new(Some("audio/wav"), None).is_none());
        assert!(Annotator::new(None, None).is_none());
        let error = br#"{"error":{"message":"bad","usage":{"prompt_tokens":3}}}"#;
        let (out, _) = run("application/json", Some(10), &[error]);
        assert_eq!(
            serde_json::from_slice::<Value>(&out).unwrap().get(FIELD),
            None
        );
        let broken = b"not json";
        let (out, _) = run("application/json", Some(10), &[broken]);
        assert_eq!(out, broken);
        let stream = b"data: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n";
        let (out, _) = run("text/event-stream", Some(10), &[stream]);
        assert_eq!(
            out,
            stream.to_vec(),
            "a stream cut before [DONE] keeps its last chunk"
        );
    }

    #[test]
    fn crlf_events_keep_their_framing() {
        let stream = b"event: message\r\ndata: {\"id\":\"c\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":1}}\r\n\r\ndata: [DONE]\r\n\r\n";
        let (out, _) = run("text/event-stream", None, &[stream]);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("event: message\r\ndata: {"), "{text}");
        let data = text
            .lines()
            .find_map(|line| line.strip_prefix("data: {"))
            .unwrap();
        let chunk: Value = serde_json::from_str(&format!("{{{data}")).unwrap();
        assert_eq!(
            chunk[FIELD],
            json!({"prompt_tokens": 4, "generated_tokens": 1})
        );
        assert!(text.ends_with("data: [DONE]\r\n\r\n"));
    }
}
