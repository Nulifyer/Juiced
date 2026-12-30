#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod support;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt as _;
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::{ADMIN_KEY, CLIENT_KEY, PREFIXES, Server, binary, metadata_gguf};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const LLAMA_CPU_REPOSITORY: &str = "Nulifyer/engine-builds";
const LLAMA_CPU_TAG: &str = "llama.cpp-b13800";
const LLAMA_CPU_ASSET: &str = "llama-b13800-bin-ubuntu-x64.tar.gz";
const LLAMA_NEWER_TAG: &str = "llama.cpp-b99999";
const LLAMA_NEWER_ASSET: &str = "llama-b99999-bin-ubuntu-x64.tar.gz";
const LLAMA_BROKEN_TAG: &str = "llama.cpp-b99998";
const LLAMA_BROKEN_ASSET: &str = "llama-b99998-bin-ubuntu-x64.tar.gz";
const IK_IMAGE: &str = "ikawrakow/ik-llama-cpp";
const IK_CPU_TAG: &str = "cpu-server-5562";
const IK_NEWER_TAG: &str = "cpu-server-99999";
const REGISTRY_TOKEN: &str = "fixture-registry-token";
const WHISPER_REPOSITORY: &str = "Nulifyer/engine-builds";
const WHISPER_TAG: &str = "whisper.cpp-v1.9.6";
const WHISPER_ASSET: &str = "whisper-v1.9.6-linux-cpu-x86_64.tar.gz";

struct Release {
    published_sha256: String,
    bytes: Vec<u8>,
}

struct FakeGithub {
    base: String,
    downloads: Arc<AtomicUsize>,
    stalled: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeGithub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut bytes = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// An image registry's documents and blobs, by path under `/registry/v2/{IK_IMAGE}/`.
struct Registry {
    /// Manifest or index documents by tag or `sha256:` reference.
    manifests: BTreeMap<String, Vec<u8>>,
    blobs: BTreeMap<String, Vec<u8>>,
}

fn layer(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, data) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_entry_type(tar::EntryType::Regular);
        builder.append_data(&mut header, path, *data).unwrap();
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&builder.into_inner().unwrap()).unwrap();
    encoder.finish().unwrap()
}

/// ik_llama.cpp's CPU image layout: a base system in three layers, then its libraries and
/// `llama-server`.
fn registry(worker: &[u8]) -> Registry {
    let mut registry = Registry {
        manifests: BTreeMap::new(),
        blobs: BTreeMap::new(),
    };
    for tag in [IK_CPU_TAG, IK_NEWER_TAG] {
        let layers = [
            layer(&[("etc/os-release", b"fixture base")]),
            layer(&[("usr/lib/libgomp.so.1", b"system library")]),
            layer(&[]),
            layer(&[("app/lib/libggml.so", tag.as_bytes())]),
            layer(&[("app/llama-server", worker)]),
        ];
        let entries: Vec<Value> = layers
            .iter()
            .map(|bytes| {
                json!({"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
                    "digest": format!("sha256:{}", digest(bytes)), "size": bytes.len()})
            })
            .collect();
        let manifest = json!({"schemaVersion": 2, "layers": entries})
            .to_string()
            .into_bytes();
        let manifest_digest = format!("sha256:{}", digest(&manifest));
        let index = json!({"manifests": [
            {"digest": format!("sha256:{}", "0".repeat(64)), "platform": {"os": "unknown", "architecture": "unknown"}},
            {"digest": manifest_digest, "platform": {"os": "linux", "architecture": "amd64"}},
        ]});
        registry
            .manifests
            .insert(tag.into(), index.to_string().into_bytes());
        registry.manifests.insert(manifest_digest, manifest);
        for bytes in layers {
            registry
                .blobs
                .insert(format!("sha256:{}", digest(&bytes)), bytes);
        }
    }
    registry
}

async fn fake_github(
    releases: BTreeMap<(String, String, String), Release>,
    weights: Vec<u8>,
    registry: Registry,
) -> FakeGithub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let releases = Arc::new(releases);
    let registry = Arc::new(registry);
    let weights = Arc::new(weights);
    let downloads = Arc::new(AtomicUsize::new(0));
    let counter = downloads.clone();
    let stalled = Arc::new(AtomicBool::new(false));
    let stall = stalled.clone();
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let releases = releases.clone();
            let weights = weights.clone();
            let counter = counter.clone();
            let registry = registry.clone();
            let stall = stall.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                while request.len() < 16384 && !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    if socket.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    request.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&request);
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let image = format!("/registry/v2/{IK_IMAGE}/");
                let authorized = text
                    .lines()
                    .any(|line| line == format!("authorization: Bearer {REGISTRY_TOKEN}"));
                // Only registry requests carry the registry's token.
                assert_eq!(
                    text.to_ascii_lowercase().contains("authorization:"),
                    path.starts_with(&image) && authorized,
                    "{path}"
                );
                let reply = if path.starts_with("/registry/token?") {
                    response(
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        json!({"token": REGISTRY_TOKEN}).to_string().as_bytes(),
                    )
                } else if let Some(rest) = path.strip_prefix(&image) {
                    let found = if let Some(reference) = rest.strip_prefix("manifests/") {
                        registry.manifests.get(reference).cloned()
                    } else if let Some(blob) = rest.strip_prefix("blobs/") {
                        registry.blobs.contains_key(blob).then(Vec::new)
                    } else {
                        None
                    };
                    match (found, rest.strip_prefix("blobs/")) {
                        (Some(_), Some(blob)) => response(
                            "307 Temporary Redirect",
                            &format!("Location: /layers/{blob}\r\n"),
                            b"",
                        ),
                        (Some(body), None) => {
                            response("200 OK", "Content-Type: application/json\r\n", &body)
                        }
                        (None, _) => response("404 Not Found", "", b""),
                    }
                } else if let Some(blob) = path.strip_prefix("/layers/") {
                    match registry.blobs.get(blob) {
                        Some(bytes) => {
                            counter.fetch_add(1, Ordering::AcqRel);
                            response("200 OK", "", bytes)
                        }
                        None => response("404 Not Found", "", b""),
                    }
                } else if path == "/weights/fixture-model.gguf" {
                    response("200 OK", "", &weights)
                } else if let Some(rest) = path.strip_prefix("/api/repos/") {
                    let found = releases.iter().find(|((repository, tag, _), _)| {
                        rest == format!("{repository}/releases/tags/{tag}")
                    });
                    match found {
                        Some(((repository, tag, _), _)) => {
                            let assets: Vec<_> = releases
                                .iter()
                                .filter(|((r, t, _), _)| r == repository && t == tag)
                                .map(|((_, _, asset), release)| {
                                    json!({"name":asset,"size":release.bytes.len(),"digest":format!("sha256:{}", release.published_sha256)})
                                })
                                .collect();
                            response(
                                "200 OK",
                                "Content-Type: application/json\r\n",
                                json!({"tag_name":tag,"assets":assets})
                                    .to_string()
                                    .as_bytes(),
                            )
                        }
                        None => response("404 Not Found", "", b"{}"),
                    }
                } else if let Some(asset) = path.strip_prefix("/objects/") {
                    match releases.iter().find(|((_, _, name), _)| name == asset) {
                        Some((_, release)) => {
                            counter.fetch_add(1, Ordering::AcqRel);
                            response("200 OK", "", &release.bytes)
                        }
                        None => response("404 Not Found", "", b""),
                    }
                } else if releases.keys().any(|(repository, tag, asset)| {
                    path == format!("/{repository}/releases/download/{tag}/{asset}")
                }) {
                    let asset = path.rsplit('/').next().unwrap();
                    response("302 Found", &format!("Location: /objects/{asset}\r\n"), b"")
                } else {
                    response("404 Not Found", "", b"")
                };
                if path.starts_with("/objects/") && stall.load(Ordering::Acquire) {
                    let _ = socket.write_all(&reply[..reply.len() / 2]).await;
                    std::future::pending::<()>().await;
                }
                let _ = socket.write_all(&reply).await;
            });
        }
    });
    FakeGithub {
        base,
        downloads,
        stalled,
        task,
    }
}

fn release_archive(top: &str, server: &[u8]) -> Vec<u8> {
    release_archive_with(top, server, &[])
}

fn release_archive_with(top: &str, server: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    let mut append = |path: String, mode: u32, data: &[u8]| {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(mode);
        header.set_entry_type(tar::EntryType::Regular);
        builder.append_data(&mut header, path, data).unwrap();
    };
    append(format!("{top}/llama-server"), 0o755, server);
    append(
        format!("{top}/libggml.so.0.25.3"),
        0o755,
        b"fixture library bytes",
    );
    append(format!("{top}/LICENSE"), 0o644, b"MIT fixture");
    for (name, data) in extra {
        append(format!("{top}/{name}"), 0o755, data);
    }
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    builder
        .append_link(
            &mut header,
            format!("{top}/libggml.so.0"),
            "libggml.so.0.25.3",
        )
        .unwrap();
    let tar = builder.into_inner().unwrap();
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&tar).unwrap();
    encoder.finish().unwrap()
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn cpu_only(root: &Path) {
    let mut cpuinfo = String::new();
    for processor in 0..8 {
        cpuinfo.push_str(&format!(
            "processor\t: {processor}\nvendor_id\t: AuthenticAMD\nmodel name\t: Fixture CPU\nphysical id\t: 0\ncore id\t\t: {}\ncpu cores\t: 4\nflags\t\t: avx avx2 fma f16c\n\n",
            processor % 4
        ));
    }
    std::fs::create_dir_all(root.join("proc")).unwrap();
    std::fs::write(root.join("proc/cpuinfo"), cpuinfo).unwrap();
    std::fs::write(
        root.join("proc/meminfo"),
        "MemTotal:       32763640 kB\nMemAvailable:   26446104 kB\n",
    )
    .unwrap();
}

struct EngineServer {
    server: Server,
    _hardware: tempfile::TempDir,
    github: FakeGithub,
    weights: Vec<u8>,
}

impl std::ops::Deref for EngineServer {
    type Target = Server;
    fn deref(&self) -> &Server {
        &self.server
    }
}

impl Drop for EngineServer {
    fn drop(&mut self) {
        self.server.stop();
        fn writable(path: &Path) {
            use std::os::unix::fs::PermissionsExt;
            if std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
                if let Ok(entries) = std::fs::read_dir(path) {
                    for entry in entries.flatten() {
                        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                            writable(&entry.path());
                        }
                    }
                }
            }
        }
        writable(&self.server.directory.path().join("runtime-packages"));
    }
}

async fn engine_server() -> EngineServer {
    engine_server_with(|_| {}).await
}

