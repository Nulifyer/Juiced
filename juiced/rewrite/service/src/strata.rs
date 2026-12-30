//! Strata launch contract.
//!
//! Strata's C++ engine has no HTTP listener: the Control bundle's `serve/server.py` starts it,
//! drives it over stdin and stdout, and serves the OpenAI API. The server reads the engine's
//! program, arguments and tokenizer from a run config, so a launch writes one into the worker's
//! private workspace together with the tokenizer Strata extracts from the GGUF. The stored
//! profile holds the engine's own arguments; `--port` there is the server's.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// A first load reads the whole GGUF and pins the experts that do not fit in VRAM.
pub const STARTUP: Duration = Duration::from_secs(20 * 60);
/// The engine decodes one sequence at a time unless `--batch` gives it slots.
pub const PARALLEL: u32 = 1;
/// Drafts per verify step from the GGUF's MTP layer, as Strata's setup writes for Qwen3.6.
pub const MTP_DRAFTS: u32 = 2;

const SERVER: &str = "serve/server.py";
const TOKENIZER_TOOL: &str = "tools/strata_tokenizer.py";
const CONTROL: &str = "control";
const ENGINE: &str = "strata";
const TOKENIZER_TIMEOUT: Duration = Duration::from_secs(120);

/// Engine flags Juiced accepts after the manager-owned `--native` and `--port`. Paths,
/// drafter packs, control vectors, diagnostics and benchmark switches are left out.
pub fn flag_arity(flag: &str) -> Option<u8> {
    match flag {
        "--kv-grow"
        | "--vram-elastic"
        | "--batch-mtp"
        | "--prompt-cache-tail"
        | "--prompt-cache-spread"
        | "--no-pool" => Some(0),
        "--max-context"
        | "--prefill"
        | "--mtp"
        | "--kv"
        | "--kv-resident"
        | "--prompt-cache"
        | "--prompt-cache-every"
        | "--conversation-cache-mib"
        | "--conversation-cache-slots"
        | "--conversation-cache-min-tokens"
        | "--conversation-cache-park-gain"
        | "--batch"
        | "--slots"
        | "--spec"
        | "--spec-min-p"
        | "--suffix-draft"
        | "--mtp-max-t"
        | "--lookup-max-t"
        | "--short-read"
        | "--expert-vram"
        | "--vram-reserve-mib"
        | "--pool-workers"
        | "--memory-limit-mib"
        | "--rope-scaling"
        | "--rope-scale"
        | "--yarn-orig-ctx" => Some(1),
        _ => None,
    }
}

/// Rewrites a GGUF registration for Strata. `mtp` is whether the GGUF carries the MTP layer.
pub fn registration(registration: &mut Value, context: u64, mtp: bool) {
    let mut args: Vec<String> = ["--native", "{model}", "--port", "{port}", "--max-context"]
        .map(str::to_owned)
        .into();
    args.extend([context.to_string(), "--prefill".into(), "auto".into()]);
    if mtp {
        args.extend(["--mtp".into(), MTP_DRAFTS.to_string()]);
    }
    let profile = &mut registration["execution_profile"];
    profile["adapter"] = json!(crate::config::Provider::Strata);
    profile["implementation_id"] = json!(crate::config::Provider::Strata.implementation_id());
    profile["args"] = json!(args);
    profile["options"] = json!({});
    registration["max_inflight"] = json!(PARALLEL);
}

#[derive(Debug)]
pub struct Error {
    pub code: &'static str,
    pub message: &'static str,
}

fn error(code: &'static str, message: &'static str) -> Error {
    Error { code, message }
}

