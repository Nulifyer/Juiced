mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use support::{
    PREFIXES, Server,
    huggingface::{Hub, REVISION},
};

const REPO: &str = "fixture/Process-GGUF";

/// A Hugging Face cache snapshot whose file links to `blobs/<digest>`, as native left them.
fn cached(root: &Path, file: &str, digest: &str) -> PathBuf {
    let repo = root.join("hub/models--fixture--Process-GGUF");
    let blob = repo.join("blobs").join(digest);
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, b"cached weights").unwrap();
    let snapshot = repo.join("snapshots").join(REVISION);
    std::fs::create_dir_all(&snapshot).unwrap();
    let path = snapshot.join(file);
    std::os::unix::fs::symlink(format!("../../blobs/{digest}"), &path).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn check_updates_compares_cached_digests_with_the_hub_and_marks_the_model_list() {
    let hub = Hub::start().await;
    let cache = tempfile::tempdir().unwrap();
    let current = cached(
        cache.path(),
        "Process-Q4_K_M.gguf",
        &hub.file(REPO, "Process-Q4_K_M.gguf").sha256(),
    );
    let stale = cached(cache.path(), "Process-Q8_0.gguf", &"0".repeat(64));
    let gone = cached(cache.path(), "Process-Removed.gguf", &"1".repeat(64));
    let mut server = Server::prepare(true, |config| {
        config["artifact_source_policy"] = json!("allow-loopback-http");
        let template = config["models"][0].clone();
        let mut models = vec![config["models"][1].clone()];
        for (id, file) in [("current", &current), ("stale", &stale), ("gone", &gone)] {
            let mut model = template.clone();
            model["id"] = json!(id);
            model["model_file"] = json!(file);
            model["args"][5] = json!(format!("{id}.events"));
            models.push(model);
        }
        config["models"] = Value::Array(models);
    });
    server.set_environment("JUICED_HUGGINGFACE_URL", &hub.base);
    server.start().await;
    let listed = |models: &Value, id: &str| {
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == id)
            .unwrap()["update_available"]
            .clone()
    };
    let before = server.get("models").await;
    assert_eq!(listed(&before, "stale"), false);
    for key in [None, server.read_key()] {
        let (status, _) = server
            .json(Method::POST, "/v1/models/check-updates", None, key)
            .await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{status}"
        );
    }
    for prefix in PREFIXES {
        let (status, reply) = server
            .json(
                Method::POST,
                &format!("{prefix}/models/check-updates"),
                None,
                server.admin_key(),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(reply["status"], "failed", "{reply}");
        assert_eq!(reply["updates_available"], 1);
        assert_eq!(reply["models"], json!(["stale"]));
        assert_eq!(reply["failed_models"], json!({"gone": "file_not_upstream"}));
        assert_eq!(reply["checked"], 3);
    }
    let after = server.get("models").await;
    assert_eq!(listed(&after, "stale"), true);
    assert_eq!(listed(&after, "current"), false);
    assert_eq!(listed(&after, "fixture.two"), false);
}

