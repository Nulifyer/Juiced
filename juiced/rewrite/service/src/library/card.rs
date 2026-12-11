//! llama.cpp command lines a model card's README suggests, reduced to the launch flags Juiced
//! accepts. They are shown beside Juiced's own launch and never applied.

use crate::config::Provider;
use crate::runtime_arguments::{Passthrough, passthrough};
use serde::Serialize;

const TOOLS: &[&str] = &["llama-server", "llama-cli", "llama-mtmd-cli"];
const MAXIMUM_COMMANDS: usize = 8;
const MAXIMUM_FLAGS: usize = 32;
pub const MAXIMUM_README_BYTES: u64 = 512 * 1024;

/// Flags that drive one interactive run rather than a server: prompts, input files and
/// conversation modes.
const ONE_RUN: &[&str] = &[
    "-p",
    "--prompt",
    "-f",
    "--file",
    "-sys",
    "--system-prompt",
    "--image",
    "--audio",
    "-cnv",
    "--conversation",
    "-no-cnv",
    "--no-conversation",
    "-st",
    "--single-turn",
    "-i",
    "--interactive",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Flag {
    pub flag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Command {
    pub tool: String,
    pub flags: Vec<Flag>,
}

/// Lines inside fenced code blocks, with shell line continuations joined.
fn code_lines(readme: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut fence: Option<String> = None;
    let mut pending = String::new();
    for line in readme.lines() {
        let trimmed = line.trim_start();
        let marker: String = trimmed
            .chars()
            .take_while(|character| *character == '`' || *character == '~')
            .collect();
        if marker.len() >= 3
            && marker
                .chars()
                .all(|character| character == marker.as_bytes()[0] as char)
        {
            match &fence {
                Some(open)
                    if marker.starts_with(open.as_str())
                        && trimmed[marker.len()..].trim().is_empty() =>
                {
                    if !pending.is_empty() {
                        lines.push(std::mem::take(&mut pending));
                    }
                    fence = None;
                }
                Some(_) => {}
                None => fence = Some(marker),
            }
            continue;
        }
        if fence.is_none() {
            continue;
        }
        let text = line.trim();
        let (body, continued) = match text.strip_suffix('\\').or_else(|| text.strip_suffix('^')) {
            Some(body) => (body, true),
            None => (text, false),
        };
        if !pending.is_empty() {
            pending.push(' ');
        }
        pending.push_str(body.trim());
        if !continued {
            lines.push(std::mem::take(&mut pending));
        }
    }
    lines
}

/// Splits one shell line into words, honouring quotes and stopping at a comment or at the end
/// of the first command (`|`, `&&`, `;`, `>`).
fn words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    for character in line.chars() {
        match (quote, character) {
            (Some(open), close) if open == close => quote = None,
            (Some(_), other) => current.push(other),
            (None, '\'' | '"') => {
                quote = Some(character);
                started = true;
            }
            (None, '#') if !started => break,
            (None, '|' | ';' | '>' | '&') => break,
            (None, space) if space.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, other) => {
                current.push(other);
                started = true;
            }
        }
    }
    if started && quote.is_none() {
        words.push(current);
    }
    words
}

fn tool(word: &str) -> Option<&'static str> {
    let name = word.rsplit(['/', '\\']).next()?;
    let name = name.strip_suffix(".exe").unwrap_or(name);
    TOOLS.iter().copied().find(|tool| *tool == name)
}

/// Values that point somewhere on the publisher's machine or stand for something the reader
/// fills in.
fn local_value(value: &str) -> bool {
    value.contains('/')
        || value.contains('\\')
        || value.contains('$')
        || (value.starts_with('<') && value.ends_with('>'))
        || value.to_ascii_lowercase().ends_with(".gguf")
        || value.parse::<std::net::IpAddr>().is_ok()
        || value.eq_ignore_ascii_case("localhost")
}

fn command(tool: &str, arguments: &[String]) -> Option<Command> {
    let mut flags = Vec::new();
    let mut position = 0;
    while position < arguments.len() {
        let word = &arguments[position];
        position += 1;
        if !word.starts_with('-') {
            continue;
        }
        let (flag, inline) = match word.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_owned())),
            _ => (word.as_str(), None),
        };
        let next_value = || {
            arguments
                .get(position)
                .filter(|next| !next.starts_with('-') || next[1..].parse::<f64>().is_ok())
                .cloned()
        };
        let (keep, arity) = match passthrough(Provider::LlamaCpp, flag) {
            Passthrough::Accepted(arity) => (!ONE_RUN.contains(&flag), arity),
            _ => (false, u8::from(inline.is_none() && next_value().is_some())),
        };
        let value = match (arity, inline) {
            (_, Some(value)) => Some(value),
            (0, None) => None,
            (_, None) => {
                let value = next_value();
                if value.is_some() {
                    position += 1;
                }
                value
            }
        };
        if !keep || value.as_deref().is_some_and(local_value) {
            continue;
        }
        if flags.len() < MAXIMUM_FLAGS {
            flags.push(Flag {
                flag: flag.to_owned(),
                value,
            });
        }
    }
    (!flags.is_empty()).then(|| Command {
        tool: tool.to_owned(),
        flags,
    })
}