async fn engine_server_with(edit: impl FnOnce(&mut Value)) -> EngineServer {
    engine_server_from(metadata_gguf(2048), &[], edit).await
}

async fn engine_server_from(
    weights: Vec<u8>,
    extra: &[(&str, &[u8])],
    edit: impl FnOnce(&mut Value),
) -> EngineServer {
    let worker = std::fs::read(binary("juiced-test-worker", "JUICED_TEST_WORKER")).unwrap();
    let llama = release_archive_with("llama-b13800", &worker, extra);
    let whisper = release_archive("whisper-v1.9.6-linux-cpu-x86_64", b"not published");
    let newer = release_archive_with("llama-b99999", &worker, extra);
    let broken = release_archive_with("llama-b99998", b"#!/bin/sh\nexit 1\n", extra);
    let mut releases = BTreeMap::new();
    releases.insert(
        (
            LLAMA_CPU_REPOSITORY.to_owned(),
            LLAMA_BROKEN_TAG.to_owned(),
            LLAMA_BROKEN_ASSET.to_owned(),
        ),
        Release {
            published_sha256: digest(&broken),
            bytes: broken,
        },
    );
    releases.insert(
        (
            LLAMA_CPU_REPOSITORY.to_owned(),
            LLAMA_NEWER_TAG.to_owned(),
            LLAMA_NEWER_ASSET.to_owned(),
        ),
        Release {
            published_sha256: digest(&newer),
            bytes: newer,
        },
    );
    releases.insert(
        (
            LLAMA_CPU_REPOSITORY.to_owned(),
            LLAMA_CPU_TAG.to_owned(),
            LLAMA_CPU_ASSET.to_owned(),
        ),
        Release {
            published_sha256: digest(&llama),
            bytes: llama,
        },
    );
    releases.insert(
        (
            WHISPER_REPOSITORY.to_owned(),
            WHISPER_TAG.to_owned(),
            WHISPER_ASSET.to_owned(),
        ),
        Release {
            published_sha256: digest(b"different bytes were published"),
            bytes: whisper,
        },
    );
    let github = fake_github(releases, weights.clone(), registry(&worker)).await;
    let hardware = tempfile::tempdir().unwrap();
    cpu_only(hardware.path());
    let mut server = Server::prepare(true, |config| {
        config["models"] = json!([]);
        config["artifact_source_policy"] = json!("allow-loopback-http");
        config["resident_budget_bytes"] = json!(4u64 * 1024 * 1024 * 1024);
        config["startup_timeout_ms"] = json!(10000);
        edit(config);
    });
    server.set_environment("JUICED_TEST_HARDWARE_ROOT", hardware.path());
    server.set_environment("JUICED_TEST_ENGINE_RELEASES", &github.base);
    let launches = server.directory.path().join("launches.log");
    server.set_environment("FIXTURE_LAUNCH_RECORD", &launches);
    server.start().await;
    EngineServer {
        server,
        _hardware: hardware,
        github,
        weights,
    }
}