#[tokio::test]
async fn check_updates_refuses_while_the_hub_is_offline() {
    let server = Server::configured(true, |config| {
        config["artifact_source_policy"] = json!("offline");
    })
    .await;
    let (status, reply) = server
        .json(
            Method::POST,
            "/v1/models/check-updates",
            None,
            server.admin_key(),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    assert_eq!(reply["error"]["code"], "update_check_offline");
}

async fn settled_follow_up(server: &Server, pull: &str) -> Value {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let view = server.get(&format!("juiced/library/pulls/{pull}")).await;
        if view["then"]["state"] != "pending" {
            return view;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "follow-up did not settle: {view}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn update_downloads_new_upstream_files_and_moves_the_model_with_its_settings() {
    let hub = Hub::start().await;
    let file = "Process-Q4_K_M.gguf";
    let mut server = Server::prepare(true, |config| {
        config["artifact_source_policy"] = json!("allow-loopback-http");
    });
    server.set_environment("JUICED_HUGGINGFACE_URL", &hub.base);
    server.start().await;
    let (status, pulled) = server
        .post(
            "juiced/library/pull",
            json!({"repo": REPO, "file": file, "expected_generation": 0}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pulled}");
    let old = hub.file(REPO, file).sha256();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while server
        .get(&format!(
            "juiced/library/pulls/{}",
            pulled["pull"].as_str().unwrap()
        ))
        .await["state"]
        != "complete"
    {
        assert!(
            std::time::Instant::now() < deadline,
            "first pull did not finish"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let template = &server.config["models"][0];
    let registration = json!({"id":"updating","artifact":old,"model_file":template["model_file"],
        "provider":"llama-cpp","command":template["command"],
        "args":["--port","{port}","--model","{model}","--ctx-size","256","--parallel","1","--n-gpu-layers","0"],
        "resident_bytes":16,"max_inflight":1,"operations":["completions"],"policy":"disabled","revision":0});
    let (status, registered) = server.post("models/register", registration).await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    let revision = server.model("updating").await["revision"].as_u64().unwrap();

    let (status, refused) = server
        .post(
            "models/fixture.one/update",
            json!({"expected_revision": server.model("fixture.one").await["revision"]}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "update_unsupported");
    let (status, stale) = server
        .post(
            "models/updating/update",
            json!({"expected_revision": revision + 1}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "revision_conflict");
    for key in [None, server.read_key()] {
        let (status, _) = server
            .json(
                Method::POST,
                "/v1/models/updating/update",
                Some(json!({"expected_revision": revision})),
                key,
            )
            .await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{status}"
        );
    }

    let fresh: Vec<u8> = (0..24_500).map(|index| (index % 233) as u8 ^ 9).collect();
    let new = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&fresh));
    hub.replace(REPO, file, fresh);
    let (status, checked) = server.post("models/check-updates", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(checked["models"], json!(["updating"]));
    let (status, started) = server
        .post(
            "models/updating/update",
            json!({"expected_revision": revision}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["then"]["kind"], "update");
    assert_eq!(started["then"]["model"], "updating");
    let settled = settled_follow_up(&server, started["pull"].as_str().unwrap()).await;
    assert_eq!(settled["state"], "complete", "{settled}");
    assert_eq!(settled["then"]["state"], "done", "{settled}");
    let model = server.model("updating").await;
    assert_eq!(model["policy"], "disabled");
    assert!(model["revision"].as_u64().unwrap() > revision);
    let (status, rechecked) = server.post("models/check-updates", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{rechecked}");
    assert_eq!(rechecked["models"], json!([]), "{rechecked}");
    let artifacts = server.get("juiced/artifacts?limit=64").await;
    let references = |digest: &str| {
        artifacts["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|artifact| artifact["id"] == digest)
            .unwrap_or_else(|| panic!("{digest} missing from {artifacts}"))["references"]
            .clone()
    };
    assert_eq!(references(&new), json!(["model:updating"]));
    // Nothing else uses the replaced file, so it is deleted instead of becoming a second model.
    assert!(
        artifacts["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|artifact| artifact["id"] != old.as_str()),
        "{artifacts}"
    );
}

mod companions {
    use super::*;
    use std::collections::BTreeMap;
    use support::{
        artifacts::Source,
        gguf::{Entry, build},
        huggingface::HubFile,
    };

    const VISION: &str = "fixture/Vision-GGUF";
    const MAIN: &str = "Vision-Q4_K_M.gguf";
    const PART_ONE: &str = "Split-Q4_K_M-00001-of-00002.gguf";
    const PART_TWO: &str = "Split-Q4_K_M-00002-of-00002.gguf";
    const F16: &str = "mmproj-F16.gguf";
    const BF16: &str = "mmproj-BF16.gguf";
    const DRAFTER: &str = "dflash-Vision-Q8_0.gguf";

    fn padded(mut header: Vec<u8>, seed: u8, length: usize) -> Vec<u8> {
        header.extend((header.len()..length).map(|index| (index % 241) as u8 ^ seed));
        header
    }

    fn weights(seed: u8) -> Vec<u8> {
        padded(
            build(&[
                ("general.architecture", Entry::Text("llama")),
                ("general.type", Entry::Text("model")),
                ("llama.context_length", Entry::U32(4096)),
            ]),
            seed,
            20_000,
        )
    }

    fn part(seed: u8, number: u32) -> Vec<u8> {
        let mut entries = Vec::new();
        if number == 1 {
            entries.push(("general.architecture", Entry::Text("llama")));
            entries.push(("llama.context_length", Entry::U32(4096)));
        }
        entries.extend([
            ("split.no", Entry::U32(number - 1)),
            ("split.count", Entry::U32(2)),
        ]);
        padded(build(&entries), seed, 18_000)
    }

    fn projector(seed: u8) -> Vec<u8> {
        padded(
            build(&[
                ("general.architecture", Entry::Text("clip")),
                ("general.type", Entry::Text("mmproj")),
            ]),
            seed,
            6_000,
        )
    }

    fn drafter() -> Vec<u8> {
        padded(
            build(&[
                ("general.architecture", Entry::Text("dflash")),
                ("general.type", Entry::Text("model")),
            ]),
            21,
            5_000,
        )
    }

    async fn hub() -> Hub {
        let file = |path: &str, bytes| HubFile {
            path: path.to_owned(),
            bytes,
        };
        let hub = Hub::with_repos(BTreeMap::from([
            (
                VISION.to_owned(),
                vec![
                    file(MAIN, weights(11)),
                    file(PART_ONE, part(12, 1)),
                    file(PART_TWO, part(13, 2)),
                    file(F16, projector(14)),
                    file(BF16, projector(15)),
                    file(DRAFTER, drafter()),
                ],
            ),
            (
                "fixture/Other-GGUF".to_owned(),
                vec![file("Other-Q4_K_M.gguf", weights(16))],
            ),
        ]))
        .await;
        hub.set_published(VISION, BF16, false);
        hub
    }

    async fn server(hub: &Hub) -> Server {
        let mut server = Server::prepare(true, |config| {
            config["artifact_source_policy"] = json!("allow-loopback-http");
            config["resident_budget_bytes"] = json!(1 << 20);
        });
        server.set_environment("JUICED_HUGGINGFACE_URL", &hub.base);
        server.start().await;
        server
    }

    async fn generation(server: &Server) -> Value {
        server.get("juiced/artifacts").await["generation"].clone()
    }

    /// Downloads `files` of the fixture repository, without the projector a pull adds by
    /// default unless one is named, and returns the finished pull.
    async fn pulled(server: &Server, files: &[&str]) -> Value {
        let (status, pull) = server
            .post(
                "juiced/library/pull",
                json!({"repo": VISION, "files": files, "skip_projector": true,
                    "expected_generation": generation(server).await}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{pull}");
        let path = format!("juiced/library/pulls/{}", pull["pull"].as_str().unwrap());
        server
            .wait_for(async || server.get(&path).await["state"] == "complete")
            .await;
        server.get(&path).await
    }

    /// Registers the pulled files as `id` with the launch binding `extra`.
    async fn registered(server: &Server, id: &str, pull: &Value, extra: &[&str]) -> u64 {
        let template = &server.config["models"][0];
        let mut args = vec![
            "--port",
            "{port}",
            "--model",
            "{model}",
            "--ctx-size",
            "256",
            "--parallel",
            "1",
            "--n-gpu-layers",
            "0",
        ];
        args.extend(extra);
        let registration = json!({"id": id, "artifact": pull["files"][0]["sha256"],
            "artifact_set": pull["set"], "model_file": template["model_file"],
            "provider": "llama-cpp", "command": template["command"], "args": args,
            "resident_bytes": 16, "max_inflight": 1, "operations": ["completions"],
            "policy": "disabled", "revision": 0});
        let (status, registered) = server.post("models/register", registration).await;
        assert_eq!(status, StatusCode::OK, "{registered}");
        server.model(id).await["revision"].as_u64().unwrap()
    }

    async fn updated(server: &Server, id: &str, revision: u64) -> (Value, Value) {
        let (status, started) = server
            .post(
                &format!("models/{id}/update"),
                json!({"expected_revision": revision}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let settled = settled_follow_up(server, started["pull"].as_str().unwrap()).await;
        assert_eq!(settled["then"]["state"], "done", "{settled}");
        (started, settled)
    }

    /// The saved registration of `id`.
    fn saved(server: &Server, id: &str) -> Value {
        let config: Value =
            serde_json::from_slice(&std::fs::read(&server.config_path).unwrap()).unwrap();
        config["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == id)
            .unwrap()
            .clone()
    }

    async fn members(server: &Server, id: &str) -> Vec<(String, String, String)> {
        let set = saved(server, id)["artifact_set"]
            .as_str()
            .expect("the model keeps an artifact set")
            .to_owned();
        let view = server.get(&format!("juiced/artifacts/sets/{set}")).await;
        view["specification"]["members"]
            .as_array()
            .unwrap_or_else(|| panic!("{view}"))
            .iter()
            .map(|member| {
                (
                    member["role"].as_str().unwrap().to_owned(),
                    member["name"].as_str().unwrap().to_owned(),
                    member["artifact"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn digest(bytes: &[u8]) -> String {
        format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(bytes))
    }

    #[tokio::test]
    async fn a_single_file_model_keeps_its_projector_and_takes_the_new_one_when_it_is_gone() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[MAIN, F16]).await;
        let revision = registered(
            &server,
            "vision",
            &pull,
            &["--mmproj", "{member:mmproj-F16.gguf}"],
        )
        .await;

        hub.set_published(VISION, F16, false);
        let before = server.get("juiced/library/pulls").await;
        let (status, refused) = server
            .post(
                "models/vision/update",
                json!({"expected_revision": revision}),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(refused["error"]["code"], "update_projector_gone");
        assert_eq!(
            server.get("juiced/library/pulls").await,
            before,
            "a refused update downloads nothing"
        );

        let fresh = weights(31);
        hub.replace(VISION, MAIN, fresh.clone());
        hub.set_published(VISION, BF16, true);
        let (started, _) = updated(&server, "vision", revision).await;
        let notes = started["notes"].to_string();
        assert!(notes.contains(F16) && notes.contains(BF16), "{started}");
        let model = saved(&server, "vision");
        assert_eq!(model["artifact"], digest(&fresh));
        let args = model["execution_profile"]["args"].to_string();
        assert!(args.contains("{member:mmproj-BF16.gguf}"), "{model}");
        assert!(!args.contains("mmproj-F16"), "{model}");
        let members = members(&server, "vision").await;
        assert!(
            members.contains(&("projector".into(), BF16.into(), digest(&projector(15)))),
            "{members:?}"
        );
        assert_eq!(
            server.get("models/vision/options").await["companions"]["projector"]["name"],
            BF16
        );
    }

    #[tokio::test]
    async fn a_split_model_moves_every_part_and_keeps_the_same_projector() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[PART_ONE, F16]).await;
        let revision = registered(
            &server,
            "split",
            &pull,
            &["--mmproj", "{member:mmproj-F16.gguf}"],
        )
        .await;
        let old = members(&server, "split").await;
        assert_eq!(old.len(), 3, "{old:?}");

        let (one, two) = (part(41, 1), part(42, 2));
        hub.replace(VISION, PART_ONE, one.clone());
        hub.replace(VISION, PART_TWO, two.clone());
        let (started, _) = updated(&server, "split", revision).await;
        assert_eq!(started["notes"], json!([]), "{started}");
        let members = members(&server, "split").await;
        let artifacts: Vec<&str> = members.iter().map(|member| member.2.as_str()).collect();
        assert_eq!(
            artifacts,
            [
                digest(&one).as_str(),
                digest(&two).as_str(),
                digest(&projector(14)).as_str()
            ],
            "{members:?}"
        );
        assert!(
            saved(&server, "split")["execution_profile"]["args"]
                .to_string()
                .contains("{member:mmproj-F16.gguf}")
        );
        let artifacts = server.get("juiced/artifacts?limit=64").await;
        let listed = |digest: String| {
            artifacts["artifacts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|artifact| artifact["id"] == digest.as_str())
        };
        assert!(listed(digest(&projector(14))), "the shared projector stays");
        assert!(
            !listed(old[0].2.clone()) && !listed(old[1].2.clone()),
            "the replaced parts are deleted: {artifacts}"
        );
    }

    #[tokio::test]
    async fn a_model_keeps_its_drafter_across_an_update() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[MAIN, DRAFTER]).await;
        assert!(
            pull["set"].is_string(),
            "the drafter joins the model's set: {pull}"
        );
        let revision = registered(&server, "drafting", &pull, &[]).await;
        let fresh = weights(51);
        hub.replace(VISION, MAIN, fresh.clone());
        let (started, _) = updated(&server, "drafting", revision).await;
        assert_eq!(started["notes"], json!([]), "{started}");
        let members = members(&server, "drafting").await;
        assert_eq!(members[0].2, digest(&fresh), "{members:?}");
        assert!(
            members
                .iter()
                .any(|(role, name, artifact)| role == "draft-model"
                    && name == DRAFTER
                    && *artifact == digest(&drafter())),
            "{members:?}"
        );
        assert!(
            members.iter().all(|(role, ..)| role != "projector"),
            "a model without a projector gets none: {members:?}"
        );
    }

    #[tokio::test]
    async fn a_drafter_attaches_to_an_installed_model_and_detaches() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[MAIN]).await;
        registered(&server, "late", &pull, &[]).await;
        let model = pull["files"][0]["sha256"].clone();
        let (status, error) = server
            .post("models/late/drafter", json!({"artifact": model}))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert_eq!(error["error"]["code"], "drafter_invalid");

        let request = json!({"repo": VISION, "file": DRAFTER});
        let (status, started) = server.post("models/late/drafter", request.clone()).await;
        assert_eq!(status, StatusCode::OK, "{started}");
        let settled = settled_follow_up(&server, started["pull"].as_str().unwrap()).await;
        assert_eq!(settled["then"]["kind"], "attach_drafter", "{settled}");
        assert_eq!(settled["then"]["state"], "done", "{settled}");
        let companions = server.get("models/late/options").await["companions"].clone();
        assert_eq!(companions["drafter"]["name"], DRAFTER, "{companions}");
        assert_eq!(companions["drafter"]["kind"], "dflash", "{companions}");
        assert_eq!(
            saved(&server, "late")["resident_bytes"],
            16 + drafter().len()
        );

        for (index, prefix) in support::PREFIXES.iter().enumerate() {
            let (status, detached) = server
                .json(
                    reqwest::Method::DELETE,
                    &format!("{prefix}/models/late/drafter"),
                    None,
                    server.admin_key(),
                )
                .await;
            if index == 0 {
                assert_eq!(status, StatusCode::OK, "{detached}");
            } else {
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{detached}");
                assert_eq!(detached["error"]["code"], "drafter_not_attached");
            }
        }
        assert_eq!(saved(&server, "late")["resident_bytes"], 16);

        hub.replace(VISION, MAIN, weights(77));
        let (status, error) = server.post("models/late/drafter", request).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert_eq!(error["error"]["code"], "drafter_mismatch");
    }

    #[tokio::test]
    async fn a_change_in_a_later_part_alone_is_an_update() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[PART_ONE]).await;
        let revision = registered(&server, "split", &pull, &[]).await;
        let (_, checked) = server.post("models/check-updates", json!({})).await;
        assert_eq!(checked["updates_available"], 0, "{checked}");
        let two = part(42, 2);
        hub.replace(VISION, PART_TWO, two.clone());
        let (_, checked) = server.post("models/check-updates", json!({})).await;
        assert_eq!(checked["models"], json!(["split"]), "{checked}");
        updated(&server, "split", revision).await;
        let members = members(&server, "split").await;
        assert!(
            members.iter().any(|member| member.2 == digest(&two)),
            "{members:?}"
        );
    }

    async fn listed(server: &Server, artifact: &str) -> bool {
        server.get("juiced/artifacts?limit=64").await["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|known| known["id"] == artifact)
    }

    #[tokio::test]
    async fn an_update_keeps_a_drafter_of_the_same_download_the_model_does_not_bind() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[MAIN, DRAFTER]).await;
        assert!(pull["set"].is_string(), "{pull}");
        let unbound = json!({"files": [pull["files"][0].clone()], "set": null});
        let revision = registered(&server, "plain", &unbound, &[]).await;
        let old = digest(&weights(11));
        let fresh = weights(71);
        hub.replace(VISION, MAIN, fresh.clone());
        updated(&server, "plain", revision).await;
        assert_eq!(saved(&server, "plain")["artifact"], digest(&fresh));
        assert!(!listed(&server, &old).await, "the replaced file is deleted");
        assert!(
            listed(&server, &digest(&drafter())).await,
            "a drafter the model never bound stays"
        );
    }

    #[tokio::test]
    async fn an_adapter_stays_attached_while_the_architecture_matches() {
        let hub = hub().await;
        let server = server(&hub).await;
        let pull = pulled(&server, &[MAIN]).await;
        let revision = registered(&server, "adapted", &pull, &[]).await;
        let adapter = Source::with_bytes(build(&[
            ("general.type", Entry::Text("adapter")),
            ("general.architecture", Entry::Text("llama")),
            ("adapter.type", Entry::Text("lora")),
        ]))
        .await;
        let (status, job) = server
            .post(
                "juiced/artifacts/pull",
                json!({"expected_generation": generation(&server).await, "download": adapter.download()}),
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
        let artifact = server.get(&path).await["artifact"].clone();
        let (status, attached) = server
            .post(
                "models/adapted/adapter",
                json!({"artifact": artifact, "scale": 0.5}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{attached}");
        let revision = server.model("adapted").await["revision"]
            .as_u64()
            .unwrap()
            .max(revision);

        let fresh = weights(61);
        hub.replace(VISION, MAIN, fresh.clone());
        let (_, settled) = updated(&server, "adapted", revision).await;
        assert_eq!(settled["then"]["message"], Value::Null, "{settled}");
        let model = saved(&server, "adapted");
        assert_eq!(model["artifact"], digest(&fresh));
        let companions = server.get("models/adapted/options").await["companions"].clone();
        assert_eq!(companions["adapter"]["scale"], 0.5, "{companions}");
        assert_eq!(
            companions["adapter"]["bytes"],
            adapter.bytes.len(),
            "{companions}"
        );
        let members = members(&server, "adapted").await;
        assert!(
            members
                .iter()
                .any(|(role, _, known)| role == "adapter" && *known == artifact),
            "{members:?}"
        );

        let other = padded(
            build(&[
                ("general.architecture", Entry::Text("qwen3")),
                ("general.type", Entry::Text("model")),
                ("qwen3.context_length", Entry::U32(4096)),
            ]),
            62,
            20_000,
        );
        hub.replace(VISION, MAIN, other);
        let revision = server.model("adapted").await["revision"].as_u64().unwrap();
        let (_, settled) = updated(&server, "adapted", revision).await;
        let message = settled["then"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("detached") && message.contains("qwen3"),
            "{settled}"
        );
        let companions = server.get("models/adapted/options").await["companions"].clone();
        assert_eq!(companions["adapter"], Value::Null, "{companions}");
        assert_eq!(saved(&server, "adapted")["resident_bytes"], 16);
        assert!(
            listed(&server, artifact.as_str().unwrap()).await,
            "a detached adapter stays for other models"
        );
    }
}
