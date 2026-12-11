#![cfg(target_os = "linux")]

mod support;

use reqwest::StatusCode;
use serde_json::{Value, json};
use support::Server;

const MODEL: &str = "fixture.one";

async fn llama_server() -> Server {
    Server::configured(true, |config| {
        let model = &mut config["models"][0];
        model["provider"] = json!("llama-cpp");
        model["max_inflight"] = json!(2);
        model["options"] = json!({"parallel_slots": 2, "context_tokens": 512});
        model["args"]
            .as_array_mut()
            .unwrap()
            .extend([json!("--emulate-prompt-cache"), json!("--finite-stream")]);
    })
    .await
}

fn messages() -> Value {
    json!([
        {"role":"system","content":"Gardener who answers briefly. ".repeat(20)},
        {"role":"user","content":"When should tomatoes go out?"}
    ])
}

async fn post(server: &Server, body: Value) -> reqwest::Response {
    let mut request = server
        .client
        .post(format!("{}/v1/chat/completions", server.base))
        .json(&body);
    if let Some(key) = server.read_key() {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response
}

async fn last_record(server: &Server) -> Value {
    server.get("juiced/requests").await["data"][0].clone()
}

#[tokio::test]
async fn chat_replies_and_request_history_carry_the_slot_and_prompt_numbers() {
    let server = llama_server().await;
    let first: Value = post(
        &server,
        json!({"model":MODEL,"messages":messages(),"stream":false}),
    )
    .await
    .json()
    .await
    .unwrap();
    let context = &first["juiced_context"];
    let capacity = context["capacity_tokens"].as_u64().expect("slot capacity");
    assert!(capacity > 0, "{first}");
    assert_eq!(context["prompt_tokens"], first["usage"]["prompt_tokens"]);
    assert_eq!(context["evaluated_tokens"], first["timings"]["prompt_n"]);
    assert_eq!(context["cached_tokens"], first["timings"]["cache_n"]);
    assert_eq!(
        context["generated_tokens"],
        first["usage"]["completion_tokens"]
    );
    let record = last_record(&server).await;
    assert_eq!(record["context_tokens"], capacity, "{record}");
    assert_eq!(record["input_tokens"], context["prompt_tokens"]);

    let streamed = post(
        &server,
        json!({"model":MODEL,"messages":messages(),"stream":true}),
    )
    .await
    .text()
    .await
    .unwrap();
    let chunks: Vec<Value> = streamed
        .split("\n\n")
        .filter_map(|event| event.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str(data).unwrap())
        .collect();
    let (last, earlier) = chunks.split_last().unwrap();
    assert!(
        earlier
            .iter()
            .all(|chunk| chunk.get("juiced_context").is_none())
    );
    let context = &last["juiced_context"];
    assert_eq!(context["capacity_tokens"], capacity, "{streamed}");
    assert!(
        context["cached_tokens"].as_u64().unwrap() > 0,
        "the second turn reuses the shared prompt: {streamed}"
    );
    assert_eq!(context["evaluated_tokens"], last["timings"]["prompt_n"]);
    assert!(streamed.ends_with("data: [DONE]\n\n"));
    let record = last_record(&server).await;
    assert_eq!(record["context_tokens"], capacity);
    assert_eq!(record["cached_tokens"], context["cached_tokens"]);
}