async fn engines(server: &Server, prefix: &str) -> Value {
    let (status, value) = server
        .json(
            Method::GET,
            &format!("{prefix}/juiced/engines"),
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value
}

async fn wait_for_job(server: &Server, id: &str) -> Value {
    for _ in 0..600 {
        let document = engines(server, "/v1").await;
        let job = document["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|job| job["id"] == id)
            .cloned()
            .expect("retained job");
        if job["state"] == "complete" || job["state"] == "failed" {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("engine installation did not settle");
}

async fn pull_weights(server: &EngineServer) -> String {
    let generation = server.get("juiced/artifacts").await["generation"].clone();
    let (status, job) = server
        .post(
            "juiced/artifacts/pull",
            json!({"expected_generation":generation,"download":{
                "source_url":format!("{}/weights/fixture-model.gguf", server.github.base),
                "expected_sha256":digest(&server.weights),"expected_bytes":server.weights.len(),
                "maximum_bytes":server.weights.len()}}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{job}");
    let id = job["id"].as_str().unwrap().to_owned();
    for _ in 0..200 {
        let job = server.get(&format!("juiced/artifacts/jobs/{id}")).await;
        if job["state"] == "complete" {
            return job["artifact"].as_str().unwrap().to_owned();
        }
        assert_ne!(job["state"], "failed", "{job}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("weights did not download");
}

fn row<'a>(document: &'a Value, engine: &str, backend: &str) -> &'a Value {
    document["installable"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["engine"] == engine && row["backend"] == backend)
        .unwrap_or_else(|| panic!("missing {engine}:{backend}"))
}

#[tokio::test]
async fn engine_install_auto_registration_load_and_chat_use_the_installed_package() {
    let server = engine_server().await;
    for prefix in PREFIXES {
        let path = format!("{prefix}/juiced/engines");
        for key in [None, Some(CLIENT_KEY), Some("invalid-key")] {
            let response = server.request(Method::GET, &path, None, key).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        for (route, body) in [
            (
                "/juiced/engines/install",
                json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0}),
            ),
            ("/juiced/models/add", json!({"artifact":"x"})),
            (
                "/juiced/engines/remove",
                json!({"engine":"llama.cpp","backend":"cpu"}),
            ),
            (
                "/juiced/engines/switch",
                json!({"from_package":"a","to_package":"b"}),
            ),
        ] {
            let response = server
                .request(
                    Method::POST,
                    &format!("{prefix}{route}"),
                    Some(body),
                    Some(CLIENT_KEY),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::UNAUTHORIZED,
                "{prefix}{route}"
            );
        }
        let document = engines(&server, prefix).await;
        assert_eq!(document["generation"], 0);
        let llama = document["engines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|engine| engine["engine"] == "llama.cpp")
            .unwrap();
        assert_eq!(llama["display"], "llama.cpp");
        assert_eq!(llama["kind"], "binary");
        assert_eq!(llama["tasks"], json!(["chat", "embeddings", "rerank"]));
        assert_eq!(document["recommendations"]["llamacpp"], "cpu");
        let cpu = row(&document, "llama.cpp", "cpu");
        assert_eq!(cpu["availability"], "available");
        assert_eq!(cpu["recommended"], true);
        assert_eq!(cpu["build"]["asset"], LLAMA_CPU_ASSET);
        assert_eq!(cpu["build"]["repository"], LLAMA_CPU_REPOSITORY);
        assert_eq!(cpu["installed_package"], Value::Null);
        let cuda = row(&document, "llama.cpp", "cuda");
        assert_eq!(cuda["build"], Value::Null);
        assert_eq!(cuda["unresolved"], "no_matching_gpu");
    }
    let artifact = pull_weights(&server).await;
    let (status, refused) = server
        .post("juiced/models/add", json!({"artifact":artifact}))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "engine_not_installed");
    assert_eq!(refused["install"]["engine"], "llama.cpp");
    assert_eq!(refused["install"]["backend"], "cpu");
    assert_eq!(refused["install"]["installable"], true);
    assert!(
        server.get("juiced/catalog").await["data"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(server.github.downloads.load(Ordering::Acquire), 0);

    for (body, code) in [
        (
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":7}),
            "manifest_revision_conflict",
        ),
        (
            json!({"engine":"llama.cpp","backend":"cuda","expected_generation":0}),
            "engine_build_unavailable",
        ),
        (
            json!({"engine":"llama.cpp","backend":"hybrid-rocm","expected_generation":0}),
            "unknown_backend",
        ),
        (
            json!({"engine":"llama.cpp","backend":"metal","expected_generation":0}),
            "unknown_backend",
        ),
        (
            json!({"engine":"vllm","backend":"cpu","expected_generation":0}),
            "unknown_backend",
        ),
        (
            json!({"engine":"tensorrt-llm","backend":"cuda","expected_generation":0}),
            "unknown_engine",
        ),
    ] {
        let (status, error) = server.post("juiced/engines/install", body).await;
        assert!(status.is_client_error(), "{error}");
        assert_eq!(error["error"]["code"], code);
    }
    let (status, accepted) = server
        .json(
            Method::POST,
            "/api/v1/juiced/engines/install",
            Some(json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0})),
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let job = wait_for_job(&server, accepted["job"]["id"].as_str().unwrap()).await;
    assert_eq!(job["state"], "complete", "{job}");
    assert_eq!(job["digest_source"], "github-release-api");
    assert_eq!(job["asset"], LLAMA_CPU_ASSET);
    let package = job["package"].as_str().unwrap().to_owned();
    assert!(!server.directory.path().join("engine-staging").exists());

    let document = engines(&server, "/v0").await;
    assert_eq!(document["generation"], 2);
    assert_eq!(
        row(&document, "llama.cpp", "cpu")["installed_package"],
        package
    );
    let installed = &document["installed"][0];
    assert_eq!(installed["package"], package);
    assert_eq!(installed["engine"], "llama.cpp");
    assert_eq!(installed["release"]["repository"], LLAMA_CPU_REPOSITORY);
    assert_eq!(installed["release"]["tag"], LLAMA_CPU_TAG);
    assert_eq!(installed["release"]["asset"], LLAMA_CPU_ASSET);
    assert_eq!(installed["release"]["backend"], "cpu");
    assert_eq!(
        installed["declared_target"]["compute_paths"],
        json!(["cpu"])
    );
    assert_eq!(installed["models"], json!([]));
    let payload = server
        .directory
        .path()
        .join("runtime-packages")
        .join(&package)
        .join("payload");
    let mut files: Vec<_> = std::fs::read_dir(&payload)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, ["LICENSE", "libggml.so.0", "llama-server"]);

    let (status, again) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":2}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["already_installed"], true);
    assert_eq!(again["package"], package);
    assert_eq!(server.github.downloads.load(Ordering::Acquire), 1);

    let mut ids = Vec::new();
    for (index, prefix) in PREFIXES.into_iter().enumerate() {
        let id = format!("auto-{index}");
        let mut body = json!({"artifact":artifact,"id":id});
        if index == 0 {
            body["policy"] = json!("on-demand");
        }
        let (status, added) = server
            .json(
                Method::POST,
                &format!("{prefix}/juiced/models/add"),
                Some(body),
                Some(ADMIN_KEY),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{added}");
        assert_eq!(added["engine"], "llama.cpp");
        assert_eq!(added["backend"], "cpu");
        assert_eq!(added["package"], package);
        assert!(added["reason"].as_str().unwrap().contains("recommended"));
        assert_eq!(added["format"]["format"], "gguf");
        assert_eq!(added["format"]["declared"]["training_context_tokens"], 2048);
        assert_eq!(
            added["model"]["policy"],
            if index == 0 { "on-demand" } else { "disabled" }
        );
        let profile = &added["execution_profile"];
        assert_eq!(profile["runtime_package"], package);
        assert_eq!(profile["options"]["context_tokens"], 2048);
        assert_eq!(profile["options"]["gpu_layers"], 0);
        assert_eq!(profile["options"]["parallel_slots"], 1);
        assert_eq!(profile["options"]["threads"], 4);
        let estimate = &added["estimate"];
        assert_eq!(estimate["basis"], "file-fraction");
        assert_eq!(
            estimate["resident_bytes"],
            server.weights.len() as u64 + server.weights.len() as u64 / 4 + 256 * 1024 * 1024
        );
        ids.push(id);
    }
    let (status, duplicate) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"auto-0"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(duplicate["error"]["code"], "model_exists");
    let (status, missing) = server.post("juiced/models/add", json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(missing["error"]["code"], "artifact_required");

    let (status, busy) = server
        .post(
            "juiced/engines/remove",
            json!({"engine":"llama.cpp","backend":"cpu","package":package}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{busy}");
    assert_eq!(busy["error"]["code"], "engine_in_use");
    let (status, same) = server
        .post(
            "juiced/engines/switch",
            json!({"from_package":package,"to_package":package}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{same}");
    assert_eq!(same["error"]["code"], "engine_switch_same");
    let (status, switched) = server
        .post(
            "juiced/engines/switch",
            json!({"from_package":package,"to_package":"package-missing"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["moved"], json!([]));
    assert_eq!(switched["skipped"].as_array().unwrap().len(), ids.len());
    let (status, absent) = server
        .post(
            "juiced/engines/remove",
            json!({"engine":"llama.cpp","backend":"cpu","package":"package-missing"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{absent}");
    assert_eq!(absent["error"]["code"], "engine_not_installed");
    let (status, hybrid) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"hybrid","backend":"hybrid-rocm"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(hybrid["error"]["code"], "backend_not_selectable");

    let document = engines(&server, "/api/v0").await;
    let models: Vec<_> = document["installed"][0]["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            assert_eq!(entry["selection"], "current");
            entry["model"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(models, ids);

    let (status, loaded) = server.post("load", json!({"model":"auto-0"})).await;
    assert_eq!(status, StatusCode::OK, "{loaded}");
    assert_eq!(loaded["runtime_package"], package);
    let (status, reply) = server
        .json(
            Method::POST,
            "/v1/chat/completions",
            Some(
                json!({"model":"auto-0","messages":[{"role":"user","content":"engine pipeline"}]}),
            ),
            Some(CLIENT_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["model"], "auto-0");
    let (status, _) = server.post("unload", json!({"model":"auto-0"})).await;
    assert_eq!(status, StatusCode::OK);

    let (status, accepted) = server
        .json(
            Method::POST,
            "/v0/juiced/engines/install",
            Some(json!({"engine":"whisper.cpp","backend":"cpu","expected_generation":2})),
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let failed = wait_for_job(&server, accepted["job"]["id"].as_str().unwrap()).await;
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["error"], "engine_hash_mismatch");
    assert_eq!(failed["package"], Value::Null);
    let document = engines(&server, "/v1").await;
    assert_eq!(document["generation"], 2);
    assert_eq!(document["installed"].as_array().unwrap().len(), 1);
    assert!(!server.directory.path().join("engine-staging").exists());
}

#[tokio::test]
async fn automatic_registration_fits_the_context_and_applies_llama_defaults() {
    let fit_params: &[u8] = b"#!/bin/sh\necho 'Host 1 2048 512'\n";
    let server = engine_server_from(
        support::gguf::qwen35moe(),
        &[("llama-fit-params", fit_params)],
        |_| {},
    )
    .await;
    let (status, accepted) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let job = wait_for_job(&server, accepted["job"]["id"].as_str().unwrap()).await;
    assert_eq!(job["state"], "complete", "{job}");
    let artifact = pull_weights(&server).await;
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"hybrid-mtp","policy":"on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let profile = &added["execution_profile"];
    let args: Vec<&str> = profile["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|argument| argument.as_str().unwrap())
        .collect();
    let joined = args.join(" ");
    // The registration keeps only the operator-visible profile; the launch adds the defaults.
    assert!(!joined.contains("--metrics"), "{joined}");
    let (status, options) = server
        .json(
            Method::GET,
            "/v1/models/hybrid-mtp/options",
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    let defaults = &options["model_defaults"];
    assert_eq!(defaults["enabled"], true, "{defaults}");
    let applied: Vec<String> = defaults["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["state"] == "applied")
        .map(|entry| {
            format!(
                "{} {}",
                entry["flag"].as_str().unwrap(),
                entry["value"].as_str().unwrap_or_default()
            )
            .trim()
            .to_owned()
        })
        .collect();
    for expected in [
        "--metrics",
        "--spec-type draft-mtp",
        "--temp 1.0",
        "--top-p 0.95",
        "--top-k 20",
        "--chat-template-kwargs {\"preserve_thinking\":true}",
    ] {
        assert!(
            applied.iter().any(|argument| argument == expected),
            "{expected} missing from {applied:?}"
        );
    }
    for engine_default in [
        "--flash-attn",
        "-fa",
        "--threads-batch",
        "--mlock",
        "--reasoning",
    ] {
        assert!(!args.contains(&engine_default), "{joined}");
    }
    assert_eq!(profile["options"]["parallel_slots"], 1);
    let context = profile["options"]["context_tokens"].as_u64().unwrap();
    // 262144 tokens need 5 GiB of KV; the 4 GiB budget fits less.
    assert!(
        context % 1024 == 0 && (4096..262_144).contains(&context),
        "{context}"
    );
    let estimate = &added["estimate"];
    assert_eq!(estimate["basis"], "gguf-layout");
    assert_eq!(estimate["context_tokens"], context);
    let reserved = estimate["resident_bytes"].as_u64().unwrap();
    assert!(reserved <= 4 * 1024 * 1024 * 1024);
    assert!(estimate["breakdown"]["draft_bytes"].as_u64().unwrap() > 0);
    assert_eq!(server.model("hybrid-mtp").await["resident_bytes"], reserved);

    let (status, fit) = server
        .json(
            Method::GET,
            "/v1/models/hybrid-mtp/fit",
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{fit}");
    assert_eq!(fit["source"], "llama-fit-params", "{fit}");
    assert_eq!(fit["devices"][0]["device"], "Host");
    assert_eq!(fit["breakdown"]["context_bytes"], 2048u64 * 1024 * 1024);
    assert_eq!(fit["breakdown"]["compute_bytes"], 512u64 * 1024 * 1024);
    assert_eq!(fit["breakdown"]["weights_bytes"], 1024 * 1024);
    assert_eq!(
        fit["breakdown"]["draft_bytes"],
        estimate["breakdown"]["draft_bytes"]
    );
    assert_eq!(fit["plan"]["mtp"], true);
    let (_, again) = server
        .json(
            Method::GET,
            "/v1/models/hybrid-mtp/fit?context_tokens=8192",
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(again["source"], "llama-fit-params");
    assert_eq!(again["draft"], true);

    let options = server.get("models/hybrid-mtp/options").await;
    assert_eq!(options["fields"]["mtp"]["saved"], true, "{options}");
    assert_eq!(options["fields"]["mtp"]["source"], "model");
    assert_eq!(options["fields"]["context"]["source"], "auto");
    assert_eq!(options["fields"]["slots"]["source"], "auto");
    assert_eq!(options["fields"]["gpu_layers"]["source"], "saved");
    let (status, loaded) = server.post("load", json!({"model":"hybrid-mtp"})).await;
    assert_eq!(status, StatusCode::OK, "{loaded}");
    chat(&server, "hybrid-mtp").await;
    let options = server.get("models/hybrid-mtp/options").await;
    assert_eq!(options["fields"]["context"]["launched"], context);
    assert_eq!(options["fields"]["mtp"]["launched"], true);
    assert!(options["mtp_metrics"]["acceptance_rate"].as_f64().is_some());
}

async fn chat(server: &Server, model: &str) {
    let (status, reply) = server
        .json(
            Method::POST,
            "/v1/chat/completions",
            Some(json!({"model":model,"messages":[{"role":"user","content":"local file"}]})),
            Some(CLIENT_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["model"], model);
}

#[tokio::test]
async fn uploaded_and_linked_local_files_use_the_automatic_add_flow() {
    let imports = tempfile::tempdir().unwrap();
    let root = imports.path().to_owned();
    let server = engine_server_with(|config| config["import_roots"] = json!([root])).await;
    let upload = format!(
        "{}/v1/juiced/library/upload?filename=local%20fixture.gguf&size={}",
        server.base,
        server.weights.len()
    );
    let uploaded: Value = server
        .client
        .post(&upload)
        .bearer_auth(ADMIN_KEY)
        .header("content-type", "application/octet-stream")
        .body(server.weights.clone())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(uploaded["sha256"], digest(&server.weights), "{uploaded}");
    assert_eq!(uploaded["suggested_id"], "local fixture");
    let option = &uploaded["engines"][0];
    assert_eq!(option["engine"], "llama.cpp");
    assert_eq!(option["ready"], false);
    assert_eq!(option["error"], "engine_not_installed");
    assert_eq!(option["install"]["backend"], "cpu");
    assert_eq!(option["installed_backends"], json!([]));

    let (status, accepted) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let job = wait_for_job(&server, accepted["job"]["id"].as_str().unwrap()).await;
    assert_eq!(job["state"], "complete", "{job}");

    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"artifact":uploaded["add"]["artifact"],"id":uploaded["add"]["id"],"policy":"on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(added["backend"], "cpu");
    assert_eq!(added["model"]["policy"], "on-demand");
    chat(&server, "local fixture").await;

    let linked_file = root.join("linked.gguf");
    std::fs::write(&linked_file, &server.weights).unwrap();
    let (status, linked) = server
        .post(
            "juiced/library/import-path",
            json!({"path":linked_file,"mode":"link"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["mode"], "link");
    assert_eq!(linked["job"], Value::Null);
    assert_eq!(linked["engines"][0]["ready"], true);
    assert_eq!(linked["engines"][0]["backend"], "cpu");
    assert_eq!(linked["engines"][0]["installed_backends"], json!(["cpu"]));
    let (status, refused) = server
        .post(
            "juiced/models/add",
            json!({"path":linked_file,"artifact":uploaded["artifact"]}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refused["error"]["code"], "model_source_ambiguous");
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"path":linked["add"]["path"],"id":linked["add"]["id"],"policy":"on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(added["model"]["artifact"], Value::Null);
    chat(&server, "linked").await;
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&server.config_path).unwrap()).unwrap();
    let model = saved["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "linked")
        .unwrap();
    assert_eq!(
        model["model_file"],
        json!(std::fs::canonicalize(&linked_file).unwrap())
    );
    assert_eq!(model.get("artifact"), None);
    assert!(linked_file.is_file());
}

/// Part `part` of a `parts`-part split llama GGUF; only the first carries the model metadata.
fn split_part(part: u32, parts: u32) -> Vec<u8> {
    use support::gguf::Entry::*;
    let mut entries = Vec::new();
    if part == 1 {
        entries.extend([
            ("general.architecture", Text("llama")),
            ("llama.context_length", U32(2048)),
            ("llama.block_count", U32(2)),
            ("llama.embedding_length", U32(64)),
            ("llama.attention.head_count", U32(4)),
            ("llama.attention.head_count_kv", U32(2)),
            ("llama.attention.key_length", U32(16)),
            ("llama.attention.value_length", U32(16)),
            ("llama.vocab_size", U32(1000)),
        ]);
    }
    entries.extend([("split.no", U32(part - 1)), ("split.count", U32(parts))]);
    support::gguf::build(&entries)
}

fn projector_gguf() -> Vec<u8> {
    use support::gguf::Entry::*;
    support::gguf::build(&[
        ("general.architecture", Text("clip")),
        ("clip.has_vision_encoder", Bool(true)),
    ])
}

async fn upload_file(server: &Server, name: &str, bytes: &[u8]) -> (StatusCode, Value) {
    let response = server
        .client
        .post(format!(
            "{}/v1/juiced/library/upload?filename={name}&size={}",
            server.base,
            bytes.len()
        ))
        .bearer_auth(ADMIN_KEY)
        .header("content-type", "application/octet-stream")
        .body(bytes.to_vec())
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn ik_llama_installs_from_image_layers_runs_gguf_models_and_updates_with_juiced() {
    let mut server = engine_server().await;
    let before = engines(&server, "/v1").await;
    let cpu = row(&before, "ik_llama.cpp", "cpu");
    assert_eq!(cpu["availability"], "available", "{cpu}");
    assert_eq!(cpu["build"]["tag"], IK_CPU_TAG);
    assert_eq!(cpu["build"]["image"]["repository"], IK_IMAGE);

    let (status, installed) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"ik_llama.cpp","backend":"cpu","expected_generation":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{installed}");
    let job = wait_for_job(&server, installed["job"]["id"].as_str().unwrap()).await;
    assert_eq!(job["state"], "complete", "{job}");
    assert_eq!(job["downloaded_bytes"], job["total_bytes"], "{job}");
    let package = job["package"].as_str().unwrap().to_owned();
    let payload = server
        .directory
        .path()
        .join("runtime-packages")
        .join(&package)
        .join("payload");
    assert!(payload.join("layer-4/app/llama-server").is_file());
    assert!(payload.join("layer-3/app/lib/libggml.so").is_file());
    assert!(!payload.join("layer-0").exists() && !payload.join("layer-1").exists());
    let document = engines(&server, "/v1").await;
    let entry = document["installed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["package"] == package)
        .unwrap();
    assert_eq!(entry["engine"], "ik_llama.cpp");
    assert_eq!(
        entry["release"]["repository"],
        format!("ghcr.io/{IK_IMAGE}")
    );
    assert_eq!(entry["release"]["tag"], IK_CPU_TAG);

    let artifact = pull_weights(&server).await;
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"user.ik","engine":"ik_llama.cpp","policy":"on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let profile = &added["execution_profile"];
    assert_eq!(profile["adapter"], "ik-llama-cpp");
    assert!(
        !profile["args"]
            .as_array()
            .unwrap()
            .contains(&json!("--slots"))
    );
    let reply = server
        .post(
            "chat/completions",
            json!({"model":"user.ik","messages":[{"role":"user","content":"hi"}],"max_tokens":4}),
        )
        .await;
    assert_eq!(reply.0, StatusCode::OK, "{}", reply.1);
    assert!(launched(&server, "--alias").is_some_and(|alias| alias == "user.ik"));

    restart_as(&mut server, IK_CPU_TAG, IK_NEWER_TAG, "auto").await;
    let job = wait_for_update(&server).await;
    assert_eq!(job["state"], "complete", "{job}");
    assert_eq!(job["tag"], IK_NEWER_TAG);
    assert_eq!(job["moved_models"], json!(["user.ik"]));
    let newer = job["package"].as_str().unwrap();
    let library = server
        .directory
        .path()
        .join("runtime-packages")
        .join(newer)
        .join("payload/layer-3/app/lib/libggml.so");
    assert_eq!(std::fs::read(library).unwrap(), IK_NEWER_TAG.as_bytes());
}

async fn install_llama(server: &Server) {
    let (status, accepted) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let job = wait_for_job(server, accepted["job"]["id"].as_str().unwrap()).await;
    assert_eq!(job["state"], "complete", "{job}");
}

/// The value after `flag` in the newest recorded launch that passes `flag`.
fn launched(server: &Server, flag: &str) -> Option<String> {
    let record =
        std::fs::read_to_string(server.directory.path().join("launches.log")).unwrap_or_default();
    record.lines().rev().find_map(|line| {
        let words: Vec<&str> = line.strip_prefix("argv:")?.split(' ').collect();
        let index = words.iter().position(|word| *word == flag)?;
        words.get(index + 1).map(|value| (*value).to_owned())
    })
}

fn has_pair(args: &Value, flag: &str, value: &str) -> bool {
    args.as_array()
        .unwrap()
        .windows(2)
        .any(|pair| pair[0] == flag && pair[1] == value)
}

#[tokio::test]
async fn uploaded_split_parts_and_projector_add_as_one_vision_model() {
    let server = engine_server().await;
    install_llama(&server).await;
    let parts: Vec<Vec<u8>> = (1..=3).map(|part| split_part(part, 3)).collect();
    let projector = projector_gguf();
    let mut digests = Vec::new();
    for (index, bytes) in parts.iter().enumerate() {
        let name = format!("Vision-Q4_K_M-{:05}-of-00003.gguf", index + 1);
        let (status, uploaded) = upload_file(&server, &name, bytes).await;
        assert_eq!(status, StatusCode::OK, "{uploaded}");
        assert_eq!(uploaded["role"], "model");
        assert_eq!(uploaded["split"], json!({"part": index + 1, "parts": 3}));
        assert_eq!(uploaded["add"], Value::Null);
        assert_eq!(uploaded["suggested_id"], "Vision-Q4_K_M");
        digests.push(uploaded["artifact"].as_str().unwrap().to_owned());
    }
    let (status, uploaded) = upload_file(&server, "mmproj-Vision-F16.gguf", &projector).await;
    assert_eq!(status, StatusCode::OK, "{uploaded}");
    assert_eq!(uploaded["role"], "projector");
    assert_eq!(uploaded["split"], Value::Null);
    assert_eq!(uploaded["add"], Value::Null);
    assert_eq!(uploaded["engines"], json!([]));
    let projector_digest = uploaded["artifact"].as_str().unwrap().to_owned();

    // A part whose header disagrees with its name is refused before anything is stored.
    let (status, refused) =
        upload_file(&server, "Wrong-00002-of-00003.gguf", &split_part(3, 3)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "split_part_mismatch");

    for (body, code) in [
        (json!({"artifact": digests[0]}), "split_parts_required"),
        (
            json!({"parts": [digests[0], digests[1]]}),
            "split_parts_incomplete",
        ),
        (
            json!({"parts": [digests[0], digests[0], digests[1]]}),
            "split_part_mismatch",
        ),
        (
            json!({"parts": digests, "projector": digests[1]}),
            "projector_invalid",
        ),
        (
            json!({"artifact": projector_digest}),
            "projector_needs_model",
        ),
    ] {
        let (status, refused) = server.post("juiced/models/add", body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {refused}"
        );
        assert_eq!(refused["error"]["code"], code, "{body}");
    }
    let (status, refused) = server
        .post(
            "juiced/models/add",
            json!({"parts": digests, "artifact": digests[0]}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["error"]["code"], "model_source_ambiguous");

    let shuffled = [&digests[2], &digests[0], &digests[1]];
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"parts": shuffled, "projector": projector_digest, "policy": "on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(added["model"]["id"], "Vision-Q4_K_M");
    let roles: Vec<&str> = added["companions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|companion| companion["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["weight-shard", "weight-shard", "projector"]);
    assert!(
        has_pair(
            &added["execution_profile"]["args"],
            "--mmproj",
            "{member:mmproj-Vision-F16.gguf}"
        ),
        "{added}"
    );
    // The projector is charged its file plus its encoder workspace.
    assert!(
        added["estimate"]["breakdown"]["projector_bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > projector.len() as u64),
        "{added}"
    );
    let set = server
        .get(&format!(
            "juiced/artifacts/sets/{}",
            added["artifact_set"].as_str().unwrap()
        ))
        .await;
    assert_eq!(
        set["specification"]["primary"],
        "Vision-Q4_K_M-00001-of-00003.gguf"
    );

    chat(&server, "Vision-Q4_K_M").await;
    let model = launched(&server, "--model").expect("the split model launched");
    let model = Path::new(&model);
    assert_eq!(
        model.file_name().unwrap().to_str().unwrap(),
        "model-00001-of-00003.gguf"
    );
    for (index, bytes) in parts.iter().enumerate() {
        let sibling = model.with_file_name(format!("model-{:05}-of-00003.gguf", index + 1));
        assert_eq!(&std::fs::read(&sibling).unwrap(), bytes, "{sibling:?}");
    }
    let mmproj = launched(&server, "--mmproj").expect("the projector is passed");
    assert_eq!(std::fs::read(mmproj).unwrap(), projector);
}

#[cfg(unix)]
#[tokio::test]
async fn the_fit_preview_opens_a_stored_split_model_by_its_part_names() {
    // Like llama.cpp, the fake finds part 2 from part 1's name, so a digest-named file fails.
    let fit_params: &[u8] = b"#!/bin/sh
while [ $# -gt 0 ]; do [ \"$1\" = -m ] && model=\"$2\"; shift; done
case \"$model\" in *-00001-of-00002.gguf) ;; *) exit 1 ;; esac
[ -e \"${model%-00001-of-00002.gguf}-00002-of-00002.gguf\" ] || exit 1
echo 'Host 1 2048 512'
";
    let server = engine_server_from(
        metadata_gguf(2048),
        &[("llama-fit-params", fit_params)],
        |_| {},
    )
    .await;
    install_llama(&server).await;
    let mut parts = Vec::new();
    for part in 1..=2 {
        let name = format!("Pair-Q4_0-{part:05}-of-00002.gguf");
        let (status, uploaded) = upload_file(&server, &name, &split_part(part, 2)).await;
        assert_eq!(status, StatusCode::OK, "{uploaded}");
        parts.push(uploaded["artifact"].as_str().unwrap().to_owned());
    }
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"parts": parts, "policy": "on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let id = added["model"]["id"].as_str().unwrap();
    let (status, fit) = server
        .json(
            Method::GET,
            &format!("/v1/models/{id}/fit"),
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{fit}");
    assert_eq!(fit["source"], "llama-fit-params", "{fit}");
    assert_eq!(fit["devices"][0]["device"], "Host");
}

#[cfg(unix)]
#[tokio::test]
async fn linked_split_models_find_their_parts_and_projector_in_place() {
    let imports = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(imports.path()).unwrap();
    let server = engine_server_with(|config| config["import_roots"] = json!([root])).await;
    install_llama(&server).await;
    let folder = root.join("models--acme--Vision-GGUF/snapshots/abc123");
    let blobs = root.join("models--acme--Vision-GGUF/blobs");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&blobs).unwrap();
    let parts: Vec<Vec<u8>> = (1..=2).map(|part| split_part(part, 2)).collect();
    for (index, bytes) in parts.iter().enumerate() {
        let blob = blobs.join(digest(bytes));
        std::fs::write(&blob, bytes).unwrap();
        std::os::unix::fs::symlink(
            &blob,
            folder.join(format!("Vision-Q8_0-{:05}-of-00002.gguf", index + 1)),
        )
        .unwrap();
    }
    let projector = folder.join("mmproj-Vision-F16.gguf");
    std::fs::write(&projector, projector_gguf()).unwrap();
    let missing = root.join("missing");
    std::fs::create_dir(&missing).unwrap();
    std::fs::write(missing.join("Gone-00001-of-00002.gguf"), &parts[0]).unwrap();

    let (status, refused) = server
        .post(
            "juiced/library/import-path",
            json!({"path": missing.join("Gone-00001-of-00002.gguf"), "mode": "link"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "split_part_missing");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Gone-00002-of-00002.gguf"),
        "{refused}"
    );
    let (status, refused) = server
        .post(
            "juiced/library/import-path",
            json!({"path": folder, "mode": "copy"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "split_copy_unsupported");

    let first = folder.join("Vision-Q8_0-00001-of-00002.gguf");
    let second = folder.join("Vision-Q8_0-00002-of-00002.gguf");
    for path in [folder.clone(), second.clone()] {
        let (status, linked) = server
            .post(
                "juiced/library/import-path",
                json!({"path": path, "mode": "link"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{linked}");
        assert_eq!(linked["role"], "model");
        assert_eq!(linked["bytes"], parts[0].len() + parts[1].len());
        assert_eq!(linked["parts"].as_array().unwrap().len(), 2);
        assert_eq!(linked["add"], json!({"path": first, "id": "Vision-Q8_0"}));
        assert_eq!(
            linked["projectors"],
            json!([{"name": "mmproj-Vision-F16.gguf", "path": projector, "bytes": projector_gguf().len()}])
        );
    }
    let (status, linked) = server
        .post(
            "juiced/library/import-path",
            json!({"path": projector, "mode": "link"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{linked}");
    assert_eq!(linked["role"], "projector");
    assert_eq!(linked["add"], Value::Null);

    for (body, code) in [
        (json!({"path": projector}), "projector_needs_model"),
        (
            json!({"path": first, "projector": second}),
            "projector_invalid",
        ),
    ] {
        let (status, refused) = server.post("juiced/models/add", body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {refused}"
        );
        assert_eq!(refused["error"]["code"], code, "{body}");
    }
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"path": first, "projector": projector, "id": "Vision-Q8_0", "policy": "on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert!(
        has_pair(
            &added["execution_profile"]["args"],
            "--mmproj",
            "{member:mmproj}"
        ),
        "{added}"
    );
    assert!(
        added["estimate"]["breakdown"]["projector_bytes"]
            .as_u64()
            .is_some_and(|bytes| bytes > projector_gguf().len() as u64),
        "{added}"
    );
    assert_eq!(
        added["estimate"]["breakdown"]["weights_bytes"],
        parts[0].len() + parts[1].len(),
        "{added}"
    );
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&server.config_path).unwrap()).unwrap();
    let model = saved["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "Vision-Q8_0")
        .unwrap();
    assert_eq!(model["model_file"], json!(first));
    assert_eq!(
        model["companions"],
        json!([
            {"name": "part-00002-of-00002.gguf", "role": "weight-shard", "path": second},
            {"name": "mmproj", "role": "projector", "path": projector},
        ])
    );
    chat(&server, "Vision-Q8_0").await;
    assert_eq!(
        launched(&server, "--model").as_deref(),
        first.to_str(),
        "the first part launches from its folder"
    );
    assert_eq!(launched(&server, "--mmproj").as_deref(), projector.to_str());

    std::fs::remove_file(&second).unwrap();
    let (status, refused) = server
        .post("juiced/models/add", json!({"path": first, "id": "again"}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "split_part_missing");
}

/// Part 1 of a split model with a per-layer embedding table, whose part 2 is published as a
/// separate table file.
fn table_model_part() -> Vec<u8> {
    use support::gguf::Entry::*;
    support::gguf::build(&[
        ("general.architecture", Text("llama")),
        ("llama.context_length", U32(2048)),
        ("llama.block_count", U32(2)),
        ("llama.embedding_length", U32(64)),
        ("llama.attention.head_count", U32(4)),
        ("llama.attention.head_count_kv", U32(2)),
        ("llama.attention.key_length", U32(16)),
        ("llama.attention.value_length", U32(16)),
        ("llama.vocab_size", U32(1000)),
        ("llama.ple.embedding_length", U32(16)),
        ("split.no", U32(0)),
        ("split.count", U32(2)),
    ])
}

#[tokio::test]
async fn a_linked_split_with_a_separate_table_launches_with_it() {
    let imports = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(imports.path()).unwrap();
    let server = engine_server_with(|config| config["import_roots"] = json!([root])).await;
    install_llama(&server).await;
    let folder = root.join("ista");
    std::fs::create_dir_all(folder.join("ngram")).unwrap();
    let first = folder.join("Table-IQ3_S-00001-of-00002.gguf");
    std::fs::write(&first, table_model_part()).unwrap();
    let table = folder.join("ngram/Table-ngram-Q8_0.gguf");
    std::fs::write(&table, split_part(2, 2)).unwrap();
    let wrong_count = folder.join("ngram/Other-ngram.gguf");
    std::fs::write(&wrong_count, split_part(2, 3)).unwrap();

    let (status, refused) = server
        .post("juiced/models/add", json!({"path": first, "id": "missing"}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["error"]["code"], "split_part_missing");
    for (candidate, code) in [(&first, "table_invalid"), (&wrong_count, "table_mismatch")] {
        let (status, refused) = server
            .post(
                "juiced/models/add",
                json!({"path": first, "table": candidate, "id": "refused"}),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["error"]["code"], code, "{refused}");
    }
    let (status, refused) = server
        .post(
            "juiced/models/add",
            json!({"path": first, "table": table, "id": "ik", "engine": "ik_llama.cpp"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"]["code"], "engine_table_unsupported",
        "{refused}"
    );
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"path": first, "table": table, "id": "Table-IQ3_S", "policy": "on-demand"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert!(
        has_pair(&added["execution_profile"]["args"], "--ple", "{member:ple}"),
        "{added}"
    );
    assert_eq!(
        added["estimate"]["file_bytes"],
        table_model_part().len() + split_part(2, 2).len(),
        "{added}"
    );
    let saved: Value =
        serde_json::from_slice(&std::fs::read(&server.config_path).unwrap()).unwrap();
    let model = saved["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == "Table-IQ3_S")
        .unwrap();
    assert_eq!(
        model["companions"],
        json!([{"name": "ple", "role": "external-tensor", "path": table}])
    );
    chat(&server, "Table-IQ3_S").await;
    assert_eq!(launched(&server, "--model").as_deref(), first.to_str());
    assert_eq!(launched(&server, "--ple").as_deref(), table.to_str());
    assert_eq!(
        launched(&server, "--override-tensor"),
        None,
        "llama.cpp places the table itself"
    );
}

/// Writes `models--owner--name` with content-addressed blobs behind snapshot links, the
/// layout `huggingface_hub` leaves behind.
fn cache_repo(hub: &Path, repo: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let directory = hub.join(format!("models--{}", repo.replace('/', "--")));
    let snapshot = directory
        .join("snapshots")
        .join("0123456789abcdef0123456789abcdef01234567");
    std::fs::create_dir_all(directory.join("blobs")).unwrap();
    std::fs::create_dir_all(&snapshot).unwrap();
    for (name, bytes) in files {
        let blob = directory.join("blobs").join(digest(bytes));
        std::fs::write(&blob, bytes).unwrap();
        std::os::unix::fs::symlink(
            format!("../../blobs/{}", digest(bytes)),
            snapshot.join(name),
        )
        .unwrap();
    }
    snapshot
}

async fn model(server: &Server, id: &str) -> Option<Value> {
    server.get("juiced/catalog").await["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == id)
        .cloned()
}

async fn wait_for_model(server: &Server, id: &str) -> Value {
    for _ in 0..200 {
        if let Some(model) = model(server, id).await {
            return model;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{id} was not registered");
}

fn local_quant<'a>(inventory: &'a Value, group: &str, label: &str) -> &'a Value {
    inventory["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == group)
        .and_then(|entry| {
            entry["quants"]
                .as_array()
                .unwrap()
                .iter()
                .find(|quant| quant["label"] == label)
        })
        .unwrap_or_else(|| panic!("{group} {label} missing from {inventory}"))
}

fn t5_encoder() -> Vec<u8> {
    use support::gguf::Entry::*;
    support::gguf::build(&[("general.architecture", Text("t5encoder"))])
}

#[tokio::test]
async fn model_files_on_disk_become_disabled_models_once_and_bad_files_stay_files() {
    let mut server = engine_server().await;
    let hub = server.directory.path().join("huggingface/hub");
    let snapshot = cache_repo(
        &hub,
        "acme/Tiny-GGUF",
        &[
            ("Tiny-Q4_K_M.gguf", metadata_gguf(2048)),
            ("Tiny-Q8_0.gguf", metadata_gguf(4096)),
            ("mmproj-Tiny-F16.gguf", projector_gguf()),
            ("Tiny-Q2_K.gguf", b"not a model file".to_vec()),
            ("Tiny-Q6_K-00001-of-00002.gguf", split_part(1, 2)),
        ],
    );
    cache_repo(
        &hub,
        "acme/Encoder-GGUF",
        &[("flan-encoder-Q8_0.gguf", t5_encoder())],
    );
    cache_repo(
        &hub,
        "other/Tiny-Copy-GGUF",
        &[("Tiny-Q8_0.gguf", metadata_gguf(1024))],
    );
    server.server.restart().await;

    // Without an engine nothing registers, and the listing says why.
    let mut waiting = Value::Null;
    for _ in 0..200 {
        waiting = server.get("juiced/library/local?fresh=true").await;
        if local_quant(&waiting, "Tiny-GGUF", "Q8_0")["install"]["state"] == "failed" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let install = &local_quant(&waiting, "Tiny-GGUF", "Q8_0")["install"];
    assert_eq!(install["error"], "engine_not_installed", "{waiting}");
    assert!(model(&server, "Tiny-Q8_0").await.is_none());

    // A model that already uses one of the files, with a policy of its own.
    let worker = binary("juiced-test-worker", "JUICED_TEST_WORKER");
    let (status, kept) = server
        .post(
            "models/register",
            json!({
                "id":"kept","model_file":snapshot.join("Tiny-Q4_K_M.gguf"),"command":worker,
                "args":["--port","{port}","--model","{model}"],"resident_bytes":64,
                "max_inflight":1,"operations":["chat/completions"],"policy":"disabled","revision":0,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    let (status, kept) = server
        .post(
            "juiced/policy",
            json!({"model":"kept","policy":"on-demand","expected_revision":kept["revision"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");

    // Installing the engine retries on its own; each unused quant registers once, Disabled.
    install_llama(&server).await;
    let q8 = wait_for_model(&server, "Tiny-Q8_0").await;
    assert_eq!(q8["policy"], "disabled");
    assert_eq!(q8["loaded"], false);
    let ids = |catalog: &Value| -> Vec<String> {
        let mut ids: Vec<String> = catalog["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["id"].as_str().unwrap().to_owned())
            .collect();
        ids.sort();
        ids
    };
    // Two files propose the same name; the second gets a suffix.
    let expected = ["Tiny-Q8_0", "Tiny-Q8_0-2", "kept"];
    let mut registered = Vec::new();
    for _ in 0..200 {
        registered = ids(&server.get("juiced/catalog").await);
        if registered.len() == expected.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(registered, expected);
    let existing = model(&server, "kept").await.unwrap();
    assert_eq!(
        existing["policy"], "on-demand",
        "an existing model keeps its policy"
    );
    assert_eq!(
        existing["revision"], kept["revision"],
        "and is not rewritten"
    );

    let listed = server.get("juiced/library/local?fresh=true").await;
    assert_eq!(
        local_quant(&listed, "Tiny-Copy-GGUF", "Q8_0")["used_by"],
        json!(["Tiny-Q8_0"])
    );
    assert_eq!(
        local_quant(&listed, "Tiny-GGUF", "Q8_0")["used_by"],
        json!(["Tiny-Q8_0-2"])
    );
    assert_eq!(
        local_quant(&listed, "Tiny-GGUF", "Q4_K_M")["used_by"],
        json!(["kept"])
    );
    assert!(local_quant(&listed, "Tiny-GGUF", "Q8_0")["install"].is_null());
    let broken = &local_quant(&listed, "Tiny-GGUF", "Q2_K")["install"];
    assert_eq!(broken["state"], "unusable", "{listed}");
    let partial = local_quant(&listed, "Tiny-GGUF", "Q6_K");
    assert_eq!(partial["complete"], false);
    assert!(
        partial["install"].is_null(),
        "a partial quant is never registered"
    );
    let encoder = &local_quant(&listed, "Encoder-GGUF", "Q8_0")["install"];
    assert_eq!(encoder["error"], "companion_file", "{listed}");
    let storage = server.get("juiced/storage").await;
    let noted = storage["unreferenced"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["title"] == "flan-encoder-Q8_0.gguf")
        .unwrap_or_else(|| panic!("{storage}"));
    assert!(
        noted["note"].as_str().unwrap().contains("not a model"),
        "{noted}"
    );

    // Another start and more scans change nothing.
    server.server.restart().await;
    for _ in 0..3 {
        server.get("juiced/library/local?fresh=true").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(ids(&server.get("juiced/catalog").await), expected);
    assert_eq!(
        wait_for_model(&server, "Tiny-Q8_0").await["policy"],
        "disabled"
    );
    assert_eq!(wait_for_model(&server, "kept").await["policy"], "on-demand");
    assert!(snapshot.join("Tiny-Q8_0.gguf").exists());
}

#[tokio::test]
async fn remove_deletes_only_this_models_files_and_refuses_with_a_reason() {
    let library = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let roots = json!([library.path(), shared.path()]);
    let mut server = engine_server_with(|config| config["import_roots"] = roots).await;
    install_llama(&server).await;
    let owned = cache_repo(
        &server.directory.path().join("huggingface/hub"),
        "acme/Tiny-GGUF",
        &[
            ("Tiny-Q4_K_M.gguf", metadata_gguf(2048)),
            ("Tiny-Q8_0.gguf", metadata_gguf(4096)),
        ],
    );
    let mounted = library.path().join("huggingface/hub");
    let locked = cache_repo(
        &mounted,
        "acme/Locked-GGUF",
        &[("Locked-Q4_0.gguf", metadata_gguf(1024))],
    );
    let foreign = cache_repo(
        &shared.path().join("huggingface/hub"),
        "acme/Foreign-GGUF",
        &[("Foreign-Q4_0.gguf", metadata_gguf(512))],
    );
    let pair = cache_repo(
        &server.directory.path().join("huggingface/hub"),
        "acme/Pair-GGUF",
        &[
            ("Pair-Q4_0.gguf", metadata_gguf(1536)),
            ("Pair-Q8_0.gguf", metadata_gguf(3072)),
        ],
    );
    std::fs::write(shared.path().join("Linked-Q5_0.gguf"), metadata_gguf(8192)).unwrap();
    let mut mode = std::fs::metadata(&mounted).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o555);
    std::fs::set_permissions(&mounted, mode.clone()).unwrap();
    let probe = mounted.join(".probe");
    let read_only_enforced = std::fs::write(&probe, b"").is_err();
    let _ = std::fs::remove_file(probe);
    server.server.restart().await;
    for id in [
        "Tiny-Q4_K_M",
        "Tiny-Q8_0",
        "Locked-Q4_0",
        "Foreign-Q4_0",
        "Pair-Q4_0",
        "Pair-Q8_0",
    ] {
        assert_eq!(wait_for_model(&server, id).await["policy"], "disabled");
    }
    let plan = |id: &'static str| {
        let server = &server;
        async move {
            server
                .get(&format!("juiced/models/removal?model={id}"))
                .await
        }
    };
    let remove = |id: &'static str, revision: u64| {
        let server = &server;
        async move {
            server
                .post(
                    "juiced/models/remove",
                    json!({"model": id, "expected_revision": revision}),
                )
                .await
        }
    };
    let revision = |model: &Value| model["revision"].as_u64().unwrap();

    for prefix in PREFIXES {
        for key in [None, Some(CLIENT_KEY)] {
            let (status, _) = server
                .json(
                    Method::GET,
                    &format!("{prefix}/juiced/models/removal?model=Tiny-Q8_0"),
                    None,
                    key,
                )
                .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{prefix}");
            let (status, _) = server
                .json(
                    Method::POST,
                    &format!("{prefix}/juiced/models/remove"),
                    Some(json!({"model":"Tiny-Q8_0","expected_revision":0})),
                    key,
                )
                .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{prefix}");
            let (status, _) = server
                .json(
                    Method::POST,
                    &format!("{prefix}/juiced/models/removal"),
                    Some(json!({"models":["Tiny-Q8_0"]})),
                    key,
                )
                .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{prefix}");
        }
    }

    // A read-only folder: nothing is removed, and the reason names the file and folder.
    if read_only_enforced {
        let refused = plan("Locked-Q4_0").await;
        assert_eq!(refused["removable"], false, "{refused}");
        assert_eq!(refused["refusal"]["code"], "model_files_read_only");
        let current = model(&server, "Locked-Q4_0").await.unwrap();
        let (status, error) = remove("Locked-Q4_0", revision(&current)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{error}");
        assert_eq!(error["error"]["code"], "model_files_read_only");
        assert!(
            error["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Locked-Q4_0.gguf")
        );
        assert!(model(&server, "Locked-Q4_0").await.is_some());
        assert!(locked.join("Locked-Q4_0.gguf").exists());
    }

    // A cache Juiced doesn't own: same refusal, another reason.
    let refused = plan("Foreign-Q4_0").await;
    assert_eq!(
        refused["refusal"]["code"], "model_files_not_owned",
        "{refused}"
    );
    let current = model(&server, "Foreign-Q4_0").await.unwrap();
    let (status, error) = remove("Foreign-Q4_0", revision(&current)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "model_files_not_owned");
    assert!(foreign.join("Foreign-Q4_0.gguf").exists());

    // A loaded model: the preview says it is unloaded first; a stale revision changes nothing.
    let current = model(&server, "Tiny-Q4_K_M").await.unwrap();
    let (status, enabled) = server
        .post(
            "juiced/policy",
            json!({"model":"Tiny-Q4_K_M","policy":"on-demand","expected_revision":revision(&current)}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    let (status, loaded) = server.post("load", json!({"model":"Tiny-Q4_K_M"})).await;
    assert_eq!(status, StatusCode::OK, "{loaded}");
    let ready = plan("Tiny-Q4_K_M").await;
    assert_eq!(ready["removable"], true, "{ready}");
    assert_eq!(ready["unload"], true, "{ready}");
    let size = metadata_gguf(2048).len() as u64;
    assert_eq!(ready["freed_bytes"], size);
    assert_eq!(ready["deletes"][0]["name"], "Tiny-Q4_K_M.gguf");
    let (status, error) = remove("Tiny-Q4_K_M", 0).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "revision_conflict");
    let still = model(&server, "Tiny-Q4_K_M").await.unwrap();
    assert_eq!(still["loaded"], true, "{still}");
    assert_eq!(still["policy"], "on-demand");

    // One call disables, unloads, removes and deletes, and the model stays gone.
    let (status, removed) = remove("Tiny-Q4_K_M", ready["revision"].as_u64().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["unloaded"], true, "{removed}");
    assert_eq!(removed["freed_bytes"], size);
    assert_eq!(removed["deleted"], json!(["Tiny-Q4_K_M.gguf"]));
    assert!(!owned.join("Tiny-Q4_K_M.gguf").exists());
    assert!(owned.join("Tiny-Q8_0.gguf").exists());
    server.get("juiced/library/local?fresh=true").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(model(&server, "Tiny-Q4_K_M").await.is_none());

    // A file another model uses stays, and says so.
    let worker = binary("juiced-test-worker", "JUICED_TEST_WORKER");
    let (status, twin) = server
        .post(
            "models/register",
            json!({
                "id":"twin","model_file":owned.join("Tiny-Q8_0.gguf"),"command":worker,
                "args":["--port","{port}","--model","{model}"],"resident_bytes":64,
                "max_inflight":1,"operations":["chat/completions"],"policy":"disabled","revision":0,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{twin}");
    let shared_plan = plan("Tiny-Q8_0").await;
    assert_eq!(shared_plan["removable"], true, "{shared_plan}");
    assert_eq!(shared_plan["freed_bytes"], 0);
    assert_eq!(shared_plan["keeps"][0]["reason"], "shared");
    assert_eq!(shared_plan["keeps"][0]["used_by"], json!(["twin"]));
    let (status, removed) = remove("Tiny-Q8_0", shared_plan["revision"].as_u64().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["freed_bytes"], 0);
    assert_eq!(removed["kept"][0]["reason"], "shared");
    assert!(owned.join("Tiny-Q8_0.gguf").exists());
    assert!(model(&server, "twin").await.is_some());
    server.get("juiced/library/local?fresh=true").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        model(&server, "Tiny-Q8_0").await.is_none(),
        "the file still has a model, so it is not registered again"
    );
    let last = plan("twin").await;
    assert_eq!(
        last["freed_bytes"],
        metadata_gguf(4096).len() as u64,
        "{last}"
    );
    let (status, removed) = remove("twin", last["revision"].as_u64().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(!owned.join("Tiny-Q8_0.gguf").exists());

    // A linked file is unlinked and stays where it is.
    let linked = shared.path().join("Linked-Q5_0.gguf");
    let (status, added) = server
        .post("juiced/models/add", json!({"path": linked, "id": "linked"}))
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let unlink = plan("linked").await;
    assert_eq!(unlink["removable"], true, "{unlink}");
    assert_eq!(unlink["keeps"][0]["reason"], "linked");
    let (status, removed) = remove("linked", unlink["revision"].as_u64().unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["kept"][0]["reason"], "linked");
    assert!(linked.exists());
    assert!(model(&server, "linked").await.is_none());

    // Several at once: files they share only with each other go, a refused one stays.
    let worker = binary("juiced-test-worker", "JUICED_TEST_WORKER");
    let (status, twin) = server
        .post(
            "models/register",
            json!({
                "id":"pair-twin","model_file":pair.join("Pair-Q8_0.gguf"),"command":worker,
                "args":["--port","{port}","--model","{model}"],"resident_bytes":64,
                "max_inflight":1,"operations":["chat/completions"],"policy":"disabled","revision":0,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{twin}");
    let names = ["Pair-Q4_0", "Pair-Q8_0", "pair-twin", "Foreign-Q4_0"];
    let (status, preview) = server
        .post("juiced/models/removal", json!({ "models": names }))
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["removable"], 3, "{preview}");
    assert_eq!(
        preview["freed_bytes"],
        (metadata_gguf(1536).len() + metadata_gguf(3072).len()) as u64
    );
    assert_eq!(preview["keeps"], json!([]), "shared only within the set");
    assert_eq!(
        preview["models"][3]["refusal"]["code"],
        "model_files_not_owned"
    );
    let requests: Vec<Value> = preview["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| json!({"model": row["model"], "expected_revision": row["revision"]}))
        .collect();
    let (status, removed) = server
        .post("juiced/models/remove", json!({ "models": requests }))
        .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["removed"], 3, "{removed}");
    assert_eq!(removed["models"][3]["removed"], false);
    assert_eq!(
        removed["models"][3]["refusal"]["code"],
        "model_files_not_owned"
    );
    assert!(!pair.join("Pair-Q4_0.gguf").exists());
    assert!(!pair.join("Pair-Q8_0.gguf").exists());
    assert!(foreign.join("Foreign-Q4_0.gguf").exists());
    for id in ["Pair-Q4_0", "Pair-Q8_0", "pair-twin"] {
        assert!(model(&server, id).await.is_none(), "{id}");
    }
    let (status, invalid) = server
        .post(
            "juiced/models/removal",
            json!({"models": ["Foreign-Q4_0", "Foreign-Q4_0"]}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");

    let (status, missing) = server
        .json(
            Method::GET,
            "/v1/juiced/models/removal?model=absent",
            None,
            Some(ADMIN_KEY),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    mode.set_mode(0o755);
    std::fs::set_permissions(&mounted, mode).unwrap();
}

/// Bytes the service process has read from files since it started.
fn service_read_bytes(server: &Server) -> u64 {
    std::fs::read_to_string(format!("/proc/{}/io", server.pid()))
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn adding_stored_files_reads_each_of_them_once() {
    const PART: usize = 16 * 1024 * 1024;
    let server = engine_server_with(|config| {
        config["upload_max_bytes"] = json!(PART);
    })
    .await;
    install_llama(&server).await;
    let padded = |mut bytes: Vec<u8>, fill: u8| {
        bytes.resize(PART, fill);
        bytes
    };
    let upload = async |name: &str, bytes: Vec<u8>| {
        let (status, uploaded) = upload_file(&server, name, &bytes).await;
        assert_eq!(status, StatusCode::OK, "{uploaded}");
        uploaded["artifact"].as_str().unwrap().to_owned()
    };
    // The first add reads the engine's own files; later ones reuse those digests.
    let warm = upload("Warm-Q4_0.gguf", metadata_gguf(1024)).await;
    let (status, added) = server
        .post("juiced/models/add", json!({"artifact": warm}))
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");

    let single = upload("Single-Q4_0.gguf", padded(metadata_gguf(4096), 1)).await;
    let before = service_read_bytes(&server);
    let (status, added) = server
        .post("juiced/models/add", json!({"artifact": single}))
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let read = service_read_bytes(&server) - before;
    assert!(
        (PART as u64..2 * PART as u64).contains(&read),
        "adding one file read {read} bytes"
    );

    let mut parts = Vec::new();
    for part in 1..=2 {
        let name = format!("Split-Q4_0-{part:05}-of-00002.gguf");
        parts.push(upload(&name, padded(split_part(part, 2), part as u8 + 1)).await);
    }
    let before = service_read_bytes(&server);
    let (status, added) = server
        .post("juiced/models/add", json!({"parts": parts}))
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let read = service_read_bytes(&server) - before;
    assert!(
        (2 * PART as u64..3 * PART as u64).contains(&read),
        "adding two parts read {read} bytes"
    );
}

async fn timed_post(server: &Server, suffix: &str, body: Value) -> (StatusCode, Value, Duration) {
    let started = std::time::Instant::now();
    let response = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(1800))
        .build()
        .unwrap()
        .post(format!("{}/v1/{suffix}", server.base))
        .bearer_auth(ADMIN_KEY)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let value = response.json().await.unwrap_or(Value::Null);
    (status, value, started.elapsed())
}

async fn copied_artifact(server: &Server, path: &Path) -> String {
    let (status, copied, _) = timed_post(
        server,
        "juiced/library/import-path",
        json!({"path":path,"mode":"copy"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let id = copied["job"]["id"].as_str().unwrap().to_owned();
    loop {
        let job = server.get(&format!("juiced/artifacts/jobs/{id}")).await;
        if job["state"] == "complete" {
            return job["artifact"].as_str().unwrap().to_owned();
        }
        assert_ne!(job["state"], "failed", "{job}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn uploaded_artifact(server: &Server, path: &Path) -> String {
    let file = tokio::fs::File::open(path).await.unwrap();
    let size = file.metadata().await.unwrap().len();
    let uploaded: Value = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(1800))
        .build()
        .unwrap()
        .post(format!(
            "{}/v1/juiced/library/upload?filename={}&size={size}",
            server.base,
            path.file_name().unwrap().to_str().unwrap()
        ))
        .bearer_auth(ADMIN_KEY)
        .header("content-type", "application/octet-stream")
        .header("content-length", size)
        .body(reqwest::Body::from(file))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    uploaded["artifact"]
        .as_str()
        .unwrap_or_else(|| panic!("{uploaded}"))
        .to_owned()
}

fn sparse_model(path: &Path, header: &[u8], bytes: u64) {
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(header).unwrap();
    file.set_len(bytes).unwrap();
}

#[tokio::test]
#[ignore = "requires JUICED_TEST_LARGE_MODEL_BYTES; prints how long add, restart and load take for large stored, split and linked models"]
async fn large_model_add_restart_and_load_timings() {
    let bytes: u64 = std::env::var("JUICED_TEST_LARGE_MODEL_BYTES")
        .unwrap()
        .parse()
        .unwrap();
    let imports = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(imports.path()).unwrap();
    let import_root = root.clone();
    let mut server = engine_server_with(move |config| {
        config["import_roots"] = json!([import_root]);
        config["resident_budget_bytes"] = json!(1u64 << 40);
        config["upload_max_bytes"] = json!(1u64 << 40);
        config["startup_timeout_ms"] = json!(600_000);
        config["request_timeout_ms"] = json!(600_000);
    })
    .await;
    install_llama(&server).await;
    let gib = bytes as f64 / (1u64 << 30) as f64;
    let report = |step: &str, elapsed: Duration| {
        println!(
            "timing {step}: {:.2} s ({:.2} s/GiB)",
            elapsed.as_secs_f64(),
            elapsed.as_secs_f64() / gib
        );
    };

    sparse_model(&root.join("Stored-Q4_0.gguf"), &metadata_gguf(2048), bytes);
    for part in 1..=2 {
        sparse_model(
            &root.join(format!("Split-Q4_0-{part:05}-of-00002.gguf")),
            &split_part(part, 2),
            bytes / 2,
        );
    }
    sparse_model(&root.join("Linked-Q4_0.gguf"), &metadata_gguf(4096), bytes);

    let stored = copied_artifact(&server, &root.join("Stored-Q4_0.gguf")).await;
    let mut parts = Vec::new();
    for part in 1..=2 {
        parts.push(
            uploaded_artifact(
                &server,
                &root.join(format!("Split-Q4_0-{part:05}-of-00002.gguf")),
            )
            .await,
        );
    }
    for (step, body) in [
        (
            "add stored",
            json!({"artifact":stored,"id":"stored","policy":"on-demand"}),
        ),
        (
            "add split",
            json!({"parts":parts,"id":"split","policy":"on-demand"}),
        ),
        (
            "add linked",
            json!({"path":root.join("Linked-Q4_0.gguf"),"id":"linked","policy":"on-demand"}),
        ),
    ] {
        let (status, added, elapsed) = timed_post(&server, "juiced/models/add", body).await;
        assert_eq!(status, StatusCode::OK, "{step}: {added}");
        report(step, elapsed);
    }
    for round in ["first", "second"] {
        for model in ["stored", "split", "linked"] {
            let (status, loaded, elapsed) =
                timed_post(&server, "load", json!({"model":model})).await;
            assert_eq!(status, StatusCode::OK, "{model}: {loaded}");
            report(&format!("{round} load {model}"), elapsed);
            let (status, unloaded, _) = timed_post(&server, "unload", json!({"model":model})).await;
            assert_eq!(status, StatusCode::OK, "{model}: {unloaded}");
        }
    }
    let started = std::time::Instant::now();
    server.server.restart().await;
    report("restart", started.elapsed());
    for model in ["stored", "split", "linked"] {
        let (status, loaded, elapsed) = timed_post(&server, "load", json!({"model":model})).await;
        assert_eq!(status, StatusCode::OK, "{model}: {loaded}");
        report(&format!("load {model} after restart"), elapsed);
    }
}

/// Restarts as a later version of Juiced that pins `new` where this one pins `old`.
async fn restart_as(server: &mut EngineServer, old: &str, new: &str, updates: &str) {
    server.server.stop();
    server
        .server
        .set_environment("JUICED_TEST_ENGINE_PIN", format!("{old}>{new}"));
    server
        .server
        .set_environment("JUICED_ENGINE_UPDATES", updates);
    server.server.start().await;
}

/// The job a restarted service starts on its own.
async fn wait_for_update(server: &Server) -> Value {
    for _ in 0..600 {
        let document = engines(server, "/v1").await;
        if let Some(id) = document["jobs"][0]["id"].as_str() {
            return wait_for_job(server, id).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no engine update started");
}

async fn installed_tags(server: &Server) -> Vec<String> {
    engines(server, "/v1").await["installed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["release"]["tag"].as_str().unwrap().to_owned())
        .collect()
}

/// The automatic model check can hold a worker briefly after it loads.
async fn post_once_idle(server: &Server, path: &str, body: Value) {
    for attempt in 0.. {
        let (status, reply) = server.post(path, body.clone()).await;
        if status == StatusCode::OK {
            return;
        }
        let busy = reply["error"]["code"] == "worker_busy";
        assert!(busy && attempt < 100, "{path} {status}: {reply}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn updating_juiced_installs_its_engine_build_and_moves_the_models() {
    let mut server = engine_server().await;
    install_llama(&server).await;
    let old = row(&engines(&server, "/v1").await, "llama.cpp", "cpu")["installed_package"].clone();
    let artifact = pull_weights(&server).await;
    for (id, policy) in [("user.fixture", "on-demand"), ("user.hot", "hot")] {
        let (status, added) = server
            .post(
                "juiced/models/add",
                json!({"artifact":artifact,"id":id,"policy":policy}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{added}");
    }

    restart_as(&mut server, LLAMA_CPU_TAG, LLAMA_NEWER_TAG, "auto").await;
    let job = wait_for_update(&server).await;
    assert_eq!(job["state"], "complete", "{job}");
    assert_eq!(job["tag"], LLAMA_NEWER_TAG);
    assert_eq!(job["asset"], LLAMA_NEWER_ASSET);
    assert_eq!(
        job["moved_models"],
        json!(["user.fixture", "user.hot"]),
        "{job}"
    );
    assert_eq!(job["skipped_models"], json!([]), "{job}");
    assert_eq!(job["restart_failed_models"], json!([]), "{job}");
    let newer = job["package"].clone();
    assert_ne!(newer, old);
    let hot = server.get("models/user.hot/runtime").await;
    assert_eq!(hot["current"], newer);
    assert_eq!(hot["policy"], "hot");
    assert_eq!(hot["worker_in_use"], true, "{hot}");

    let document = engines(&server, "/v1").await;
    assert_eq!(
        row(&document, "llama.cpp", "cpu")["installed_package"],
        newer
    );
    let models = |package: &Value| {
        document["installed"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["package"] == *package)
            .unwrap()["models"]
            .clone()
    };
    assert_eq!(models(&newer)[0]["model"], "user.fixture");
    assert_eq!(
        models(&old),
        json!([
            {"model": "user.fixture", "selection": "previous"},
            {"model": "user.hot", "selection": "previous"}
        ])
    );
    chat(&server, "user.fixture").await;

    let fixture = server.get("models/user.fixture/runtime").await;
    post_once_idle(&server, "unload", json!({"model":"user.fixture"})).await;
    post_once_idle(
        &server,
        "models/user.fixture/runtime",
        json!({"expected_revision":fixture["revision"],"change":{"action":"rollback"}}),
    )
    .await;
    server.server.restart().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let fixture = server.get("models/user.fixture/runtime").await;
    assert_eq!(fixture["current"], old, "a rollback survives a restart");

    // An update that stopped before it moved this model leaves no trace of the new build in it.
    server.server.stop();
    let path = server.directory.path().join("config.json");
    let mut config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for model in config["models"].as_array_mut().unwrap() {
        if model["id"] == "user.fixture" {
            model["execution_profile"]
                .as_object_mut()
                .unwrap()
                .remove("previous_runtime_package")
                .unwrap();
        }
    }
    std::fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
    server.server.start().await;
    for attempt in 0.. {
        // Reading a model while the update moves it answers 409 `model_replaced`.
        let (status, fixture) = server
            .json(
                Method::GET,
                "/v1/models/user.fixture/runtime",
                None,
                Some(ADMIN_KEY),
            )
            .await;
        if status.is_success() && fixture["current"] == newer {
            break;
        }
        assert!(
            status.is_success() || fixture["error"]["code"] == "model_replaced",
            "{status}: {fixture}"
        );
        assert!(attempt < 200, "{fixture}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut removal = json!({"engine":"llama.cpp","backend":"cpu","package":old});
    let (status, refused) = server.post("juiced/engines/remove", removal.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "engine_in_use");
    let hot = server.get("models/user.hot/runtime").await;
    removal["drop_rollback"] = json!(true);
    let (status, removed) = server.post("juiced/engines/remove", removal).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["removed_packages"], json!([old]));
    let kept = server.get("models/user.hot/runtime").await;
    assert_eq!(kept["previous"], Value::Null);
    assert_eq!(kept["current"], newer);
    assert_eq!(kept["worker_in_use"], hot["worker_in_use"], "{kept}");
    server.server.restart().await;
    assert_eq!(
        server.get("models/user.fixture/runtime").await["previous"],
        Value::Null
    );
}

#[tokio::test]
async fn a_cancelled_engine_install_leaves_nothing_and_can_start_again() {
    let server = engine_server().await;
    server.github.stalled.store(true, Ordering::Release);
    let (status, accepted) = server
        .post(
            "juiced/engines/install",
            json!({"engine":"llama.cpp","backend":"cpu","expected_generation":0}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let id = accepted["job"]["id"].as_str().unwrap().to_owned();
    for attempt in 0.. {
        let job = engines(&server, "/v1").await["jobs"][0].clone();
        if job["downloaded_bytes"].as_u64() > Some(0) {
            assert_eq!(job["cancellable"], true, "{job}");
            break;
        }
        assert!(attempt < 200, "{job}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (status, reply) = server
        .post("juiced/engines/cancel", json!({"job": id}))
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    for attempt in 0.. {
        let job = engines(&server, "/v1").await["jobs"][0].clone();
        if job["state"] == "cancelled" {
            assert_eq!(job["error"], Value::Null);
            break;
        }
        assert!(attempt < 100, "{job}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!server.directory.path().join("engine-staging").exists());
    let (status, reply) = server
        .post("juiced/engines/cancel", json!({"job": id}))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{reply}");
    assert_eq!(reply["error"]["code"], "engine_install_finishing");

    server.github.stalled.store(false, Ordering::Release);
    install_llama(&server).await;
}

#[tokio::test]
async fn a_model_set_to_hot_loads_without_a_request() {
    let server = engine_server().await;
    install_llama(&server).await;
    let artifact = pull_weights(&server).await;
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"user.fixture"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let (status, changed) = server
        .post(
            "juiced/policy",
            json!({"model":"user.fixture","policy":"hot","expected_revision":added["model"]["revision"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    for attempt in 0.. {
        let runtime = server.get("models/user.fixture/runtime").await;
        if runtime["worker_in_use"] == true {
            break;
        }
        assert!(attempt < 100, "{runtime}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_model_that_does_not_start_on_the_updated_engine_returns_to_its_build() {
    let mut server = engine_server().await;
    install_llama(&server).await;
    let old = row(&engines(&server, "/v1").await, "llama.cpp", "cpu")["installed_package"].clone();
    let artifact = pull_weights(&server).await;
    let (status, added) = server
        .post(
            "juiced/models/add",
            json!({"artifact":artifact,"id":"user.hot","policy":"hot"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");

    restart_as(&mut server, LLAMA_CPU_TAG, LLAMA_BROKEN_TAG, "auto").await;
    let job = wait_for_update(&server).await;
    assert_eq!(job["state"], "complete", "{job}");
    assert_eq!(job["moved_models"], json!([]), "{job}");
    let failed = &job["restart_failed_models"][0];
    assert_eq!(failed["model"], "user.hot", "{job}");
    assert_eq!(failed["restored"], true, "{job}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let hot = server.get("models/user.hot/runtime").await;
    assert_eq!(hot["current"], old);
    assert_eq!(hot["worker_in_use"], true, "{hot}");
    chat(&server, "user.hot").await;
}

#[tokio::test]
async fn engine_updates_can_be_left_to_the_operator_drop_unused_builds_and_never_go_back() {
    let mut server = engine_server().await;
    install_llama(&server).await;

    restart_as(&mut server, LLAMA_CPU_TAG, LLAMA_NEWER_TAG, "manual").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let document = engines(&server, "/v1").await;
    assert_eq!(document["jobs"], json!([]));
    let cpu = row(&document, "llama.cpp", "cpu");
    assert_eq!(cpu["release"], LLAMA_NEWER_TAG);
    assert_eq!(cpu["installed_package"], Value::Null);

    restart_as(&mut server, LLAMA_CPU_TAG, LLAMA_NEWER_TAG, "auto").await;
    let job = wait_for_update(&server).await;
    assert_eq!(job["state"], "complete", "{job}");
    let mut tags = installed_tags(&server).await;
    for _ in 0..100 {
        if tags.len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        tags = installed_tags(&server).await;
    }
    assert_eq!(tags, [LLAMA_NEWER_TAG]);

    server.server.stop();
    server.server.remove_environment("JUICED_TEST_ENGINE_PIN");
    server.server.start().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let document = engines(&server, "/v1").await;
    assert_eq!(document["jobs"], json!([]));
    let cpu = row(&document, "llama.cpp", "cpu");
    assert_eq!(cpu["release"], LLAMA_CPU_TAG);
    assert_eq!(cpu["installed_package"], job["package"]);
    assert_eq!(installed_tags(&server).await, [LLAMA_NEWER_TAG]);
}
