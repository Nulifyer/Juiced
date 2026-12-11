mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use support::{
    PREFIXES, Server,
    huggingface::{Hub, HubFile},
};

const CARD: &str = "# Fixture\n\n```bash\nllama-server -hf fixture/Card-GGUF:Q4_K_M --jinja -ngl 99 --temp 0.6 --top-k 20 --port 8080\n```\n";

async fn get(server: &Server, path: &str) -> (StatusCode, Value) {
    server
        .json(Method::GET, path, None, server.admin_key())
        .await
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
