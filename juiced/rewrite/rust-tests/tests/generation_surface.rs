mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use support::{CLIENT_KEY, Server};

/// Points model `index` at the fixture worker as one generation engine.
fn worker(
    config: &mut Value,
    index: usize,
    id: &str,
    provider: &str,
    operation: &str,
    args: Value,
) {
    let model = &mut config["models"][index];
    let events = model["args"][5].clone();
    model["id"] = json!(id);
    model["provider"] = json!(provider);
    model["operations"] = json!([operation]);
    model["max_inflight"] = json!(1);
    let mut args = args;
    args.as_array_mut()
        .unwrap()
        .extend([json!("--events"), events]);
    model["args"] = args;
}

async fn server(provider: &str, operation: &str, args: Value) -> Server {
    Server::configured(true, |config| {
        worker(config, 0, "fixture.one", provider, operation, args)
    })
    .await
}

/// The real engine starts from a script that becomes the Python beside it.
fn thenoise_launcher(model: &mut Value) {
    use std::os::unix::fs::PermissionsExt as _;
    let weights = std::path::Path::new(model["model_file"].as_str().unwrap());
    let engine = weights.parent().unwrap().join("thenoise");
    std::fs::create_dir(&engine).unwrap();
    std::fs::copy(model["command"].as_str().unwrap(), engine.join("python3")).unwrap();
    let launcher = engine.join("juiced-test-worker");
    std::fs::write(&launcher, "#!/bin/sh\nexec \"${0%/*}/python3\" \"$@\"\n").unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();
    model["command"] = json!(launcher);
}

async fn post(server: &Server, path: &str, body: Value) -> (StatusCode, String, Vec<u8>) {
    let response = server
        .client
        .post(format!("{}{path}", server.base))
        .bearer_auth(CLIENT_KEY)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (
        status,
        content_type,
        response.bytes().await.unwrap().to_vec(),
    )
}

/// The fixture's WAV data chunk carries the JSON body the worker received.
fn echoed(wav: &[u8]) -> Value {
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    serde_json::from_slice(&wav[44..]).unwrap()
}

fn error(body: &[u8]) -> Value {
    serde_json::from_slice::<Value>(body).unwrap()["error"].clone()
}

fn png() -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR")
}