/// Prepares the workspace and returns the server's arguments for `python3.12`: extracts the
/// tokenizer, writes the run config from the resolved engine `arguments`, and binds the
/// server to loopback on the port they name.
pub fn launch(
    root: &Path,
    python: &Path,
    workspace: &Path,
    arguments: &[String],
    model_name: &str,
    deadline: Instant,
) -> Result<Vec<String>, Error> {
    let mut engine = Vec::with_capacity(arguments.len());
    let mut port = None;
    let mut model = None;
    let mut position = 0;
    while position < arguments.len() {
        let flag = arguments[position].as_str();
        let value = arguments.get(position + 1);
        match (flag, value) {
            ("--port", Some(value)) => {
                port = Some(value.clone());
                position += 2;
            }
            ("--native", Some(value)) => {
                model = Some(PathBuf::from(value));
                engine.extend([flag.to_owned(), value.clone()]);
                position += 2;
            }
            _ => {
                engine.push(flag.to_owned());
                position += 1;
            }
        }
    }
    let (Some(port), Some(model)) = (port, model) else {
        return Err(error(
            "strata_launch_binding",
            "The Strata worker needs its model and port bindings.",
        ));
    };
    let control = root.join(CONTROL);
    let pack = workspace.join("pack");
    tokenizer(python, &control, &model, &pack, deadline)?;
    let config = json!({
        "exe": root.join(ENGINE),
        "args": engine,
        "cwd": control,
        "tokenizer": pack.join("tokenizer"),
        "model_name": model_name,
        "arch": "qwen35moe",
        "log": workspace.join("strata.log"),
        "lib_dirs": [root],
        "open_browser": false,
        "fit_max_tokens": true,
    });
    let config_path = workspace.join("strata.json");
    std::fs::write(&config_path, config.to_string()).map_err(|_| {
        error(
            "strata_workspace",
            "The Strata run config could not be written to the worker workspace.",
        )
    })?;
    let text = |path: &Path| {
        path.to_str().map(str::to_owned).ok_or_else(|| {
            error(
                "launch_path_encoding",
                "The Strata worker needs UTF-8 paths.",
            )
        })
    };
    Ok(vec![
        "-I".into(),
        "-B".into(),
        text(&control.join(SERVER))?,
        "--engine".into(),
        "strata".into(),
        "--config".into(),
        text(&config_path)?,
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port,
        "--offline".into(),
        "--no-api-key".into(),
    ])
}

/// Runs Strata's own tool to write the GGUF's tokenizer into `pack/tokenizer`.
fn tokenizer(
    python: &Path,
    control: &Path,
    model: &Path,
    pack: &Path,
    deadline: Instant,
) -> Result<(), Error> {
    let failed = || {
        error(
            "strata_tokenizer",
            "Strata could not extract the tokenizer from the GGUF file.",
        )
    };
    let mut child = Command::new(python)
        .args(["-I", "-B"])
        .arg(control.join(TOKENIZER_TOOL))
        .arg("--gguf")
        .arg(model)
        .arg("--out")
        .arg(pack)
        .current_dir(control)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| failed())?;
    let limit = deadline.min(Instant::now() + TOKENIZER_TIMEOUT);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return Err(failed()),
            Ok(None) if Instant::now() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    if pack.join("tokenizer").join("vocab.json").is_file() {
        Ok(())
    } else {
        Err(failed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &Value) -> Vec<String> {
        values
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_gguf_registration_becomes_a_strata_launch() {
        let mut registration = json!({"execution_profile": {
            "adapter": "llama-cpp", "implementation_id": "llama-cpp",
            "args": ["--model", "{model}", "--port", "{port}", "--host", "127.0.0.1"],
            "options": {"context_tokens": 8192},
        }});
        super::registration(&mut registration, 32768, true);
        let profile = &registration["execution_profile"];
        assert_eq!(profile["adapter"], "strata");
        assert_eq!(profile["implementation_id"], "strata");
        assert_eq!(registration["max_inflight"], 1);
        let args = strings(&profile["args"]);
        assert_eq!(
            args,
            [
                "--native",
                "{model}",
                "--port",
                "{port}",
                "--max-context",
                "32768",
                "--prefill",
                "auto",
                "--mtp",
                "2"
            ]
        );
        let strata = crate::config::Provider::Strata;
        let template = crate::runtime_arguments::validate(strata, &args).unwrap();
        assert!(strata.holds_companion_sets());
        let projector = ("mmproj.gguf", crate::artifacts::ArtifactRole::Projector);
        template.verify_members([projector]).unwrap();
        let shard = ("part-2.gguf", crate::artifacts::ArtifactRole::WeightShard);
        assert!(template.verify_members([projector, shard]).is_err());
        super::registration(&mut registration, 8192, false);
        assert!(!strings(&registration["execution_profile"]["args"]).contains(&"--mtp".into()));
    }

    #[test]
    fn paths_and_diagnostics_are_not_engine_arguments() {
        for flag in [
            "--pack",
            "--ple-gguf",
            "--draft-model",
            "--control-vector-scaled",
            "--dump-logits",
            "--mtp-draft-vocab",
            "--vision",
        ] {
            assert_eq!(flag_arity(flag), None, "{flag}");
        }
    }

    #[test]
    fn the_launch_needs_its_bindings() {
        let workspace = tempfile::tempdir().unwrap();
        let refused = launch(
            Path::new("/nonexistent"),
            Path::new("/nonexistent/python3.12"),
            workspace.path(),
            &["--max-context".into(), "4096".into()],
            "model",
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap_err();
        assert_eq!(refused.code, "strata_launch_binding");
    }
}
