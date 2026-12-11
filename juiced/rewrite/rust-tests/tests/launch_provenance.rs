mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::{
    PREFIXES, Server, gguf,
    huggingface::{Hub, HubFile},
};

const CARD: &str = "# Fixture\n\n```bash\nllama-server -hf fixture/Card-GGUF:Q4_K_M --jinja -ngl 99 --temp 0.6 --top-k 20 --port 8080\n```\n";

async fn get(server: &Server, path: &str) -> (StatusCode, Value) {
    server
        .json(Method::GET, path, None, server.admin_key())
        .await
}

fn row<'a>(launch: &'a Value, flag: &str) -> &'a Value {
    launch["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["flag"] == flag)
        .unwrap_or_else(|| panic!("{flag} missing from {launch}"))
}

#[tokio::test]
async fn the_launch_command_names_a_source_and_reason_for_every_argument_under_all_prefixes() {
    let mut server = Server::prepare(true, |config| {
        let model = &mut config["models"][0];
        model["provider"] = json!("llama-cpp");
        model["model_file"] = json!("model.gguf");
        model["args"]
            .as_array_mut()
            .unwrap()
            .extend(["--ctx-size", "8192", "--temp", "0.6"].map(|argument| json!(argument)));
    });
    std::fs::write(server.directory.path().join("model.gguf"), gguf::dense()).unwrap();
    server.start().await;
    for prefix in PREFIXES {
        let (status, launch) = get(&server, &format!("{prefix}/models/fixture.one/launch")).await;
        assert_eq!(status, StatusCode::OK, "{launch}");
        assert_eq!(launch["schema_version"], 1);
        assert_eq!(launch["source"], "planned");
        assert_eq!(launch["placement"]["status"], "not_applicable");
        assert_eq!(launch["card"], Value::Null);
        for argument in launch["arguments"].as_array().unwrap() {
            assert!(argument["source"].is_string(), "{argument}");
            assert!(
                !argument["reason"].as_str().unwrap().is_empty(),
                "{argument}"
            );
        }
        assert_eq!(row(&launch, "--port")["value"], "(private port)");
        assert_eq!(row(&launch, "--port")["source"], "engine");
        assert_eq!(row(&launch, "--model")["value"], "model.gguf");
        let context = row(&launch, "--ctx-size");
        assert_eq!(context["value"], "8192");
        assert_eq!(context["source"], "operator");
        assert_eq!(context["overridden"][0]["source"], "header");
        assert_eq!(context["overridden"][0]["value"], "131072");
        assert_eq!(row(&launch, "--temp")["source"], "operator");
    }
    let (status, missing) = get(&server, "/v1/models/fixture.absent/launch").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    let (status, _) = server
        .json(
            Method::GET,
            "/v1/models/fixture.one/launch",
            None,
            server.read_key(),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_model_card_route_keeps_only_local_engine_flags_from_the_readme() {
    let hub = Hub::with_repos(BTreeMap::from([
        (
            "fixture/Card-GGUF".to_owned(),
            vec![HubFile {
                path: "README.md".to_owned(),
                bytes: CARD.as_bytes().to_vec(),
            }],
        ),
        ("fixture/Bare-GGUF".to_owned(), Vec::new()),
    ]))
    .await;
    let mut server = Server::prepare(true, |config| {
        config["artifact_source_policy"] = json!("allow-loopback-http");
    });
    server.set_environment("JUICED_HUGGINGFACE_URL", &hub.base);
    server.start().await;
    for prefix in PREFIXES {
        let (status, card) = get(
            &server,
            &format!("{prefix}/juiced/library/card?repo=fixture/Card-GGUF"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{card}");
        assert_eq!(card["status"], "ok", "{card}");
        let command = &card["commands"][0];
        assert_eq!(command["tool"], "llama-server");
        let flags: Vec<(&str, Option<&str>)> = command["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|flag| (flag["flag"].as_str().unwrap(), flag["value"].as_str()))
            .collect();
        assert_eq!(
            flags,
            [
                ("--jinja", None),
                ("-ngl", Some("99")),
                ("--temp", Some("0.6")),
                ("--top-k", Some("20")),
            ]
        );
    }
    let readme_reads = hub
        .observed()
        .iter()
        .filter(|seen| seen.path.ends_with("/README.md"))
        .count();
    assert_eq!(readme_reads, 1);
    let (status, bare) = get(&server, "/v1/juiced/library/card?repo=fixture/Bare-GGUF").await;
    assert_eq!(status, StatusCode::OK, "{bare}");
    assert_eq!(bare["status"], "none");
    let (status, invalid) = get(&server, "/v1/juiced/library/card?repo=..%2Fescape").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
}
