mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use support::{
    PREFIXES, Server,
    artifacts::Source,
    gguf::{Entry, build},
};

async fn acquire(server: &Server, source: &Source) -> String {
    let generation = server.get("juiced/artifacts").await["generation"].clone();
    let (status, job) = server
        .post(
            "juiced/artifacts/pull",
            json!({"expected_generation":generation,"download":source.download()}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{job}");
    let path = format!("juiced/artifacts/jobs/{}", job["id"].as_str().unwrap());
    server
        .wait_for(async || {
            let job = server.get(&path).await;
            job["state"] == "complete" && job["writer_active"] == false
        })
        .await;
    server.get(&path).await["artifact"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn adapter(architecture: &'static str) -> Vec<u8> {
    build(&[
        ("general.type", Entry::Text("adapter")),
        ("general.architecture", Entry::Text(architecture)),
        ("adapter.type", Entry::Text("lora")),
    ])
}

async fn companions(server: &Server) -> Value {
    server.get("models/adapter-model/options").await["companions"].clone()
}

#[tokio::test]
async fn an_adapter_of_the_models_architecture_attaches_rescales_and_detaches() {
    let server = Server::configured(true, |config| {
        config["artifact_source_policy"] = json!("allow-loopback-http");
        config["resident_budget_bytes"] = json!(4096);
    })
    .await;
    let model = Source::with_bytes(support::metadata_gguf(4096)).await;
    let wrong = Source::with_bytes(adapter("qwen3")).await;
    let right = Source::with_bytes(adapter("llama")).await;
    let model_artifact = acquire(&server, &model).await;
    let wrong_artifact = acquire(&server, &wrong).await;
    let right_artifact = acquire(&server, &right).await;
    let registration = json!({"id":"adapter-model","artifact":model_artifact,"model_file":server.config["models"][0]["model_file"],
        "provider":"llama-cpp","command":server.config["models"][0]["command"],
        "args":["--port","{port}","--model","{model}","--ctx-size","256","--parallel","1","--n-gpu-layers","0"],
        "resident_bytes":16,"max_inflight":1,"operations":["completions"],"policy":"disabled","revision":0});
    let (status, registered) = server.post("models/register", registration).await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    assert_eq!(companions(&server).await["adapter"], Value::Null);

    for prefix in PREFIXES {
        let (status, error) = server
            .json(
                Method::POST,
                &format!("{prefix}/models/adapter-model/adapter"),
                Some(json!({"artifact": wrong_artifact})),
                server.admin_key(),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{prefix} {error}");
        assert_eq!(error["error"]["code"], "adapter_architecture_mismatch");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("qwen3"),
            "{error}"
        );
    }
    let (status, error) = server
        .post(
            "models/adapter-model/adapter",
            json!({"artifact": model_artifact}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["error"]["code"], "adapter_invalid");

    let (status, attached) = server
        .post(
            "models/adapter-model/adapter",
            json!({"artifact": right_artifact, "scale": 0.5}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{attached}");
    let view = companions(&server).await;
    assert_eq!(view["adapter"]["bytes"], right.bytes.len(), "{view}");
    assert_eq!(view["adapter"]["scale"], 0.5);
    let (status, launch) = server
        .json(
            Method::GET,
            "/v1/models/adapter-model/launch",
            None,
            server.admin_key(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{launch}");
    let row = launch["arguments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["flag"] == "--lora-scaled")
        .unwrap_or_else(|| panic!("{launch}"));
    assert_eq!(row["source"], "operator", "{row}");
    assert!(row["value"].as_str().unwrap().ends_with(":0.5"), "{row}");
    assert!(
        row["reason"].as_str().unwrap().contains("attached"),
        "{row}"
    );

    let (status, error) = server
        .post("models/adapter-model/adapter", json!({"scale": 9.0}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "invalid_adapter_scale");
    let (status, rescaled) = server
        .post("models/adapter-model/adapter", json!({"scale": 1.5}))
        .await;
    assert_eq!(status, StatusCode::OK, "{rescaled}");
    assert_eq!(companions(&server).await["adapter"]["scale"], 1.5);

    for (index, prefix) in PREFIXES.iter().enumerate() {
        let (status, detached) = server
            .json(
                Method::DELETE,
                &format!("{prefix}/models/adapter-model/adapter"),
                None,
                server.admin_key(),
            )
            .await;
        if index == 0 {
            assert_eq!(status, StatusCode::OK, "{prefix} {detached}");
            assert_eq!(companions(&server).await["adapter"], Value::Null);
        } else {
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{prefix} {detached}"
            );
            assert_eq!(detached["error"]["code"], "adapter_not_attached");
        }
    }
}