#[tokio::test]
async fn acestep_runs_the_instrumental_and_vocal_job_pipelines() {
    let server = server(
        "acestep",
        "audio/generations",
        json!(["--models", "{model}", "--port", "{port}", "--keep-loaded"]),
    )
    .await;
    let (status, content_type, body) = post(
        &server,
        "/v1/audio/generations",
        json!({"model": "fixture.one", "prompt": "lofi beat", "duration": 12, "seed": 9, "steps": 8}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(content_type, "audio/wav");
    assert_eq!(
        echoed(&body),
        json!({"caption": "lofi beat", "synth_model": "", "output_format": "wav24", "duration": 12.0, "seed": 9, "inference_steps": 8, "lyrics": "[Instrumental]"})
    );
    let (status, _, body) = post(
        &server,
        "/api/v1/audio/generations",
        json!({"model": "fixture.one", "prompt": "folk", "lyrics": "[verse]\nla la", "vocal_language": "fr"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let synth = echoed(&body);
    assert_eq!(
        synth["audio_codes"], "1,2,3",
        "the LM job's plan feeds synth"
    );
    assert_eq!(synth["lm_mode"], "generate");
    assert_eq!(synth["vocal_language"], "fr");
    let (status, _, body) = post(
        &server,
        "/v1/audio/generations",
        json!({"model": "fixture.one", "prompt": "fail"}),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        error(&body)["message"],
        "synth job ended with status 'failed'"
    );
}

#[tokio::test]
async fn sound_effect_workers_receive_their_native_fields_and_a_private_tmpdir() {
    let server = server(
        "thinksound",
        "audio/generations",
        json!(["--dir", "{model}", "--port", "{port}"]),
    )
    .await;
    let (status, _, body) = post(
        &server,
        "/v0/audio/generations",
        json!({"model": "fixture.one", "prompt": "glass", "duration": 4, "cfg": 5, "seed": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let received = echoed(&body);
    assert_eq!(received["path"], "/generate");
    assert_eq!(received["caption"], "glass");
    assert_eq!(received["description"], "glass");
    assert_eq!(received["duration"], 4.0);
    assert_eq!(received["cfg"], 5.0);
    assert!(
        received["tmpdir"]
            .as_str()
            .is_some_and(|tmpdir| tmpdir.contains("juiced-generation-") && tmpdir.ends_with("/tmp")),
        "{received}"
    );

    let moss = self::server(
        "openmoss",
        "audio/generations",
        json!(["--model", "{model}", "--port", "{port}", "--no-webui"]),
    )
    .await;
    let (status, _, body) = post(
        &moss,
        "/v1/audio/generations",
        json!({"model": "fixture.one", "prompt": "door creak", "seconds": 3, "cfg_scale": 2, "negative_prompt": "music"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let received = echoed(&body);
    assert_eq!(received["path"], "/sfx");
    assert_eq!(received["seconds"], 3.0);
    assert_eq!(received["cfg_scale"], 2.0);
    assert_eq!(received["negative_prompt"], "music");
    assert_eq!(received["response_format"], "wav");
}

#[tokio::test]
async fn audio_generation_rejects_invalid_requests_before_loading() {
    let server = Server::configured(true, |config| {
        worker(
            config,
            0,
            "fixture.one",
            "thinksound",
            "audio/generations",
            json!(["--dir", "{model}", "--port", "{port}"]),
        )
    })
    .await;
    for (body, status, code) in [
        (
            json!({"prompt": "x"}),
            StatusCode::BAD_REQUEST,
            "invalid_generation_request",
        ),
        (
            json!({"model": "fixture.one"}),
            StatusCode::BAD_REQUEST,
            "invalid_generation_request",
        ),
        (
            json!({"model": "fixture.one", "prompt": "x", "response_format": "mp3"}),
            StatusCode::BAD_REQUEST,
            "invalid_generation_request",
        ),
        (
            json!({"model": "fixture.two", "prompt": "x"}),
            StatusCode::BAD_REQUEST,
            "model_not_applicable",
        ),
        (
            json!({"model": "missing", "prompt": "x"}),
            StatusCode::NOT_FOUND,
            "unknown_model",
        ),
    ] {
        let (actual, _, reply) = post(&server, "/v1/audio/generations", body).await;
        assert_eq!(actual, status, "{}", String::from_utf8_lossy(&reply));
        assert_eq!(error(&reply)["code"], code);
    }
    let (status, _) = server
        .json(Method::GET, "/v1/audio/generations", None, Some(CLIENT_KEY))
        .await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    let health = server
        .json(Method::GET, "/v1/health", None, Some(CLIENT_KEY))
        .await
        .1;
    assert!(
        health["all_models_loaded"]
            .as_array()
            .unwrap()
            .iter()
            .all(|model| model["model_name"] != "fixture.one"),
        "{health}"
    );
}

#[tokio::test]
async fn trellis_receives_the_decoded_image_and_returns_glb() {
    let server = server(
        "trellis",
        "3d/generations",
        json!(["--models", "{model}", "--port", "{port}", "--res", "512"]),
    )
    .await;
    let (status, content_type, body) = post(
        &server,
        "/v1/3d/generations",
        json!({"model": "fixture.one", "image": format!("data:image/png;base64,{}", png()), "resolution": 1024, "bg_removal": "birefnet", "uv": "box", "seed": 4}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(content_type, "model/gltf-binary");
    assert_eq!(&body[..4], b"glTF");
    let length = u32::from_le_bytes(body[12..16].try_into().unwrap()) as usize;
    let chunk: Value = serde_json::from_slice(&body[20..20 + length]).unwrap();
    let fields = &chunk["fixture"];
    assert_eq!(
        fields["image"],
        json!({"file": "input.png", "content_type": "image/png", "bytes": 16})
    );
    assert_eq!(fields["resolution"], "1024");
    assert_eq!(fields["bg_removal"], "birefnet");
    assert_eq!(fields["uv"], "box");
    assert_eq!(fields["seed"], "4");
    assert!(
        fields["tmpdir"]
            .as_str()
            .is_some_and(|tmpdir| tmpdir.contains("juiced-generation-"))
    );
    for (body, message) in [
        (
            json!({"model": "fixture.one", "image": png(), "resolution": 2048}),
            "'resolution' must be 512, 1024, or 1536",
        ),
        (
            json!({"model": "fixture.one", "image": "AAAAAAAAAAAAAAAA"}),
            "'image' is not a supported format (expected PNG, JPEG, BMP, or GIF)",
        ),
    ] {
        let (status, _, reply) = post(&server, "/v1/3d/generations", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error(&reply)["message"], message);
    }
    let (status, _, reply) = post(
        &server,
        "/v1/audio/generations",
        json!({"model": "fixture.one", "prompt": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error(&reply)["code"], "model_not_applicable");
}

#[tokio::test]
async fn openmoss_speech_and_thenoise_images_use_their_native_routes() {
    let server = Server::configured(true, |config| {
        worker(
            config,
            0,
            "fixture.one",
            "openmoss",
            "audio/speech",
            json!(["--model", "{model}", "--port", "{port}", "--no-webui"]),
        );
        worker(
            config,
            1,
            "fixture.two",
            "thenoise",
            "images/generations",
            json!(["serve", "--dit", "{model}", "--port", "{port}"]),
        );
        thenoise_launcher(&mut config["models"][1]);
    })
    .await;
    let (status, content_type, body) = post(
        &server,
        "/v1/audio/speech",
        json!({"model": "fixture.one", "input": "hello", "voice": "A calm narrator with a deep voice", "instructions": "slowly"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(content_type, "audio/wav");
    let received = echoed(&body);
    assert_eq!(received["voice"], "A calm narrator with a deep voice");
    assert_eq!(received["instruction"], "slowly");
    assert_eq!(received["response_format"], "wav");
    let (status, saved) = server
        .post(
            "models/fixture.one/request-defaults",
            json!({"voices": {"Narrator": "A calm older narrator"}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    for (voice, sent) in [
        (json!("narrator"), json!("A calm older narrator")),
        (json!("A cheerful host"), json!("A cheerful host")),
        (json!("default"), Value::Null),
    ] {
        let (_, _, body) = post(
            &server,
            "/v1/audio/speech",
            json!({"model": "fixture.one", "input": "hello", "voice": voice}),
        )
        .await;
        assert_eq!(echoed(&body)["voice"], sent, "{voice}");
    }
    let (status, _, body) = post(
        &server,
        "/v1/audio/speech",
        json!({"model": "fixture.one", "input": "hello", "response_format": "mp3"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error(&body)["code"], "unsupported_parameter");

    let (status, content_type, body) = post(
        &server,
        "/v1/images/generations",
        json!({"model": "fixture.two", "prompt": "a lighthouse", "size": "768x512", "steps": 8, "seed": 3}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert_eq!(content_type, "application/json");
    let reply: Value = serde_json::from_slice(&body).unwrap();
    use base64::Engine as _;
    let png = base64::engine::general_purpose::STANDARD
        .decode(reply["data"][0]["b64_json"].as_str().unwrap())
        .unwrap();
    let received: Value = serde_json::from_slice(&png[8..]).unwrap();
    assert_eq!(
        received,
        json!({"prompt": "a lighthouse", "output_format": "png", "width": 768, "height": 512, "steps": 8, "seed": 3})
    );
}

async fn video(server: &Server, method: Method, path: &str) -> (StatusCode, Value) {
    server
        .json(method, &format!("/v1/videos{path}"), None, Some(CLIENT_KEY))
        .await
}

async fn submit_video(server: &Server, body: Value) -> String {
    let (status, _, reply) = post(server, "/v1/videos", body).await;
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["object"], "video");
    reply["id"].as_str().unwrap().to_owned()
}

async fn video_reaches(server: &Server, id: &str, wanted: &str) -> Value {
    for _ in 0..200 {
        let (status, job) = video(server, Method::GET, &format!("/{id}")).await;
        assert_eq!(status, StatusCode::OK, "{job}");
        if job["status"] == wanted {
            return job;
        }
        assert!(
            ["queued", "in_progress"].contains(&job["status"].as_str().unwrap()),
            "{job}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the video never became {wanted}");
}

async fn clip(server: &Server, id: &str) -> Value {
    let response = server
        .client
        .get(format!("{}/v1/videos/{id}/content", server.base))
        .bearer_auth(CLIENT_KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "video/webm");
    let clip = response.bytes().await.unwrap();
    serde_json::from_slice(&clip[4..]).unwrap()
}

#[tokio::test]
async fn videos_run_as_jobs_on_both_engines() {
    let server = Server::configured(true, |config| {
        worker(
            config,
            0,
            "fixture.one",
            "stable-diffusion-cpp",
            "videos",
            json!(["--diffusion-model", "{model}", "--listen-port", "{port}"]),
        );
        worker(
            config,
            1,
            "fixture.two",
            "thenoise",
            "videos",
            json!(["serve", "--dit", "{model}", "--port", "{port}"]),
        );
        thenoise_launcher(&mut config["models"][1]);
    })
    .await;
    let native = submit_video(
        &server,
        json!({"model": "fixture.one", "prompt": "a fox", "size": "832x480", "seconds": "2"}),
    )
    .await;
    let noise = submit_video(
        &server,
        json!({"model": "fixture.two", "prompt": "a fox", "video_frames": 49}),
    )
    .await;
    let (native_job, noise_job) = tokio::join!(
        video_reaches(&server, &native, "completed"),
        video_reaches(&server, &noise, "completed")
    );
    assert_eq!(native_job["progress"], 100);
    assert_eq!(native_job["size"], "832x480");
    assert_eq!(native_job["seconds"], "2.06");
    assert_eq!(noise_job["size"], "704x480");
    assert_eq!(noise_job["frame_count"], 49);
    assert_eq!(
        clip(&server, &native).await,
        json!({"prompt": "a fox", "video_frames": 32, "fps": 16, "seed": -1, "width": 832, "height": 480})
    );
    assert_eq!(
        clip(&server, &noise).await,
        json!({"prompt": "a fox", "output_format": "webm", "frames": 49})
    );

    let (_, list) = video(&server, Method::GET, "").await;
    assert_eq!(list["data"].as_array().unwrap().len(), 2);
    assert_eq!(list["first_id"], json!(noise), "newest first");
    let (status, _) = video(&server, Method::DELETE, &format!("/{native}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, missing) = video(&server, Method::GET, &format!("/{native}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["error"]["code"], "video_not_found");
}

#[tokio::test]
async fn a_video_can_fail_be_refused_or_be_canceled() {
    let server = server(
        "stable-diffusion-cpp",
        "videos",
        json!(["--diffusion-model", "{model}", "--listen-port", "{port}"]),
    )
    .await;
    for (prompt, message) in [
        ("fail", "The engine couldn't make this video: out of memory"),
        (
            "refuse",
            "The engine refused this video: width is too large",
        ),
    ] {
        let id = submit_video(&server, json!({"model": "fixture.one", "prompt": prompt})).await;
        let job = video_reaches(&server, &id, "failed").await;
        assert_eq!(job["error"]["message"], message);
        let (status, reply) = video(&server, Method::GET, &format!("/{id}/content")).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(reply["error"]["code"], "video_not_ready");
    }
    let running = submit_video(&server, json!({"model": "fixture.one", "prompt": "wait"})).await;
    video_reaches(&server, &running, "in_progress").await;
    let waiting = submit_video(&server, json!({"model": "fixture.one", "prompt": "a fox"})).await;
    let behind = submit_video(&server, json!({"model": "fixture.one", "prompt": "a fox"})).await;
    for id in [&waiting, &running] {
        let (status, _) = video(&server, Method::POST, &format!("/{id}/cancel")).await;
        assert_eq!(status, StatusCode::OK);
        video_reaches(&server, id, "canceled").await;
    }
    video_reaches(&server, &behind, "completed").await;

    for (body, status, code) in [
        (
            json!({"model": "fixture.two", "prompt": "x"}),
            StatusCode::BAD_REQUEST,
            "model_not_applicable",
        ),
        (
            json!({"model": "missing", "prompt": "x"}),
            StatusCode::NOT_FOUND,
            "unknown_model",
        ),
        (
            json!({"model": "fixture.one", "prompt": "x", "output_format": "mp4"}),
            StatusCode::BAD_REQUEST,
            "invalid_generation_request",
        ),
    ] {
        let (actual, _, reply) = post(&server, "/v1/videos", body).await;
        assert_eq!(actual, status);
        assert_eq!(error(&reply)["code"], code);
    }
    let (status, _) = server.json(Method::GET, "/v1/videos", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
