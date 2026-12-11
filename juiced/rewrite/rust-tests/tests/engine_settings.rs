mod support;

use reqwest::StatusCode;
use serde_json::{Value, json};
use support::Server;

async fn vllm_server() -> Server {
    let mut server = Server::prepare(true, |config| {
        let model = &mut config["models"][0];
        model["provider"] = json!("vllm");
        let events = model["args"][5].clone();
        model["args"] = json!([
            "--port",
            "{port}",
            "--model",
            "{model}",
            "--events",
            events,
            "--max-model-len",
            "4096",
            "--kv-cache-memory-bytes",
            "1073741824",
            "--max-num-seqs",
            "2"
        ]);
        model["max_inflight"] = json!(2);
        model["resident_bytes"] = json!(1610612736u64);
        config["resident_budget_bytes"] = json!(8589934592u64);
    });
    server.start().await;
    server
}

#[tokio::test]
async fn vllm_kv_cache_prefix_caching_and_sampling_save_as_engine_arguments() {
    let server = vllm_server().await;
    let view = server.get("models/fixture.one/options").await;
    let settings = &view["engine_settings"];
    assert_eq!(settings["values"]["context_tokens"], 4096, "{view}");
    assert_eq!(settings["values"]["kv_cache_bytes"], 1073741824u64);
    assert_eq!(settings["values"]["prefix_caching"], Value::Null);
    let groups: Vec<&str> = settings["schema"]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        groups,
        [
            "context",
            "kv_cache",
            "prompt_cache",
            "batching",
            "execution",
            "sampling"
        ]
    );
    let revision = view["revision"].as_u64().unwrap();
    let reserved = view["reservation_bytes"].as_u64().unwrap();
    for (body, status, code) in [
        (
            json!({"expected_revision":revision,"engine_settings":{"kv_cache_type":"q4_0"}}),
            StatusCode::BAD_REQUEST,
            "invalid_engine_settings",
        ),
        (
            json!({"expected_revision":revision,"engine_settings":{},"options":{}}),
            StatusCode::BAD_REQUEST,
            "options_body",
        ),
        (
            json!({"expected_revision":revision + 3,"engine_settings":{"prefix_caching":true}}),
            StatusCode::CONFLICT,
            "revision_conflict",
        ),
    ] {
        let (actual, error) = server.post("models/fixture.one/options", body).await;
        assert_eq!(
            (actual, error["error"]["code"].as_str()),
            (status, Some(code)),
            "{error}"
        );
    }
    let (status, saved) = server
        .post(
            "models/fixture.one/options",
            json!({"expected_revision":revision,"engine_settings":{
                "kv_cache_bytes": 2147483648u64, "kv_cache_type": "fp8", "prefix_caching": true,
                "parallel_slots": 3, "temperature": 0.7}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let view = server.get("models/fixture.one/options").await;
    let values = &view["engine_settings"]["values"];
    assert_eq!(values["kv_cache_type"], "fp8");
    assert_eq!(values["prefix_caching"], true);
    assert_eq!(values["temperature"], 0.7);
    assert_eq!(
        view["reservation_bytes"].as_u64().unwrap(),
        reserved + 1073741824
    );
    assert_eq!(view["physical_slots"], 3);

    let mut chat = Server::prepare(true, |config| {
        config["models"][0]["provider"] = json!("llama-cpp");
    });
    chat.start().await;
    let llama = chat.get("models/fixture.one/options").await;
    let groups = &llama["engine_settings"]["schema"]["groups"];
    assert_eq!(
        groups,
        &json!([{"id":"prompt_cache","label":"Prompt caching"}]),
        "{llama}"
    );
    let (status, saved) = chat
        .post(
            "models/fixture.one/options",
            json!({"expected_revision":llama["revision"],"engine_settings":{"cache_reuse":256,"cache_ram_mib":0}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let llama = chat.get("models/fixture.one/options").await;
    assert_eq!(llama["engine_settings"]["values"]["cache_reuse"], 256);
    assert_eq!(llama["engine_settings"]["values"]["cache_ram_mib"], 0);
    let extras = llama["extra_args"].as_array().unwrap();
    assert!(
        !extras
            .iter()
            .any(|arg| arg == "--cache-reuse" || arg == "--cache-ram"),
        "{extras:?}"
    );
    let (status, error) = chat
        .post(
            "models/fixture.one/options",
            json!({"expected_revision":llama["revision"],"extra_args":["--cache-reuse","64"]}),
        )
        .await;
    assert_eq!(
        (status, error["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("extra_argument_typed"))
    );
    let (status, saved) = chat
        .post(
            "models/fixture.one/options",
            json!({"expected_revision":llama["revision"],"extra_args":["--jinja"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let llama = chat.get("models/fixture.one/options").await;
    assert_eq!(
        llama["engine_settings"]["values"]["cache_reuse"], 256,
        "extra arguments keep engine settings"
    );
}

#[tokio::test]
async fn mistralrs_paged_kv_cache_and_prefix_cache_save_as_engine_arguments() {
    let mut server = Server::prepare(true, |config| {
        let model = &mut config["models"][0];
        model["provider"] = json!("mistralrs");
        let events = model["args"][5].clone();
        model["args"] = json!([
            "serve",
            "--quantized-file",
            "{model}",
            "--port",
            "{port}",
            "--events",
            events,
            "--max-model-len",
            "8192",
            "--max-seqs",
            "1"
        ]);
    });
    server.start().await;
    let view = server.get("models/fixture.one/options").await;
    let settings = &view["engine_settings"];
    assert_eq!(settings["values"]["context_tokens"], 8192, "{view}");
    assert_eq!(settings["values"]["kv_cache_bytes"], Value::Null);
    let (status, saved) = server
        .post(
            "models/fixture.one/options",
            json!({"expected_revision":view["revision"],"engine_settings":{
                "paged_attention": "on", "kv_cache_bytes": 2147483648u64, "kv_cache_type": "f8e4m3",
                "prefix_cache_count": 4, "parallel_slots": 2}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let view = server.get("models/fixture.one/options").await;
    let values = &view["engine_settings"]["values"];
    assert_eq!(values["kv_cache_bytes"], 2147483648u64);
    assert_eq!(values["paged_attention"], "on");
    assert_eq!(values["prefix_cache_count"], 4);
    assert_eq!(view["physical_slots"], 2);
}