/// The `llama-server`, `llama-cli` and `llama-mtmd-cli` commands in the README's code blocks,
/// keeping only flags Juiced accepts for llama.cpp and dropping paths, hosts, ports, model and
/// file arguments. Commands left with no flags are skipped; repeated ones appear once.
pub fn commands(readme: &str) -> Vec<Command> {
    let mut found: Vec<Command> = Vec::new();
    for line in code_lines(readme) {
        let words = words(&line);
        let Some(start) = words.iter().position(|word| tool(word).is_some()) else {
            continue;
        };
        if words[..start].iter().any(|word| !word.contains('=')) {
            continue;
        }
        let Some(command) = command(tool(&words[start]).unwrap_or_default(), &words[start + 1..])
        else {
            continue;
        };
        if !found.contains(&command) && found.len() < MAXIMUM_COMMANDS {
            found.push(command);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(command: &Command) -> Vec<(&str, Option<&str>)> {
        command
            .flags
            .iter()
            .map(|flag| (flag.flag.as_str(), flag.value.as_deref()))
            .collect()
    }

    #[test]
    fn ista_qwen4_card_keeps_launch_flags_and_drops_files_and_prompts() {
        let found = commands(include_str!("card_fixtures/ista_qwen4.md"));
        let shown: Vec<_> = found
            .iter()
            .map(|command| (command.tool.as_str(), flags(command)))
            .collect();
        assert_eq!(
            shown,
            [
                ("llama-cli", vec![("-ngl", Some("99"))]),
                ("llama-server", vec![("-ngl", Some("99"))]),
                (
                    "llama-server",
                    vec![
                        ("-ngl", Some("99")),
                        ("--spec-type", Some("draft-mtp")),
                        ("--spec-draft-n-max", Some("3")),
                    ]
                ),
                (
                    "llama-server",
                    vec![("-ngl", Some("99")), ("--reasoning-effort", Some("xhigh"))]
                ),
            ]
        );
    }

    #[test]
    fn ista_qwen38_card_drops_the_projector_image_and_prompt() {
        let found = commands(include_str!("card_fixtures/ista_qwen38.md"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].tool, "llama-cli");
        assert_eq!(flags(&found[0]), [("-ngl", Some("99"))]);
    }

    #[test]
    fn unsloth_cards_keep_drafting_flags_and_drop_the_drafter_path() {
        let found = commands(include_str!("card_fixtures/unsloth_qwen4_mtp.md"));
        assert_eq!(found.len(), 1);
        assert_eq!(
            flags(&found[0]),
            [
                ("--spec-type", Some("draft-mtp")),
                ("--spec-draft-n-max", Some("2"))
            ]
        );
        assert!(commands(include_str!("card_fixtures/unsloth_qwen4_root.md")).is_empty());
    }

    #[test]
    fn hub_downloads_alone_suggest_nothing() {
        assert!(commands(include_str!("card_fixtures/bartowski_qwen38.md")).is_empty());
        assert!(commands(include_str!("card_fixtures/ggml_org_qwen38.md")).is_empty());
    }

    #[test]
    fn hosts_ports_and_placeholders_never_survive() {
        let readme = "```sh\nCUDA_VISIBLE_DEVICES=0 ./build/bin/llama-server -m /models/x.gguf --host 0.0.0.0 --port 8080 -c $CTX --temp=0.6 -fa on --top-k 20 # comment\n```\n";
        let found = commands(readme);
        assert_eq!(
            flags(&found[0]),
            [
                ("--temp", Some("0.6")),
                ("-fa", Some("on")),
                ("--top-k", Some("20"))
            ]
        );
    }

    #[test]
    fn text_outside_code_blocks_and_other_tools_are_ignored() {
        let readme = "Run llama-server -c 4096 for chat.\n\n```bash\nollama run x -c 4096\npython -m llama-server -c 1\n```\n";
        assert!(commands(readme).is_empty());
    }
}
