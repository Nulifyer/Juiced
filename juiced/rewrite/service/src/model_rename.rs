//! Renames the model in streamed engine replies. Some engines report their model file or
//! directory in the `model` field instead of the name the client asked for.

const KEY: &[u8] = b"\"model\"";
/// A held-back field this long is not a model name; it passes through unchanged.
const MAX_PENDING: usize = 64 * 1024;

/// Replaces the value of every `"model": "..."` field in a streamed JSON or SSE reply. Quotes
/// inside generated text arrive escaped, so the unescaped key only matches the JSON structure.
pub struct ModelRename {
    id: Vec<u8>,
    pending: Vec<u8>,
}

enum Field {
    /// The value's opening quote ends just before this offset.
    Value(usize),
    Incomplete,
    Other,
}

impl ModelRename {
    pub fn new(id: &str) -> Self {
        let quoted = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
        Self {
            id: quoted.as_bytes()[1..quoted.len() - 1].to_vec(),
            pending: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut input = std::mem::take(&mut self.pending);
        input.extend_from_slice(bytes);
        let mut output = Vec::with_capacity(input.len());
        let mut position = 0;
        while let Some(found) = find(&input[position..], KEY) {
            let start = position + found;
            let after = start + KEY.len();
            let value = match field(&input[after..]) {
                Field::Other => {
                    output.extend_from_slice(&input[position..after]);
                    position = after;
                    continue;
                }
                Field::Incomplete => None,
                Field::Value(offset) => {
                    let value = after + offset;
                    closing_quote(&input[value..]).map(|end| (value, end))
                }
            };
            let Some((value, end)) = value else {
                output.extend_from_slice(&input[position..start]);
                if input.len() - start > MAX_PENDING {
                    output.extend_from_slice(&input[start..]);
                } else {
                    self.pending = input[start..].to_vec();
                }
                return output;
            };
            output.extend_from_slice(&input[position..value]);
            output.extend_from_slice(&self.id);
            position = value + end;
        }
        let rest = &input[position..];
        let keep = (1..KEY.len().min(rest.len() + 1))
            .rev()
            .find(|length| rest.ends_with(&KEY[..*length]))
            .unwrap_or(0);
        output.extend_from_slice(&rest[..rest.len() - keep]);
        self.pending = rest[rest.len() - keep..].to_vec();
        output
    }

    /// Bytes still held back when the reply ends.
    pub fn finish(self) -> Vec<u8> {
        self.pending
    }
}

/// Reads the `: "` that follows a `"model"` key, allowing JSON whitespace around the colon.
fn field(text: &[u8]) -> Field {
    let mut colon = false;
    for (offset, byte) in text.iter().enumerate() {
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => {}
            b':' if !colon => colon = true,
            b'"' if colon => return Field::Value(offset + 1),
            _ => return Field::Other,
        }
    }
    Field::Incomplete
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The offset of the quote that closes a JSON string, skipping escaped characters.
fn closing_quote(text: &[u8]) -> Option<usize> {
    let mut position = 0;
    while position < text.len() {
        match text[position] {
            b'\\' => position += 2,
            b'"' => return Some(position),
            _ => position += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renamed(reply: &[u8], split: usize) -> String {
        let mut rename = ModelRename::new("user.qwen");
        let mut output = Vec::new();
        for chunk in reply.chunks(split) {
            output.extend(rename.push(chunk));
        }
        output.extend(rename.finish());
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn replies_name_the_juiced_model_even_when_split_across_chunks() {
        let reply = br#"data: {"id":"3","model":"/srv/models/x\"y","choices":[{"delta":{"content":"say \"model\":\"no\""}}]}

data: {"model" : "/srv/models/x\"y", "tag": "model", "n": {"model":
 "Qwen3-exl3"}}

"#;
        let expected = String::from_utf8_lossy(reply)
            .replace(r#""model":"/srv/models/x\"y""#, r#""model":"user.qwen""#)
            .replace(
                r#""model" : "/srv/models/x\"y""#,
                r#""model" : "user.qwen""#,
            )
            .replace("\"model\":\n \"Qwen3-exl3\"", "\"model\":\n \"user.qwen\"");
        for split in [1, 2, 5, 9, 13, 40, reply.len()] {
            assert_eq!(renamed(reply, split), expected, "chunks of {split}");
        }
    }

    #[test]
    fn a_key_that_is_not_a_model_field_passes_through() {
        for reply in [
            &br#"{"text":"model","n":1}"#[..],
            br#"{"model":1}"#,
            br#"["model", "x"]"#,
            br#"{"model":"unterminated"#,
        ] {
            for split in [1, 3, reply.len()] {
                assert_eq!(renamed(reply, split).as_bytes(), reply, "{split}");
            }
        }
    }
}
