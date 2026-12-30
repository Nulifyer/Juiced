use super::*;
use crate::{
    artifacts::{ArtifactLimits, ArtifactStore},
    storage::DirectoryLease,
};
use axum::{
    Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const SPLIT_REPO: &str = "fixture/Split-GGUF";
const SINGLE_REPO: &str = "fixture/Tiny-GGUF";
const TABLE_REPO: &str = "fixture/Table-GGUF";
const MISMATCH_REPO: &str = "fixture/Mismatch-GGUF";
const BROKEN_REPO: &str = "fixture/Broken-GGUF";
/// No pipeline tag and no listing row for `kokoro`, as on the Hub: only its known layout
/// finds it.
const KOKORO_REPO: &str = "mikkoph/kokoro-onnx";
const MANY_REPO: &str = "fixture/Many-GGUF";
/// A language model beside an audio encoder whose header has no context length, as in
/// `tencent/WeMM-Embedding-Omni-0.9B-GGUF`, where the hub reports the encoder's architecture.
const COMPANION_REPO: &str = "fixture/Omni-Embedding-GGUF";
const ADAPTER_REPO: &str = "fixture/Qwen4-35B-A3B-Uncensored-GGUF";
const DRAFT_REPO: &str = "fixture/Draft-GGUF";
const TEXT_ONLY: &[&str] = &[ADAPTER_REPO, DRAFT_REPO, "fixture/umt5-xxl-encoder-gguf"];
/// A speech-recognition language model with an audio projector, as in
/// `ggml-org/Qwen3-ASR-1.7B-GGUF`: the hub tags it automatic-speech-recognition.
const ASR_REPO: &str = "fixture/Speech-ASR-GGUF";
/// Vision chat builds whose hub summary describes the projector (`clip`, no context length),
/// as in `esatapedico/Qwen3.8-27B-NVFP4-MTP-GGUF`.
const CLIP_SUMMARY_REPO: &str = "fixture/Vision-NVFP4-GGUF";
/// One LoRA adapter GGUF and nothing to run, as in `LPFchan/Qwen4-35B-A3B-Multilingual-Fix-LoRA`.
const LORA_ONLY_REPO: &str = "fixture/Multilingual-Fix-LoRA";
/// Lone files beside an incomplete series in `MANY_REPO`, more than one opening reads.
const MANY_FILES: usize = 100;

struct FakeFile {
    path: &'static str,
    bytes: Vec<u8>,
    lfs: bool,
}

struct Fake {
    repos: BTreeMap<&'static str, Vec<FakeFile>>,
    search_requests: AtomicUsize,
    info_requests: AtomicUsize,
    download_requests: AtomicUsize,
    header_requests: AtomicUsize,
    header_authorization: Mutex<Vec<String>>,
    limited: std::sync::atomic::AtomicBool,
    mode: AtomicU8,
    held: std::sync::atomic::AtomicBool,
    release: tokio::sync::Notify,
    authorization: Mutex<Vec<(String, bool)>>,
    queries: Mutex<Vec<BTreeMap<String, String>>>,
    /// Rows served in place of `listed()`.
    listing: Mutex<Option<Vec<Value>>>,
    refs_requests: AtomicUsize,
}

const NORMAL: u8 = 0;
const SLOW: u8 = 1;
const MALFORMED: u8 = 2;
const OVERSIZED: u8 = 3;
const DROP_ONCE: u8 = 4;

struct Fixture {
    fake: Arc<Fake>,
    base: reqwest::Url,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn fake_bytes(repo: &str, path: &str) -> Vec<u8> {
    repos()
        .remove(repo)
        .unwrap()
        .into_iter()
        .find(|file| file.path == path)
        .unwrap()
        .bytes
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn record(fake: &Fake, headers: &HeaderMap, api: bool) {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    fake.authorization
        .lock()
        .unwrap()
        .push((authorization, api));
}

/// The fake hub's listing, in trending order: name, downloads, pipeline tag, parameter
/// count, context length, architecture and listed files.
fn listed() -> Vec<Value> {
    let gguf = |total: u64, context: Option<u64>, architecture: &str| json!({"total": total, "context_length": context, "architecture": architecture});
    let split_files: Vec<Value> = [
        "Split-Q4_K_M-00001-of-00003.gguf",
        "Split-Q4_K_M-00002-of-00003.gguf",
        "Split-Q4_K_M-00003-of-00003.gguf",
        "Split-Q8_0-00001-of-00002.gguf",
        "Split-IQ4_NL.gguf",
        "mmproj-Split-F16.gguf",
        "Split-F16.gguf",
        "README.md",
    ]
    .iter()
    .map(|name| json!({"rfilename": name}))
    .collect();
    let mut items = vec![
        json!({"id": SPLIT_REPO, "downloads": 900, "likes": 12, "trendingScore": 50, "pipeline_tag": "text-generation", "tags": ["gguf", "license:mit"], "gguf": gguf(8_000_000_000, Some(4096), "llama"), "sha": REVISION,
               "siblings": split_files}),
        json!({"id": SINGLE_REPO, "likes": 3, "gated": "manual", "trendingScore": 40, "tags": ["gguf"], "gguf": gguf(100_000, Some(2048), "llama"), "sha": REVISION,
               "siblings": [{"rfilename": "Tiny-Q4_K_M.gguf"}]}),
        json!({"id": "not a repo id", "downloads": 1, "tags": ["gguf"]}),
        json!({"id": "fixture/Embed-GGUF", "pipeline_tag": "feature-extraction", "downloads": 5, "tags": ["gguf"], "gguf": gguf(4_000, Some(512), "bert"),
               "siblings": [{"rfilename": "Embed-Q8_0.gguf"}]}),
        json!({"id": "fixture/Image-GGUF", "downloads": 7, "pipeline_tag": "text-to-image", "tags": ["gguf"], "gguf": gguf(12_000_000_000, None, "flux"),
               "siblings": [{"rfilename": "image-Q8_0.gguf"}]}),
        json!({"id": "fixture/Adapter-Only", "downloads": 70_000, "tags": ["gguf"], "gguf": gguf(9_000_000, None, "llama"),
               "siblings": [{"rfilename": "README.md"}]}),
    ];
    for index in 1..=8 {
        items.push(json!({"id": format!("fixture/Large-{index}-GGUF"), "downloads": 100 + index, "pipeline_tag": "text-generation", "tags": ["gguf"],
                          "gguf": gguf(70_000_000_000, Some(8192), "llama"), "siblings": [{"rfilename": format!("Large-{index}-Q4_K_M.gguf")}]}));
    }
    items.push(json!({"id": "fixture/Small-Late-GGUF", "downloads": 2, "pipeline_tag": "text-generation", "tags": ["gguf"],
                      "gguf": gguf(500_000_000, Some(8192), "qwen3"), "siblings": [{"rfilename": "Small-Late-Q4_K_M.gguf"}]}));
    items.push(json!({"id": "fixture/Kokoro-82M-GGUF", "downloads": 45, "pipeline_tag": "text-to-speech", "tags": ["gguf"],
                      "siblings": [{"rfilename": "Kokoro-82M-Q8_0.gguf"}]}));
    items.push(json!({"id": "fixture/Kokoro-Unrunnable-ONNX", "downloads": 30, "pipeline_tag": "text-to-speech", "tags": ["onnx"],
                      "siblings": [{"rfilename": "onnx/model.onnx"}, {"rfilename": "config.json"}]}));
    let checkpoint = json!([{"rfilename": "config.json"}, {"rfilename": "model.safetensors"}, {"rfilename": "tokenizer.json"}]);
    for (id, pipeline) in [
        ("fixture/Wide-Base-Uncased", "fill-mask"),
        ("fixture/Wide-Base-Vision", "image-classification"),
        ("fixture/Wide-Base-Forecast", "time-series-forecasting"),
    ] {
        items.push(json!({"id": id, "downloads": 60, "pipeline_tag": pipeline, "tags": ["safetensors"], "siblings": checkpoint}));
    }
    for index in 1..=5 {
        items.push(json!({"id": format!("fixture/Wide-Base-Chat-{index}"), "downloads": 50 - index, "pipeline_tag": "text-generation",
                          "tags": ["safetensors"], "siblings": checkpoint}));
    }
    items.push(json!({"id": "fixture/umt5-xxl-encoder-gguf", "downloads": 20, "tags": ["gguf"], "gguf": gguf(5_000_000_000, Some(512), "t5encoder"),
                      "siblings": [{"rfilename": "umt5-xxl-encoder-Q8_0.gguf"}]}));
    items.push(json!({"id": ADAPTER_REPO, "downloads": 40, "pipeline_tag": "image-text-to-text", "tags": ["gguf"],
                      "gguf": gguf(26_817_024, None, "qwen4exp"),
                      "siblings": [{"rfilename": "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS.gguf"}, {"rfilename": "Qwen4-35B-A3B-Uncensored-Q8_0.gguf"},
                                   {"rfilename": "Qwen4-35B-A3B-Uncensored-LoRA.gguf"}, {"rfilename": "recompute/Qwen4-35B-A3B-Uncensored-LoRA.gguf"}]}));
    items.push(json!({"id": DRAFT_REPO, "downloads": 10, "pipeline_tag": "text-generation", "tags": ["gguf"],
                      "gguf": gguf(4_000_000_000, Some(4096), "qwen3"),
                      "siblings": [{"rfilename": "Draft-Q4_K_M.gguf"}, {"rfilename": "Draft-Q8_0.gguf"}, {"rfilename": "dflash-Draft-Q8_0.gguf"}]}));
    items.push(json!({"id": "ggerganov/whisper.cpp", "downloads": 50, "pipeline_tag": "automatic-speech-recognition", "tags": ["whisper"],
                      "siblings": [{"rfilename": "ggml-base.en.bin"}, {"rfilename": "ggml-tiny.bin"}]}));
    items
}

fn parameters(item: &Value) -> u64 {
    item["gguf"]["total"].as_u64().unwrap_or(0)
}

fn billions(bound: &str) -> u64 {
    bound.trim_end_matches('B').parse::<u64>().unwrap() * 1_000_000_000
}

async fn search(
    State(fake): State<Arc<Fake>>,
    headers: HeaderMap,
    Query(pairs): Query<Vec<(String, String)>>,
) -> Response {
    record(&fake, &headers, true);
    fake.search_requests.fetch_add(1, Ordering::AcqRel);
    let query: BTreeMap<String, String> = pairs
        .iter()
        .filter(|(name, _)| name != "expand[]")
        .cloned()
        .collect();
    fake.queries.lock().unwrap().push(query.clone());
    match fake.mode.load(Ordering::Acquire) {
        SLOW => tokio::time::sleep(Duration::from_secs(5)).await,
        MALFORMED => return "{\"not\":\"an array\"".into_response(),
        OVERSIZED => return "x".repeat(8192).into_response(),
        _ => {}
    }
    let expanded: Vec<&str> = pairs
        .iter()
        .filter(|(name, _)| name == "expand[]")
        .map(|(_, value)| value.as_str())
        .collect();
    let words: Vec<String> = query
        .get("search")
        .map(|text| {
            text.split_whitespace()
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default();
    let (low, high) = query.get("num_parameters").map_or((0, u64::MAX), |range| {
        let mut bounds = (0, u64::MAX);
        for bound in range.split(',') {
            match bound.split_once(':') {
                Some(("min", value)) => bounds.0 = billions(value),
                Some(("max", value)) => bounds.1 = billions(value),
                _ => {}
            }
        }
        bounds
    });
    let source = fake.listing.lock().unwrap().clone();
    let mut items: Vec<Value> = source
        .unwrap_or_else(listed)
        .into_iter()
        .filter(|item| {
            let id = item["id"].as_str().unwrap().to_ascii_lowercase();
            // Only a text search lists these repositories, so other listings stay as tested.
            (!words.is_empty() || !TEXT_ONLY.contains(&item["id"].as_str().unwrap()))
                && words.iter().all(|word| id.contains(word.as_str()))
                && (low..high).contains(&parameters(item))
                && query.get("filter").is_none_or(|filter| {
                    item["tags"]
                        .as_array()
                        .is_some_and(|tags| tags.iter().any(|tag| tag == filter))
                })
                && query
                    .get("pipeline_tag")
                    .is_none_or(|pipeline| item["pipeline_tag"] == pipeline.as_str())
        })
        .collect();
    if query.get("sort").map(String::as_str) == Some("downloads") {
        items.sort_by_key(|item| std::cmp::Reverse(item["downloads"].as_u64().unwrap_or(0)));
    }
    for item in &mut items {
        let object = item.as_object_mut().unwrap();
        object.retain(|key, _| key == "id" || expanded.contains(&key.as_str()));
    }
    let limit: usize = query
        .get("limit")
        .map_or(10, |limit| limit.parse().unwrap());
    let start: usize = query.get("cursor").map_or(0, |cursor| {
        cursor.trim_start_matches("from-").parse().unwrap()
    });
    let page: Vec<Value> = items.iter().skip(start).take(limit).cloned().collect();
    let mut response = axum::Json(page).into_response();
    if start + limit < items.len() {
        response.headers_mut().insert(
            header::LINK,
            format!(
                "<https://hub.invalid/api/models?limit={limit}&cursor=from-{}>; rel=\"next\"",
                start + limit
            )
            .parse()
            .unwrap(),
        );
    }
    response
}

async fn info_response(fake: &Fake, repo: &str, revision: Option<&str>) -> Response {
    fake.info_requests.fetch_add(1, Ordering::AcqRel);
    match fake.mode.load(Ordering::Acquire) {
        SLOW => tokio::time::sleep(Duration::from_secs(5)).await,
        MALFORMED => return "{\"id\":".into_response(),
        _ => {}
    }
    if revision.is_some_and(|revision| revision != REVISION) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(files) = fake.repos.get(repo) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let siblings: Vec<Value> = files
        .iter()
        .map(|file| {
            if file.lfs {
                json!({"rfilename": file.path, "size": file.bytes.len(),
                       "lfs": {"sha256": digest(&file.bytes).to_ascii_uppercase(), "size": file.bytes.len(), "pointerSize": 134}})
            } else {
                json!({"rfilename": file.path, "size": file.bytes.len()})
            }
        })
        .chain([json!({"rfilename": "README.md", "size": 12}), json!({"rfilename": 7})])
        .collect();
    let mut body = json!({
        "id": repo, "sha": REVISION, "downloads": 900, "likes": 12,
        "cardData": {"license": "apache-2.0"}, "gated": false, "siblings": siblings,
    });
    let source = fake.listing.lock().unwrap().clone();
    let summarised = source.is_some();
    if let Some(item) = source
        .unwrap_or_else(listed)
        .into_iter()
        .find(|item| item["id"] == repo)
    {
        if let Some(pipeline) = item.get("pipeline_tag") {
            body["pipeline_tag"] = pipeline.clone();
        }
        if summarised || TEXT_ONLY.contains(&repo) {
            body["gguf"] = item["gguf"].clone();
        }
    }
    axum::Json(body).into_response()
}

/// Branches of the `fixture/*-exl3` repositories: one per bitrate for `Bits`, `main` alone
/// for `Main`.
async fn refs(
    State(fake): State<Arc<Fake>>,
    Path((owner, name)): Path<(String, String)>,
) -> Response {
    fake.refs_requests.fetch_add(1, Ordering::AcqRel);
    let main = json!({"name": "main", "targetCommit": REVISION});
    let branches = match (owner.as_str(), name.as_str()) {
        ("fixture", "Bits-exl3") => json!([
            main,
            {"name": "3.0bpw", "targetCommit": "1111111111111111111111111111111111111111"},
            {"name": "4.0bpw", "targetCommit": "2222222222222222222222222222222222222222"},
        ]),
        ("fixture", "Main-exl3") => json!([main]),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    axum::Json(json!({"branches": branches, "tags": []})).into_response()
}

async fn info(
    State(fake): State<Arc<Fake>>,
    headers: HeaderMap,
    Path((owner, name)): Path<(String, String)>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Response {
    record(&fake, &headers, true);
    assert_eq!(query.get("blobs").map(String::as_str), Some("true"));
    info_response(&fake, &format!("{owner}/{name}"), None).await
}

async fn revision_info(
    State(fake): State<Arc<Fake>>,
    headers: HeaderMap,
    Path((owner, name, revision)): Path<(String, String, String)>,
) -> Response {
    record(&fake, &headers, true);
    info_response(&fake, &format!("{owner}/{name}"), Some(&revision)).await
}

async fn resolve(
    State(fake): State<Arc<Fake>>,
    headers: HeaderMap,
    Path((owner, name, revision, file)): Path<(String, String, String, String)>,
) -> Response {
    let header_read = headers
        .get(header::USER_AGENT)
        .is_some_and(|agent| agent == "juiced-library/1");
    if header_read {
        fake.header_requests.fetch_add(1, Ordering::AcqRel);
        fake.header_authorization.lock().unwrap().push(
            headers
                .get(header::AUTHORIZATION)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .to_owned(),
        );
        if fake.limited.load(Ordering::Acquire) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [("ratelimit", "\"api\";r=0;t=7")],
            )
                .into_response();
        }
    } else {
        record(&fake, &headers, false);
        fake.download_requests.fetch_add(1, Ordering::AcqRel);
        loop {
            let released = fake.release.notified();
            tokio::pin!(released);
            released.as_mut().enable();
            if !fake.held.load(Ordering::Acquire) {
                break;
            }
            released.await;
        }
    }
    if revision != REVISION {
        return StatusCode::NOT_FOUND.into_response();
    }
    let repo = format!("{owner}/{name}");
    let Some(found) = fake
        .repos
        .get(repo.as_str())
        .and_then(|files| files.iter().find(|known| known.path == file))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}\"", digest(&found.bytes));
    if header_read {
        let length = found.bytes.len();
        return (
            StatusCode::PARTIAL_CONTENT,
            [(
                header::CONTENT_RANGE,
                format!("bytes 0-{}/{length}", length - 1),
            )],
            found.bytes.clone(),
        )
            .into_response();
    }
    if fake
        .mode
        .compare_exchange(DROP_ONCE, NORMAL, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let half = found.bytes[..found.bytes.len() / 2].to_vec();
        let body = futures_util::stream::iter([
            Ok(axum::body::Bytes::from(half)),
            Err(std::io::Error::other("connection dropped")),
        ])
        .then(|chunk| async move {
            if chunk.is_err() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            chunk
        });
        return (
            [
                (header::ETAG, etag),
                (header::CONTENT_LENGTH, found.bytes.len().to_string()),
            ],
            axum::body::Body::from_stream(body),
        )
            .into_response();
    }
    ([(header::ETAG, etag)], found.bytes.clone()).into_response()
}

fn repos() -> BTreeMap<&'static str, Vec<FakeFile>> {
    use super::test_gguf::Gguf;
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    let model = |architecture: &str, basename: &str, tensors: u64| {
        Gguf::model(architecture, Some(basename), tensors).tokens(4)
    };
    let split = |tensors| model("llama", "Split", tensors);
    BTreeMap::from([
        (
            SPLIT_REPO,
            vec![
                file(
                    "Split-Q4_K_M-00001-of-00003.gguf",
                    split(3).split(0, 3, 9).file(1, 40_000),
                ),
                file(
                    "Split-Q4_K_M-00002-of-00003.gguf",
                    Gguf::part(1, 3, 9, 3)
                        .tensor_names(&["blk.1.a", "blk.1.b", "blk.1.c"])
                        .file(2, 30_000),
                ),
                file(
                    "Split-Q4_K_M-00003-of-00003.gguf",
                    Gguf::part(2, 3, 9, 3)
                        .tensor_names(&["blk.2.a", "blk.2.b", "blk.2.c"])
                        .file(3, 20_000),
                ),
                file(
                    "Split-Q8_0-00001-of-00002.gguf",
                    split(3).split(0, 2, 6).file(4, 10_000),
                ),
                file("Split-IQ4_NL.gguf", split(9).file(5, 9_000)),
                file(
                    "mmproj-Split-F16.gguf",
                    Gguf::new(400)
                        .text("general.type", "mmproj")
                        .text("general.architecture", "clip")
                        .file(6, 1_000),
                ),
                FakeFile {
                    path: "Split-F16.gguf",
                    bytes: split(9).file(7, 500),
                    lfs: false,
                },
            ],
        ),
        (
            SINGLE_REPO,
            vec![file(
                "Tiny-Q4_K_M.gguf",
                model("qwen3", "Tiny", 3).file(8, 50_000),
            )],
        ),
        (
            "fixture/Embed-GGUF",
            vec![file(
                "Embed-Q8_0.gguf",
                model("bert", "Embed", 3).file(9, 2_000),
            )],
        ),
        (TABLE_REPO, table_repo(4)),
        (MISMATCH_REPO, table_repo(5)),
        (
            BROKEN_REPO,
            vec![
                file(
                    "Broken-Q4_K_M-00001-of-00002.gguf",
                    split(3).split(0, 2, 6).file(30, 4_000),
                ),
                file("Broken-IQ4_NL.gguf", b"not a gguf header".repeat(64)),
            ],
        ),
        (MANY_REPO, many_repo()),
        (
            "fixture/Inside-GGUF",
            vec![
                file(
                    "Inside-BF16-00001-of-00002.gguf",
                    split(3).split(0, 2, 4).file(32, 8_000),
                ),
                file(
                    "Inside-BF16-00002-of-00002.gguf",
                    super::test_gguf::Gguf::ngram_table(1, 2, 4).file(33, 3_000),
                ),
                file("Inside-IQ1_M.gguf", split(4).file(34, 5_000)),
                file("Inside-Q4_K_M.gguf", embedded_table().with_data()),
            ],
        ),
        (
            "fixture/Incidental-GGUF",
            vec![
                file("Incidental-Q8_0.gguf", split(3).file(31, 4_000)),
                file("imatrix-Incidental.gguf", b"not a gguf header".repeat(64)),
            ],
        ),
        (ADAPTER_REPO, adapter_repo()),
        (
            RERANKER_REPO,
            vec![file(
                "bge-reranker-v2-m3-Q8_0.gguf",
                Gguf::model("bert", Some("Bge M3"), 3)
                    .bool("bert.attention.causal", false)
                    .tokens(4)
                    .file(83, 6_000),
            )],
        ),
        (NEMOTRON_REPOS[0], nemotron_nvidia()),
        (NEMOTRON_REPOS[1], nemotron_jmica()),
        (NEMOTRON_REPOS[2], nemotron_rocmfpx()),
        (
            DRAFT_REPO,
            vec![
                file(
                    "Draft-Q4_K_M.gguf",
                    model("qwen3", "Draft", 3).file(60, 8_000),
                ),
                file(
                    "Draft-Q8_0.gguf",
                    model("qwen3", "Draft", 3).file(61, 9_000),
                ),
                file(
                    "dflash-Draft-Q8_0.gguf",
                    Gguf::new(3)
                        .text("general.architecture", "dflash")
                        .file(62, 700),
                ),
            ],
        ),
        (
            "fixture/umt5-xxl-encoder-gguf",
            vec![file(
                "umt5-xxl-encoder-Q8_0.gguf",
                model("t5encoder", "umt5-xxl", 3).file(53, 2_000),
            )],
        ),
        (
            "fixture/Wide-Base-Uncased",
            vec![
                FakeFile {
                    path: "config.json",
                    bytes: br#"{"architectures":["BertForMaskedLM"]}"#.to_vec(),
                    lfs: false,
                },
                file("model.safetensors", vec![4; 2_000]),
                file("tokenizer.json", vec![5; 300]),
            ],
        ),
        (
            "moonshine-ai/moonshine-streaming",
            vec![file("onnx/tiny/encoder.ort", vec![7; 2_000])],
        ),
        (
            KOKORO_REPO,
            vec![
                file("kokoro-v1.0.onnx", vec![8; 3_000]),
                file("voices-v1.0.bin", vec![9; 1_000]),
            ],
        ),
        (
            "fixture/Kokoro-82M-GGUF",
            vec![file(
                "Kokoro-82M-Q8_0.gguf",
                Gguf::new(400)
                    .text("general.architecture", "kokoro")
                    .file(10, 2_000),
            )],
        ),
        (
            ASR_REPO,
            vec![
                file(
                    "Speech-ASR-Q8_0.gguf",
                    model("qwen3vl", "Speech-ASR", 3).file(31, 6_000),
                ),
                file(
                    "Speech-ASR-Encoder-F16.gguf",
                    Gguf::new(2)
                        .text("general.architecture", "pee")
                        .tensor_names(&["asr.enc.0.weight", "asr.enc.1.weight"])
                        .file(37, 3_000),
                ),
                file(
                    "mmproj-Speech-ASR-Q8_0.gguf",
                    Gguf::new(4)
                        .text("general.architecture", "clip")
                        .text("general.type", "mmproj")
                        .file(32, 1_000),
                ),
            ],
        ),
        (
            LORA_ONLY_REPO,
            vec![file(
                "multilingual-fix.gguf",
                Gguf::new(4)
                    .text("general.type", "adapter")
                    .text("general.architecture", "qwen4exp")
                    .text("adapter.type", "lora")
                    .tensor_names(&["blk.0.attn_q.weight.lora_a", "blk.0.attn_q.weight.lora_b"])
                    .file(36, 2_000),
            )],
        ),
        (
            CLIP_SUMMARY_REPO,
            vec![
                file(
                    "Vision-NVFP4-HIGH.gguf",
                    model("qwen35", "Vision", 3).file(33, 6_000),
                ),
                file(
                    "Vision-NVFP4-LOW.gguf",
                    model("qwen35", "Vision", 3).file(34, 5_000),
                ),
                file(
                    "mmproj-BF16.gguf",
                    Gguf::new(4)
                        .text("general.architecture", "clip")
                        .text("general.type", "mmproj")
                        .file(35, 1_000),
                ),
            ],
        ),
        (
            COMPANION_REPO,
            vec![
                file(
                    "audio.gguf",
                    Gguf::new(4)
                        .text("general.architecture", "wemm_audio")
                        .file(11, 2_000),
                ),
                file(
                    "language-Q8_0.gguf",
                    model("qwen35", "Language", 3).file(12, 6_000),
                ),
            ],
        ),
    ])
}

/// Speech-recognition language models published beside a nemo-speech encoder (architecture
/// `pee`, no context length, not a llama.cpp projector), recorded in
/// `fixtures/nemotron-transcribe-gguf.json`: the nvidia repository with an unprefixed DFlash
/// drafter the hub summarises, Jmica's with no hub summary and the encoder named `mmproj-`,
/// and Harsha001's whose hub summary is the encoder's.
/// A cross-encoder reranker GGUF the hub tags text-classification, as in
/// `gpustack/bge-reranker-v2-m3-GGUF`: `bert` with non-causal attention and a classifier head.
const RERANKER_REPO: &str = "fixture/bge-reranker-v2-m3-GGUF";

const NEMOTRON_REPOS: [&str; 3] = [
    "nvidia/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-GGUF",
    "Jmica/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-GGUF",
    "Harsha001/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-ROCmFPX",
];

fn nemo_encoder() -> super::test_gguf::Gguf {
    super::test_gguf::Gguf::new(2)
        .text("general.architecture", "pee")
        .u32("pee.asr.d_model", 1280)
        .text(
            "general.name",
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B Encoder F16",
        )
        .tensor_names(&["asr.enc.0.weight", "asr.enc.1.weight"])
}

fn nemotron(basename: &str) -> super::test_gguf::Gguf {
    super::test_gguf::Gguf::model("nemotron_h_moe", Some(basename), 3)
        .u32("nemotron_h_moe.nextn_predict_layers", 1)
        .tokens(4)
}

fn nemotron_nvidia() -> Vec<FakeFile> {
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    vec![
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-DFlash2-BF16.gguf",
            super::test_gguf::Gguf::model("dflash", None, 3)
                .tokens(4)
                .file(70, 1_500),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Encoder-F16.gguf",
            nemo_encoder().file(71, 2_000),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-IQ4_NL.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(72, 20_000),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-NVFP4.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(73, 22_000),
        ),
    ]
}

fn nemotron_jmica() -> Vec<FakeFile> {
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    vec![
        file(
            "mmproj-NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Encoder-F16.gguf",
            nemo_encoder().file(74, 2_000),
        ),
        file(
            "nemotron-transcribe-30b-a4b-experts-IQ4_NL.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(75, 20_000),
        ),
        file(
            "nemotron-transcribe-30b-a4b-experts-Q2_K.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(76, 14_000),
        ),
        file(
            "nemotron-transcribe-30b-a4b-experts-Q3_K_S.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(77, 17_000),
        ),
        file(
            "nemotron-transcribe-30b-a4b-experts-Q4_K_S.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(78, 21_000),
        ),
    ]
}

fn nemotron_rocmfpx() -> Vec<FakeFile> {
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    vec![
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Encoder-F16.gguf",
            nemo_encoder().file(79, 2_000),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Q4_0_ROCMFP4_STRIX.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(80, 18_000),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Q6_K_ROCMFPX.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(81, 27_000),
        ),
        file(
            "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Q8_0_ROCMFPX.gguf",
            nemotron("NVIDIA-Nemotron-3.5-Transcribe").file(82, 33_000),
        ),
    ]
}

/// A single-file build that holds its per-layer table inside, as bartowski publishes them:
/// 15,904 bytes of model tensors at 5.12 bits per weight and an 8,704-byte Q8_0 table.
fn embedded_table() -> super::test_gguf::Gguf {
    super::test_gguf::Gguf::model("qwen4exp", Some("Inside"), 0)
        .tokens(4)
        .typed_tensors(&[
            ("token_embd.weight", 12, &[256, 16]),
            ("blk.0.ffn_down.weight", 12, &[256, 64]),
            ("blk.0.attn_norm.weight", 0, &[256]),
            ("output.weight", 14, &[256, 16]),
            ("per_layer_token_embd.weight", 8, &[256, 32]),
        ])
}

/// Builds beside a LoRA adapter published twice, whose name states no quantization, as in
/// `AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF`. The hub's parameter count is the adapter's.
fn adapter_repo() -> Vec<FakeFile> {
    use super::test_gguf::Gguf;
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    let model = || Gguf::model("qwen4exp", Some("Qwen4-35B-A3B-Uncensored"), 3).tokens(4);
    let adapter = || {
        Gguf::new(3)
            .text("general.type", "adapter")
            .text("general.architecture", "qwen4exp")
            .text("adapter.type", "lora")
    };
    vec![
        file(
            "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS.gguf",
            model().file(50, 6_000),
        ),
        file(
            "Qwen4-35B-A3B-Uncensored-Q8_0.gguf",
            model().file(51, 9_000),
        ),
        file(
            "Qwen4-35B-A3B-Uncensored-LoRA.gguf",
            adapter().file(52, 900),
        ),
        file(
            "recompute/Qwen4-35B-A3B-Uncensored-LoRA.gguf",
            adapter().file(53, 900),
        ),
    ]
}

/// A repository mid-upload: part 1 of a series, and more lone files than one opening reads.
fn many_repo() -> Vec<FakeFile> {
    use super::test_gguf::Gguf;
    let names: &'static [String] = Box::leak(
        (0..MANY_FILES)
            .map(|index| format!("Many-{index:03}-Q4_K_M.gguf"))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    std::iter::once(FakeFile {
        path: "Many-Q8_0-00001-of-00002.gguf",
        bytes: Gguf::model("llama", Some("Many"), 3)
            .split(0, 2, 6)
            .file(40, 2_000),
        lfs: true,
    })
    .chain(names.iter().enumerate().map(|(index, name)| FakeFile {
        path: name.as_str(),
        bytes: Gguf::model("llama", Some("Many"), 3).file(41 + index as u8, 1_000),
        lfs: true,
    }))
    .collect()
}

/// An ISTA-style repository: a first part whose second part is one of two n-gram tables, and a
/// projector. `first_total` is the tensor total part 1 declares; the tables declare 4.
fn table_repo(first_total: i32) -> Vec<FakeFile> {
    use super::test_gguf::Gguf;
    let file = |path, bytes| FakeFile {
        path,
        bytes,
        lfs: true,
    };
    vec![
        file(
            "Table-Q4_K_M-00001-of-00002.gguf",
            Gguf::model("qwen4exp", Some("Table"), 3)
                .u32("qwen4exp.nextn_predict_layers", 1)
                .u32("qwen4exp.ple.embedding_length", 64)
                .tokens(4)
                .split(0, 2, first_total)
                .file(20, 12_000),
        ),
        file(
            "ngram/Table-ngram-BF16.gguf",
            Gguf::ngram_table(1, 2, 4).file(21, 6_000),
        ),
        file(
            "ngram/Table-ngram-Q8_0.gguf",
            Gguf::ngram_table(1, 2, 4).file(22, 3_000),
        ),
        file(
            "mmproj-Table-F16.gguf",
            Gguf::new(400)
                .text("general.type", "mmproj")
                .text("general.architecture", "clip")
                .file(23, 1_500),
        ),
    ]
}

async fn fixture() -> Fixture {
    let fake = Arc::new(Fake {
        repos: repos(),
        search_requests: AtomicUsize::new(0),
        info_requests: AtomicUsize::new(0),
        download_requests: AtomicUsize::new(0),
        header_requests: AtomicUsize::new(0),
        header_authorization: Mutex::new(Vec::new()),
        limited: std::sync::atomic::AtomicBool::new(false),
        mode: AtomicU8::new(NORMAL),
        held: std::sync::atomic::AtomicBool::new(false),
        release: tokio::sync::Notify::new(),
        authorization: Mutex::new(Vec::new()),
        queries: Mutex::new(Vec::new()),
        listing: Mutex::new(None),
        refs_requests: AtomicUsize::new(0),
    });
    let app = Router::new()
        .route("/api/models", get(search))
        .route("/api/models/{owner}/{name}", get(info))
        .route(
            "/api/models/{owner}/{name}/revision/{revision}",
            get(revision_info),
        )
        .route("/api/models/{owner}/{name}/refs", get(refs))
        .route("/{owner}/{name}/resolve/{revision}/{*file}", get(resolve))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = reqwest::Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Fixture { fake, base, task }
}

fn limits() -> HubLimits {
    HubLimits {
        request_timeout: Duration::from_millis(800),
        search_deadline: Duration::from_secs(2),
        search_bytes: 6144,
        ..HubLimits::default()
    }
}

fn library(fixture: &Fixture, policy: SourcePolicy, token: Option<&str>) -> Arc<Library> {
    Arc::new(Library::new(
        Some(fixture.base.clone()),
        token.and_then(|token| Token::new(token.to_owned())),
        policy,
        limits(),
        Duration::from_millis(20),
    ))
}

fn paged_library(fixture: &Fixture, page_rows: usize) -> Arc<Library> {
    Arc::new(Library::new(
        Some(fixture.base.clone()),
        None,
        SourcePolicy::AllowLoopbackHttp,
        HubLimits {
            maximum_repos: page_rows,
            search_bytes: 262_144,
            ..limits()
        },
        Duration::from_millis(20),
    ))
}

fn store(directory: &tempfile::TempDir, policy: SourcePolicy) -> Arc<ArtifactStore> {
    ArtifactStore::open(
        DirectoryLease::acquire(directory.path().join("artifacts")).unwrap(),
        ArtifactLimits::default(),
        policy,
    )
    .unwrap()
}

fn query(q: &str) -> SearchQuery {
    SearchQuery {
        q: Some(q.to_owned()),
        ..SearchQuery::default()
    }
}

fn entry<'a>(result: &'a Value, id: &str) -> &'a Value {
    result["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("search result {id} missing from {result}"))
}

fn quant<'a>(entry: &'a Value, file: &str) -> &'a Value {
    entry["quants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|quant| quant["file"] == file)
        .unwrap_or_else(|| panic!("quant {file} missing"))
}

fn hold(fixture: &Fixture, held: bool) {
    fixture.fake.held.store(held, Ordering::Release);
    fixture.fake.release.notify_waiters();
}

async fn wait_for_pull(library: &Library, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let view = library.pull_view(id).unwrap();
        if matches!(view["state"].as_str(), Some("complete" | "failed")) {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "library pull did not settle: {view}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[test]
fn quant_labels_follow_published_gguf_and_ggml_names() {
    for (name, label) in [
        ("Qwen3-8B-Q4_K_M.gguf", Some("Q4_K_M")),
        ("qwen3-8b-q4_k_m.gguf", Some("Q4_K_M")),
        ("Qwen3.5-4B-UD-Q4_K_XL.gguf", Some("UD-Q4_K_XL")),
        ("model-IQ4_NL.gguf", Some("IQ4_NL")),
        ("model-IQ2_XXS.gguf", Some("IQ2_XXS")),
        ("model-IQ3_XS-00001-of-00002.gguf", Some("IQ3_XS")),
        ("model.Q8_0.gguf", Some("Q8_0")),
        ("model-Q4_0_4_4.gguf", Some("Q4_0")),
        ("model-F16.gguf", Some("F16")),
        ("model-bf16.gguf", Some("BF16")),
        ("gpt-oss-20b-mxfp4.gguf", Some("MXFP4")),
        ("Qwen3-Coder-Next-MXFP4_MOE.gguf", Some("MXFP4_MOE")),
        ("Bonsai-8B-Q1_0.gguf", Some("Q1_0")),
        ("Qwen3.8-27B-NVFP4.gguf", Some("NVFP4")),
        ("model-Q2_0.gguf", Some("Q2_0")),
        ("model-F8_E4M3.gguf", Some("F8_E4M3")),
        ("ggml-tiny.en-q5_1.bin", Some("Q5_1")),
        ("UD-Q4_K_XL/Model-00001-of-00002.gguf", Some("UD-Q4_K_XL")),
        ("ggml-base.bin", None),
        ("Qwen3-8B.gguf", None),
        ("model-Q4_K_Mx.gguf", Some("Q4_K")),
    ] {
        let parsed = super::quant::quant_label(super::quant::basename(name))
            .or_else(|| super::quant::quant_label(name));
        assert_eq!(parsed.as_deref(), label, "{name}");
    }
}

#[test]
fn split_parts_group_into_ordered_complete_variants_and_skip_companions() {
    let file = |path: &str, bytes: Option<u64>| super::quant::FileMeta {
        path: path.into(),
        bytes,
        sha256: Some("a".repeat(64)),
        blob: None,
    };
    let headers = super::resolve::Headers::from([(
        "Model-IQ4_NL.gguf".to_owned(),
        super::test_gguf::Gguf::model("llama", None, 1).evidence(false),
    )]);
    let variants = super::resolve::variants(
        &[
            file("Q4_K_M/Model-Q4_K_M-00002-of-00003.gguf", Some(2)),
            file("Q4_K_M/Model-Q4_K_M-00001-of-00003.gguf", Some(1)),
            file("Q4_K_M/Model-Q4_K_M-00003-of-00003.gguf", Some(3)),
            file("Model-Q8_0-00001-of-00002.gguf", Some(5)),
            file("Model-IQ4_NL.gguf", None),
            file("mmproj-Model-F16.gguf", Some(1)),
            file("mtp-Model.gguf", Some(1)),
            file("README.md", Some(1)),
        ],
        &headers,
        false,
    );
    assert_eq!(variants.len(), 3);
    let split = variants.iter().find(|variant| variant.parts == 3).unwrap();
    assert_eq!(split.primary, "Q4_K_M/Model-Q4_K_M-00001-of-00003.gguf");
    assert_eq!(split.label.as_deref(), Some("Q4_K_M"));
    assert!(split.complete && split.verifiable());
    assert_eq!(split.bytes(), Some(6));
    let partial = variants.iter().find(|variant| variant.parts == 2).unwrap();
    assert!(!partial.complete && !partial.verifiable());
    let single = variants
        .iter()
        .find(|variant| variant.label.as_deref() == Some("IQ4_NL"))
        .unwrap();
    assert_eq!(single.bytes(), None);
    assert!(!single.verifiable());
    assert_eq!(super::quant::split_part("a-00000-of-00002.gguf"), None);
    assert_eq!(
        super::quant::split_part("modèle-00001-of-00002.gguf").map(|part| part.1),
        Some(1)
    );
    assert_eq!(super::quant::split_part("é.gguf"), None);
    assert_eq!(super::quant::split_part("ééé"), None);
    assert_eq!(
        super::quant::quant_label("modèle-Q4_K_M.gguf").as_deref(),
        Some("Q4_K_M")
    );
    assert_eq!(super::quant::split_part("a-00003-of-00002.gguf"), None);
}

#[test]
fn known_layouts_pass_their_schema_and_reject_invalid_entries() {
    let compiled = super::layouts::known();
    assert!(compiled.aliases.len() >= 20);
    let text = include_str!("known_layouts.json");
    assert!(
        !text.contains("recommended"),
        "known layouts name no recommended quant"
    );
    let original: Value = serde_json::from_str(text).unwrap();
    let parse = |value: Value| -> Result<(), String> {
        serde_json::from_value::<super::layouts::KnownLayouts>(value)
            .map_err(|error| error.to_string())?
            .validate()
    };
    assert_eq!(parse(original.clone()), Ok(()));
    let set = original["repos"]
        .as_array()
        .unwrap()
        .iter()
        .position(|repo| repo["sets"].is_array())
        .unwrap();
    type Change = Box<dyn Fn(&mut Value)>;
    let changes: Vec<(&str, Change)> = vec![
        (
            "unknown version",
            Box::new(|value| value["schema_version"] = json!(2)),
        ),
        (
            "unknown field",
            Box::new(|value| value["aliases"][0]["recommended_quant"] = json!("Q4_K_M")),
        ),
        (
            "bad repository",
            Box::new(|value| value["aliases"][0]["repo"] = json!("../escape")),
        ),
        (
            "bad alias file",
            Box::new(|value| value["aliases"][0]["file"] = json!("README.md")),
        ),
        (
            "alias file that is a projector",
            Box::new(|value| value["aliases"][0]["file"] = json!("mmproj-model-f16.gguf")),
        ),
        (
            "duplicate alias",
            Box::new(|value| {
                let first = value["aliases"][0].clone();
                value["aliases"].as_array_mut().unwrap().push(first);
            }),
        ),
        (
            "alias shadows a set",
            Box::new(move |value| {
                value["aliases"][0]["name"] = value["repos"][set]["sets"][0]["name"].clone();
            }),
        ),
        (
            "duplicate repository",
            Box::new(|value| {
                let first = value["repos"][0].clone();
                value["repos"].as_array_mut().unwrap().push(first);
            }),
        ),
        (
            "empty repository entry",
            Box::new(|value| {
                value["repos"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"repo": "owner/empty"}));
            }),
        ),
        (
            "companion repeats the primary",
            Box::new(move |value| {
                let primary = value["repos"][set]["sets"][0]["primary"].clone();
                value["repos"][set]["sets"][0]["companions"][0]["file"] = primary;
            }),
        ),
        (
            "companion without a model-input role",
            Box::new(move |value| {
                value["repos"][set]["sets"][0]["companions"][0]["role"] = json!("model");
            }),
        ),
        (
            "bad pinned digest",
            Box::new(move |value| {
                value["repos"][set]["sets"][0]["companions"][0]["sha256"] = json!("short");
            }),
        ),
    ];
    for (name, change) in changes {
        let mut changed = original.clone();
        change(&mut changed);
        assert!(parse(changed).is_err(), "{name} passed the schema check");
    }
    let known = super::layouts::known();
    assert_eq!(
        known.resolve("qwen3-0.6b-gguf"),
        Some(("unsloth/Qwen3-0.6B-GGUF", None)),
        "native names resolve to a repository without a preferred quant"
    );
    assert_eq!(
        known.resolve("Whisper-Tiny"),
        Some(("ggerganov/whisper.cpp", Some("ggml-tiny.bin"))),
        "a repository of several models names the model's file"
    );
    assert_eq!(
        known.resolve("kokoro-v1"),
        Some(("mikkoph/kokoro-onnx", Some("kokoro-v1.0.onnx")))
    );
    assert_eq!(known.resolve("no-such-model"), None);
}

/// ISTA repositories as a listing row sees them: sibling names, no sizes, no headers.
#[test]
fn ista_listing_rows_offer_every_build_until_the_repository_opens() {
    let rows = |body: &[u8]| {
        let item: Value = serde_json::from_slice(body).unwrap();
        let page = super::hub::parse_search(
            Value::Array(vec![item]).to_string().as_bytes(),
            20,
            256,
            None,
        )
        .unwrap();
        let repo = page.repos.into_iter().next().unwrap();
        let files: Vec<super::quant::FileMeta> = repo
            .siblings
            .iter()
            .flatten()
            .map(|path| super::quant::FileMeta {
                path: path.clone(),
                bytes: None,
                sha256: None,
                blob: None,
            })
            .collect();
        let variants = super::resolve::variants(&files, &super::resolve::Headers::new(), false);
        (repo, variants)
    };
    let labels = |variants: &[super::quant::Variant]| -> Vec<String> {
        variants
            .iter()
            .map(|variant| variant.label.clone().unwrap_or_default())
            .collect()
    };
    let (moe, variants) = rows(include_bytes!(
        "fixtures/ISTA-DASLab_Qwen4-35B-A3B-GSQ-RCO-GGUF.json"
    ));
    assert_eq!(labels(&variants), ["IQ2_S", "IQ3_S", "IQ3_XXS", "Q2_K_XL"]);
    assert!(
        variants
            .iter()
            .all(|variant| !variant.complete && variant.table.is_none()),
        "a table slot needs headers, which only an opened repository reads"
    );
    let guess = super::listing::estimate(&moe.id, moe.parameters, &variants).unwrap();
    assert_eq!(
        (guess.basis, guess.label.as_deref()),
        ("parameters", Some("IQ2_S"))
    );
    let part_one = super::listing::estimate(&moe.id, Some(20_480_458_752), &variants).unwrap();
    assert_eq!(
        part_one.bytes,
        35_000_000_000 * 273 / 800,
        "a hub count of part 1 only gives way to the 35B the name states, not its 3B active"
    );
    assert_eq!(
        super::resolve::default_variant(&variants, super::resolve::Host::default(), None),
        None
    );
    let (dense, variants) = rows(include_bytes!(
        "fixtures/ISTA-DASLab_Qwen3.8-27B-GSQ-RCO-GGUF.json"
    ));
    assert_eq!(
        labels(&variants),
        [
            "IQ2_S-mtp",
            "IQ2_S",
            "IQ2_XS-mtp",
            "IQ2_XS",
            "IQ3_S-mtp",
            "IQ3_S",
            "IQ3_XXS-mtp",
            "IQ3_XXS"
        ]
    );
    assert!(variants.iter().all(|variant| variant.complete));
    assert_eq!(
        variants
            .iter()
            .filter(|variant| variant.mtp == Some(true))
            .count(),
        4
    );
    assert_eq!(
        super::listing::estimate(&dense.id, dense.parameters, &variants)
            .unwrap()
            .label
            .as_deref(),
        Some("IQ2_XS")
    );
}

#[test]
fn listing_rows_classify_tasks_estimate_sizes_and_rank_names() {
    use super::listing::{Size, Sort, classify, estimate, name_rank};
    let body = Value::Array(listed()).to_string();
    let page = super::hub::parse_search(body.as_bytes(), 20, 256, None).unwrap();
    let row = |id: &str| page.repos.iter().find(|repo| repo.id == id).unwrap();
    assert_eq!(classify(row(SPLIT_REPO)), Some(Task::Chat));
    assert_eq!(
        classify(row(SINGLE_REPO)),
        Some(Task::Chat),
        "an untagged GGUF with a context length is a language model"
    );
    assert_eq!(classify(row("fixture/Embed-GGUF")), Some(Task::Embeddings));
    assert_eq!(
        classify(row("fixture/Image-GGUF")),
        Some(Task::Image),
        "a diffusion GGUF has no context length"
    );
    assert_eq!(classify(row("fixture/Adapter-Only")), None);
    let mut tagged = row(SINGLE_REPO).clone();
    tagged.pipeline_tag = Some("video-classification".into());
    assert_eq!(classify(&tagged), None, "a tag Juiced doesn't run decides");
    for (architecture, task) in [
        ("t5encoder", None),
        ("deberta", None),
        ("clip", None),
        ("bert", Some(Task::Embeddings)),
        ("nomic-bert", Some(Task::Embeddings)),
        ("jina-bert-v2", Some(Task::Embeddings)),
    ] {
        let mut encoder = row(SINGLE_REPO).clone();
        encoder.architecture = Some(architecture.into());
        assert_eq!(
            classify(&encoder),
            task,
            "{architecture} declares a context length but is no chat model"
        );
    }
    let split = row(SPLIT_REPO);
    assert_eq!(split.parameters, Some(8_000_000_000));
    assert_eq!(split.context_length, Some(4096));
    assert_eq!(split.revision.as_deref(), Some(REVISION));
    let names = split.siblings.as_ref().unwrap();
    assert!(names.contains(&"Split-IQ4_NL.gguf".to_owned()));
    assert!(
        !names.contains(&"README.md".to_owned()),
        "a listing keeps model files only"
    );
    let files: Vec<super::quant::FileMeta> = split
        .siblings
        .iter()
        .flatten()
        .map(|path| super::quant::FileMeta {
            path: path.clone(),
            bytes: None,
            sha256: None,
            blob: None,
        })
        .collect();
    let variants = super::resolve::variants(&files, &super::resolve::Headers::new(), false);
    let guess = estimate("", split.parameters, &variants).unwrap();
    assert_eq!(guess.basis, "parameters");
    assert_eq!(
        guess.label.as_deref(),
        Some("Q4_K_M"),
        "beside an incomplete split, the lone IQ4_NL file may be its table"
    );
    assert_eq!(guess.bytes, 5_050_000_000);
    assert_eq!(estimate("", None, &variants), None);
    let mut sized = variants.clone();
    for variant in &mut sized {
        for file in &mut variant.files {
            file.bytes = Some(1_000);
        }
    }
    let exact = estimate("", split.parameters, &sized).unwrap();
    assert_eq!(
        (exact.basis, exact.bytes),
        ("files", 3_000),
        "known sizes win over the parameter estimate"
    );
    for (sort, upstream) in [
        (Sort::Trending, "trendingScore"),
        (Sort::Downloads, "downloads"),
        (Sort::Likes, "likes"),
        (Sort::Updated, "lastModified"),
        (Sort::Created, "createdAt"),
        (Sort::Match, "downloads"),
    ] {
        assert_eq!(sort.upstream(), upstream);
    }
    assert_eq!(Size::Medium.upstream(), "min:4B,max:14B");
    assert_eq!(name_rank("unsloth/Qwen3-8B-GGUF", "qwen3-8b-gguf"), 0);
    assert_eq!(name_rank("unsloth/Qwen3-8B-GGUF", "qwen3 8b"), 1);
    assert_eq!(name_rank("unsloth/Qwen3-8B-GGUF", "8b"), 2);
    assert_eq!(name_rank("unsloth/Qwen3-8B-GGUF", "wen3"), 3);
    assert_eq!(name_rank("unsloth/Qwen3-8B-GGUF", "llama"), 4);
}

#[test]
fn hub_metadata_parsing_keeps_unknown_values_null_and_extracts_lfs_digests() {
    let page = super::hub::parse_search(
        br#"[{"id":"a/b","likes":2},{"id":"bad"},{"downloads":3},{"id":"a/b"},{"id":"c/d","downloads":7,"gated":"auto","tags":["license:mit"]}]"#,
        20,
        256,
        None,
    )
    .unwrap();
    assert_eq!(page.repos.len(), 2);
    assert_eq!(page.skipped, 3);
    assert_eq!(page.repos[0].downloads, None);
    assert_eq!(page.repos[0].gated, None);
    assert_eq!(page.repos[1].downloads, Some(7));
    assert_eq!(page.repos[1].gated, Some(true));
    assert_eq!(page.repos[1].license.as_deref(), Some("mit"));
    assert_eq!(
        page.repos[0].siblings, None,
        "no listed files is not an empty repository"
    );
    assert_eq!(page.repos[0].parameters, None);
    assert_eq!(
        super::hub::parse_search(b"{}", 20, 256, None).err(),
        Some(HubError::Malformed)
    );
    assert_eq!(
        super::hub::parse_search(b"[", 20, 256, None).err(),
        Some(HubError::Malformed)
    );
    let sha = "AB".repeat(32);
    let body = json!({
        "id": "a/b", "sha": REVISION, "gguf": {"architecture": "qwen35moe", "total": 1},
        "siblings": [
            {"rfilename": "m-Q4_K_M.gguf", "size": 10, "lfs": {"sha256": sha, "size": 10}},
            {"rfilename": "m-Q8_0.gguf", "size": 11, "lfs": {"sha256": sha, "size": 12}},
            {"rfilename": "m-F16.gguf", "size": 13},
            {"rfilename": "../m-Q2_K.gguf", "size": 1, "lfs": {"sha256": sha, "size": 1}},
            {"rfilename": "m-Q5_K_M.gguf", "lfs": {"sha256": "short", "size": 0}},
            {"rfilename": "config.json", "size": 3},
            {"rfilename": "m-Q6_K.gguf", "size": 2, "lfs": {"sha256": sha, "size": 2}},
        ],
    });
    let info = super::hub::parse_info(body.to_string().as_bytes(), 4).unwrap();
    assert_eq!(info.revision.as_deref(), Some(REVISION));
    assert_eq!(info.summary.architecture.as_deref(), Some("qwen35moe"));
    assert_eq!(info.files.len(), 4);
    assert!(info.files_truncated);
    assert_eq!(info.files[0].bytes, Some(10));
    assert_eq!(info.files[0].sha256, Some("ab".repeat(32)));
    assert_eq!(
        (info.files[1].bytes, info.files[1].sha256.as_ref()),
        (None, None)
    );
    assert_eq!(
        (info.files[2].bytes, info.files[2].sha256.as_ref()),
        (Some(13), None)
    );
    assert_eq!(
        (info.files[3].bytes, info.files[3].sha256.as_ref()),
        (None, None)
    );
    let unpinned = json!({"id":"a/b","sha":"main","siblings":[]});
    let unpinned = super::hub::parse_info(unpinned.to_string().as_bytes(), 4).unwrap();
    assert_eq!(unpinned.revision, None);
    assert_eq!(unpinned.summary.architecture, None);
    assert_eq!(
        super::hub::parse_info(br#"{"id":"a/b"}"#, 4).err(),
        Some(HubError::Malformed)
    );
}

#[tokio::test]
async fn ttl_cache_expires_and_bounds_entries_and_bytes() {
    let cache = super::hub::TtlCache::new(Duration::from_millis(60), 2, 64);
    cache.insert("a".into(), Arc::new(1), 10);
    cache.insert("b".into(), Arc::new(2), 10);
    assert_eq!(cache.get("a").as_deref(), Some(&1));
    cache.insert("c".into(), Arc::new(3), 10);
    assert_eq!(cache.len(), 2);
    assert!(cache.get("a").is_none());
    cache.insert("large".into(), Arc::new(4), 128);
    assert!(cache.get("large").is_none());
    cache.insert("d".into(), Arc::new(5), 60);
    assert_eq!(cache.len(), 1);
    assert_eq!(cache.get("d").as_deref(), Some(&5));
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(cache.get("d").is_none());
    assert_eq!(cache.len(), 0);
}

fn ids(result: &Value) -> Vec<&str> {
    result["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn search_lists_the_hub_without_text_and_fills_each_page_from_the_next_upstream_page() {
    let fixture = fixture().await;
    let library = library(
        &fixture,
        SourcePolicy::AllowLoopbackHttp,
        Some("hub-secret-token"),
    );
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let result = library
        .search(Some(store.clone()), query(""))
        .await
        .unwrap();
    assert_eq!(result["sources"]["huggingface"]["status"], "ok");
    assert_eq!(result["sources"]["huggingface"]["cached"], false);
    assert_eq!(result["sources"]["huggingface"]["skipped"], 1);
    assert!(result["sources"].get("catalog").is_none());
    assert_eq!(result["sort"], "trending");
    assert_eq!(
        result["page"]["next_cursor"], "2.from-10",
        "the two rows the first upstream page lacked came from the second"
    );
    assert_eq!(result["page"]["pages_read"], 2);
    assert_eq!(result["page"]["partial"], false);
    assert_eq!(result["artifact_generation"], store.generation());
    assert_eq!(
        ids(&result),
        [
            SPLIT_REPO,
            SINGLE_REPO,
            "fixture/Embed-GGUF",
            "fixture/Image-GGUF",
            "fixture/Large-1-GGUF",
            "fixture/Large-2-GGUF",
            "fixture/Large-3-GGUF",
            "fixture/Large-4-GGUF",
            "fixture/Large-5-GGUF",
            "fixture/Large-6-GGUF",
        ],
        "hub order, and a repository with no model file is left out"
    );
    assert_eq!(
        fixture.fake.info_requests.load(Ordering::Acquire),
        0,
        "a listing reads no repository details"
    );
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(sent.get("filter").map(String::as_str), Some("gguf"));
    assert_eq!(sent.get("sort").map(String::as_str), Some("trendingScore"));
    assert_eq!(sent.get("limit").map(String::as_str), Some("10"));
    assert!(!sent.contains_key("search") && !sent.contains_key("pipeline_tag"));
    let split = entry(&result, SPLIT_REPO);
    assert_eq!(split["source"], "huggingface");
    assert_eq!(split["metadata"], "listing");
    assert_eq!(split["task"], "chat");
    assert_eq!(split["downloads"], 900);
    assert_eq!(split["trending_score"], 50.0);
    assert_eq!(split["license"], "mit");
    assert_eq!(split["revision"], REVISION);
    assert_eq!(split["files_truncated"], false);
    assert_eq!(split["parameters"], 8_000_000_000_u64);
    assert_eq!(split["context_length"], 4096);
    // Beside an incomplete split, a lone file may be the table that fills it; a listing
    // reads no headers, so those files wait until the repository is opened.
    assert_eq!(split["quants"].as_array().unwrap().len(), 2);
    assert_eq!(fixture.fake.header_requests.load(Ordering::Acquire), 0);
    assert_eq!(
        split["estimate"],
        json!({"bytes": 5_050_000_000_u64, "label": "Q4_K_M", "basis": "parameters"})
    );
    let three = quant(split, "Split-Q4_K_M-00001-of-00003.gguf");
    assert_eq!(three["label"], "Q4_K_M");
    assert_eq!(three["parts"], 3);
    assert_eq!(three["complete"], true);
    assert!(
        split["quants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|quant| quant.get("default").is_none()),
        "a listing has no sizes to pick a default by"
    );
    assert_eq!(
        three["bytes"],
        Value::Null,
        "sizes come when the repository opens"
    );
    assert_eq!(three["pullable"], false);
    assert_eq!(
        quant(split, "Split-Q8_0-00001-of-00002.gguf")["complete"],
        false
    );
    let single = entry(&result, SINGLE_REPO);
    assert_eq!(single["task"], "chat", "untagged with a context length");
    assert_eq!(single["gated"], true);
    assert_eq!(single["downloads"], Value::Null);
    assert_eq!(entry(&result, "fixture/Image-GGUF")["task"], "image");
    assert_eq!(entry(&result, "fixture/Embed-GGUF")["task"], "embeddings");

    let searches = fixture.fake.search_requests.load(Ordering::Acquire);
    let again = library
        .search(Some(store.clone()), query(""))
        .await
        .unwrap();
    assert_eq!(again["sources"]["huggingface"]["cached"], true);
    assert_eq!(
        fixture.fake.search_requests.load(Ordering::Acquire),
        searches
    );
    let next = library
        .search(
            Some(store.clone()),
            SearchQuery {
                cursor: Some("2.from-10".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(next["page"]["next_cursor"], Value::Null);
    assert_eq!(
        ids(&next),
        [
            "fixture/Large-7-GGUF",
            "fixture/Large-8-GGUF",
            "fixture/Small-Late-GGUF",
        ],
        "a browse leaves out the speech GGUF no engine runs"
    );

    let by_downloads = library
        .search(
            Some(store.clone()),
            SearchQuery {
                sort: Some(super::listing::Sort::Downloads),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(by_downloads["sort"], "downloads");
    assert_eq!(ids(&by_downloads)[0], SPLIT_REPO);
    assert_eq!(ids(&by_downloads)[1], "fixture/Large-8-GGUF");
    let sized = library
        .search(
            Some(store.clone()),
            SearchQuery {
                size: Some(super::listing::Size::Huge),
                sort: Some(super::listing::Sort::Created),
                ..query("")
            },
        )
        .await
        .unwrap();
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        sent.get("num_parameters").map(String::as_str),
        Some("min:40B")
    );
    assert_eq!(sent.get("sort").map(String::as_str), Some("createdAt"));
    assert!(
        ids(&sized)
            .iter()
            .all(|id| id.starts_with("fixture/Large-"))
    );

    let matched = library
        .search(Some(store.clone()), query("gguf l"))
        .await
        .unwrap();
    assert_eq!(matched["sort"], "match", "text sorts by best match");
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(sent.get("search").map(String::as_str), Some("gguf l"));
    assert_eq!(sent.get("sort").map(String::as_str), Some("downloads"));
    let named = library
        .search(Some(store.clone()), query("large-8"))
        .await
        .unwrap();
    assert_eq!(ids(&named), ["fixture/Large-8-GGUF"]);
    let ranked = library
        .search(
            Some(store.clone()),
            SearchQuery {
                sort: Some(super::listing::Sort::Match),
                ..query("small")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&ranked),
        [
            "fixture/Small-Late-GGUF",
            "moonshine-ai/moonshine-streaming"
        ],
        "a known layout whose file set names the words follows the GGUF matches"
    );

    let before = fixture.fake.info_requests.load(Ordering::Acquire);
    let exact = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(SINGLE_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(ids(&exact), [SINGLE_REPO]);
    let tiny = quant(entry(&exact, SINGLE_REPO), "Tiny-Q4_K_M.gguf");
    assert_eq!(entry(&exact, SINGLE_REPO)["metadata"], "huggingface");
    assert_eq!(tiny["bytes"], 50_000);
    assert_eq!(
        tiny["sha256"],
        digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf"))
    );
    assert_eq!(tiny["pullable"], true);
    assert_eq!(
        entry(&exact, SINGLE_REPO)["estimate"],
        json!({"bytes": 50_000, "label": "Q4_K_M", "basis": "files"})
    );
    let infos = fixture.fake.info_requests.load(Ordering::Acquire);
    assert_eq!(infos, before + 1);
    let listed = library
        .search(Some(store.clone()), query(""))
        .await
        .unwrap();
    assert_eq!(
        quant(entry(&listed, SINGLE_REPO), "Tiny-Q4_K_M.gguf")["bytes"],
        50_000,
        "an opened repository keeps its exact files in the listing"
    );
    assert_eq!(fixture.fake.info_requests.load(Ordering::Acquire), infos);
    let opened = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(SPLIT_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let opened_split = entry(&opened, SPLIT_REPO);
    assert_eq!(opened_split["quants"].as_array().unwrap().len(), 4);
    assert_eq!(
        fixture.fake.header_requests.load(Ordering::Acquire),
        6,
        "the single repository's lone build, then the projector, two lone files and the series' later parts"
    );
    assert!(
        fixture
            .fake
            .header_authorization
            .lock()
            .unwrap()
            .iter()
            .all(|authorization| authorization == "Bearer hub-secret-token")
    );
    let unverifiable = quant(opened_split, "Split-F16.gguf");
    assert_eq!(unverifiable["sha256"], Value::Null);
    assert_eq!(unverifiable["pullable"], false);
    assert_eq!(
        quant(opened_split, "Split-IQ4_NL.gguf")["projectors"][0]["file"],
        "mmproj-Split-F16.gguf"
    );
    let reopened = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(SPLIT_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        entry(&reopened, SPLIT_REPO)["quants"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    // Only Split-F16.gguf, which has no published digest to cache its header under, is read again.
    assert_eq!(fixture.fake.header_requests.load(Ordering::Acquire), 7);
    let missing = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some("fixture/Missing-GGUF".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(missing["data"], json!([]), "{missing}");
    assert_eq!(missing["sources"]["huggingface"]["status"], "ok");
    let observed = fixture.fake.authorization.lock().unwrap().clone();
    assert!(!observed.is_empty());
    assert!(
        observed
            .iter()
            .all(|(authorization, api)| *api && authorization == "Bearer hub-secret-token")
    );
    assert!(!result.to_string().contains("hub-secret-token"));
    for invalid in [
        SearchQuery {
            limit: Some(0),
            ..query("x")
        },
        SearchQuery {
            limit: Some(21),
            ..query("x")
        },
        SearchQuery {
            cursor: Some("bad cursor".into()),
            ..query("x")
        },
        SearchQuery {
            fit_bytes: Some(0),
            ..query("x")
        },
        query(&"x".repeat(129)),
        query("bad\u{7}"),
        SearchQuery {
            repo: Some("not a repo".into()),
            ..query("")
        },
        SearchQuery {
            repo: Some(SINGLE_REPO.into()),
            ..query("x")
        },
    ] {
        let error = library.search(None, invalid).await.unwrap_err();
        assert_eq!(error.code, "invalid_library_query");
    }
}

#[test]
fn search_results_list_every_engine_that_runs_them() {
    let names = |engines: Vec<Engine>| engines.into_iter().map(Engine::name).collect::<Vec<_>>();
    assert_eq!(
        names(runs_on(Some(Task::Chat), None, None, Some("llama"))),
        ["llama.cpp", "ik_llama.cpp", "mistralrs"]
    );
    assert_eq!(
        names(runs_on(Some(Task::Chat), None, None, Some("qwen35moe"))),
        ["llama.cpp", "ik_llama.cpp", "mistralrs", "strata"]
    );
    assert_eq!(
        names(runs_on(Some(Task::Embeddings), None, None, None)),
        ["llama.cpp"]
    );
    assert_eq!(
        names(runs_on(
            Some(Task::Chat),
            None,
            Some(checkpoint::Kind::Transformers),
            None
        )),
        ["vllm", "sglang"]
    );
    for (class, expected) in [
        (
            "Qwen3MoeForCausalLM",
            &["vllm", "sglang", "ktransformers"][..],
        ),
        ("Qwen3ForCausalLM", &["vllm", "sglang"]),
    ] {
        assert_eq!(
            names(runs_on(
                Some(Task::Chat),
                None,
                Some(checkpoint::Kind::Transformers),
                Some(class)
            )),
            expected
        );
    }
    assert_eq!(
        names(runs_on(
            Some(Task::Chat),
            None,
            Some(checkpoint::Kind::Exl3),
            None
        )),
        ["exllamav3"]
    );
    assert_eq!(
        names(runs_on(
            Some(Task::Transcription),
            Some(Engine::WhisperCpp),
            None,
            None
        )),
        ["whisper.cpp"]
    );
    assert_eq!(
        names(runs_on(Some(Task::Image), None, None, None)),
        ["sd.cpp"]
    );
    assert!(runs_on(Some(Task::Tts), None, None, None).is_empty());
    assert_eq!(
        Task::of_engine(Engine::WhisperCpp),
        Some(Task::Transcription)
    );
    assert_eq!(Task::of_engine(Engine::LlamaCpp), None);
}

#[tokio::test]
async fn an_engine_search_lists_only_files_that_engine_runs() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let search = |engine: &str| {
        let library = library.clone();
        let store = store.clone();
        let engine = engine.to_owned();
        async move {
            library
                .search(
                    Some(store),
                    SearchQuery {
                        engine: Some(engine),
                        ..query("fixture")
                    },
                )
                .await
                .unwrap()
        }
    };
    let mistral = search("mistralrs").await;
    let split = entry(&mistral, SPLIT_REPO);
    assert_eq!(
        quant(split, "Split-Q4_K_M-00001-of-00003.gguf")["engines"],
        json!(["llama.cpp", "ik_llama.cpp", "mistralrs"])
    );
    let repos = |result: &Value| -> Vec<String> {
        result["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["repo"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(!repos(&mistral).contains(&"fixture/Embed-GGUF".to_owned()));
    // The fixture's GGUFs declare no architecture, so Strata runs none of them.
    assert!(
        !repos(&search("strata").await)
            .iter()
            .any(|repo| repo.starts_with("fixture/"))
    );
    let whisper = search("whisper.cpp").await;
    assert!(
        !repos(&whisper)
            .iter()
            .any(|repo| repo.starts_with("fixture/"))
    );
    for entry in whisper["data"].as_array().unwrap() {
        assert_eq!(entry["task"], "transcription", "{entry}");
    }
    let named = library
        .search(
            None,
            SearchQuery {
                engine: Some("whisper.cpp".into()),
                ..query("whisper")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&named),
        ["ggerganov/whisper.cpp"],
        "a name search finds a repository without the whisper.cpp tag"
    );
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert!(!sent.contains_key("filter"), "{sent:?}");
}

#[tokio::test]
async fn an_engine_filter_narrows_the_trending_listing_and_fills_its_page() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let trending = |engine: &str| SearchQuery {
        engine: Some(engine.to_owned()),
        ..query("")
    };
    let mistral = library.search(None, trending("mistralrs")).await.unwrap();
    assert_eq!(mistral["sort"], "trending");
    let rows = mistral["data"].as_array().unwrap();
    assert!(
        rows.iter().any(|row| row["repo"] == SPLIT_REPO),
        "{mistral}"
    );
    for row in rows {
        assert_ne!(row["repo"], "fixture/Embed-GGUF");
        assert_ne!(row["repo"], "fixture/Image-GGUF");
        for quant in row["quants"].as_array().unwrap() {
            assert!(
                quant["engines"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("mistralrs")),
                "{quant}"
            );
        }
    }
    let strata = paged_library(&fixture, 3)
        .search(
            None,
            SearchQuery {
                limit: Some(3),
                ..trending("strata")
            },
        )
        .await
        .unwrap();
    assert_eq!(strata["data"], json!([]), "no fixture GGUF is qwen35moe");
    assert!(
        strata["page"]["pages_read"].as_u64().unwrap() > 1,
        "an engine filter reads on to fill its page: {strata}"
    );
}

#[tokio::test]
async fn pages_hold_at_most_their_limit_and_resume_right_after_their_last_row() {
    let fixture = fixture().await;
    let library = paged_library(&fixture, 5);
    let walk = |base: SearchQuery, limit: usize| {
        let library = library.clone();
        async move {
            let mut cursor: Option<String> = None;
            let mut seen: Vec<String> = Vec::new();
            for _ in 0..40 {
                let page = library
                    .search(
                        None,
                        SearchQuery {
                            limit: Some(limit),
                            cursor: cursor.clone(),
                            ..base.clone()
                        },
                    )
                    .await
                    .unwrap();
                let rows = ids(&page);
                assert!(rows.len() <= limit, "{limit}: {page}");
                seen.extend(rows.iter().map(|id| (*id).to_owned()));
                match page["page"]["next_cursor"].as_str() {
                    Some(next) => cursor = Some(next.to_owned()),
                    None => return seen,
                }
            }
            panic!("the walk never ended: {seen:?}");
        }
    };
    let queries = [
        ("trending", query("")),
        (
            "fit",
            SearchQuery {
                fit_bytes: Some(10_000_000_000),
                ..query("")
            },
        ),
        (
            "chat",
            SearchQuery {
                task: Some(Task::Chat),
                ..query("")
            },
        ),
        (
            "engine",
            SearchQuery {
                engine: Some("mistralrs".into()),
                ..query("")
            },
        ),
    ];
    for (name, base) in queries {
        let whole = walk(base.clone(), 5).await;
        assert!(whole.len() > 3, "{name} spans pages: {whole:?}");
        let mut unique = whole.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), whole.len(), "{name}: {whole:?}");
        for limit in [1, 2, 3] {
            assert_eq!(walk(base.clone(), limit).await, whole, "{name} by {limit}");
        }
    }
    let first = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Chat),
                limit: Some(2),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        first["page"]["next_cursor"], "2.",
        "a page ending inside the first upstream page resumes two rows into it"
    );
}

#[tokio::test]
async fn rows_from_beyond_the_listing_push_listed_rows_to_the_next_page() {
    let fixture = fixture().await;
    let library = paged_library(&fixture, 5);
    let search = |limit: usize, cursor: Option<String>| {
        let library = library.clone();
        async move {
            library
                .search(
                    None,
                    SearchQuery {
                        limit: Some(limit),
                        cursor,
                        ..query("kokoro")
                    },
                )
                .await
                .unwrap()
        }
    };
    let both = search(2, None).await;
    assert_eq!(ids(&both), ["fixture/Kokoro-82M-GGUF", KOKORO_REPO]);
    assert_eq!(both["page"]["next_cursor"], Value::Null);
    let first = search(1, None).await;
    assert_eq!(
        ids(&first),
        [KOKORO_REPO],
        "the known layout the text names takes the only place"
    );
    assert_eq!(first["page"]["next_cursor"], "0.");
    let second = search(1, first["page"]["next_cursor"].as_str().map(str::to_owned)).await;
    assert_eq!(ids(&second), ["fixture/Kokoro-82M-GGUF"]);
    assert_eq!(second["page"]["next_cursor"], Value::Null);
}

#[tokio::test]
async fn a_listing_reads_only_the_branch_names_of_a_repository_publishing_bitrates_on_them() {
    let fixture = fixture().await;
    let exl3 = |id: &str| {
        json!({"id": id, "downloads": 10, "pipeline_tag": "text-generation", "tags": ["exl3"], "sha": REVISION,
               "siblings": [{"rfilename": "README.md"}, {"rfilename": ".gitattributes"}]})
    };
    *fixture.fake.listing.lock().unwrap() =
        Some(vec![exl3("fixture/Bits-exl3"), exl3("fixture/Main-exl3")]);
    let library = paged_library(&fixture, 20);
    let result = library
        .search(
            None,
            SearchQuery {
                engine: Some("exllamav3".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&result),
        ["fixture/Bits-exl3"],
        "a repository with no other branch has nothing to list"
    );
    assert_eq!(result["data"][0]["branches"], json!(["3.0bpw", "4.0bpw"]));
    assert_eq!(result["data"][0]["quants"], json!([]));
    assert_eq!(fixture.fake.refs_requests.load(Ordering::Acquire), 2);
    assert_eq!(
        fixture.fake.info_requests.load(Ordering::Acquire),
        0,
        "the checkpoints on the branches are read when the repository is opened"
    );
}

#[test]
fn a_resume_point_round_trips_through_its_cursor() {
    for (cursor, upstream, skip) in [
        ("from-5", Some("from-5"), 0),
        ("3.from-5", Some("from-5"), 3),
        ("2.", None, 2),
    ] {
        let resume = Resume::parse(cursor).unwrap();
        assert_eq!(
            resume,
            Resume {
                upstream: upstream.map(str::to_owned),
                skip
            }
        );
        assert_eq!(resume.encode(), cursor);
    }
    for cursor in [
        "",
        ".",
        "x.from-5",
        "1001.from-5",
        "12345.",
        "1.a b",
        "-1.from-5",
    ] {
        assert_eq!(Resume::parse(cursor), None, "{cursor:?}");
    }
}

#[tokio::test]
async fn filters_the_hub_cannot_apply_fill_a_page_from_at_most_three_upstream_pages() {
    let fixture = fixture().await;
    let library = paged_library(&fixture, 3);
    let filtered = |cursor: Option<&str>| SearchQuery {
        task: Some(Task::Chat),
        fit_bytes: Some(1_000_000_000),
        limit: Some(3),
        cursor: cursor.map(str::to_owned),
        ..query("")
    };
    let first = library.search(None, filtered(None)).await.unwrap();
    assert_eq!(ids(&first), [SINGLE_REPO]);
    assert_eq!(first["page"]["pages_read"], 3);
    assert_eq!(
        first["page"]["partial"], true,
        "the cap ends the page early"
    );
    assert_eq!(first["page"]["next_cursor"], "from-9");
    for sent in fixture.fake.queries.lock().unwrap().iter() {
        assert_eq!(sent.get("filter").map(String::as_str), Some("gguf"));
        assert!(
            !sent.contains_key("pipeline_tag"),
            "the GGUF stream classifies tasks itself"
        );
    }
    let rest = library
        .search(None, filtered(Some("from-9")))
        .await
        .unwrap();
    assert_eq!(ids(&rest), ["fixture/Small-Late-GGUF"]);
    assert_eq!(rest["page"]["next_cursor"], Value::Null);
    assert_eq!(rest["page"]["partial"], false);
    let enough = library
        .search(
            None,
            SearchQuery {
                fit_bytes: Some(10_000_000_000),
                limit: Some(3),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        ids(&enough),
        [SPLIT_REPO, SINGLE_REPO, "fixture/Embed-GGUF"],
        "a page that fills stops reading"
    );
    assert_eq!(enough["page"]["pages_read"], 2);
    let unfiltered = library
        .search(
            None,
            SearchQuery {
                limit: Some(3),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        unfiltered["page"]["pages_read"], 2,
        "an unfiltered page fills the row the hub listed without a model file"
    );
    assert_eq!(
        ids(&unfiltered),
        [SPLIT_REPO, SINGLE_REPO, "fixture/Embed-GGUF"]
    );
    let images = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Image),
                limit: Some(3),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(ids(&images), ["fixture/Image-GGUF"]);
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        sent.get("pipeline_tag").map(String::as_str),
        Some("text-to-image"),
        "an image browse asks the hub for image GGUFs"
    );
    assert_eq!(sent.get("filter").map(String::as_str), Some("gguf"));
    library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Transcription),
                limit: Some(3),
                ..query("")
            },
        )
        .await
        .unwrap();
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        sent.get("pipeline_tag").map(String::as_str),
        Some("automatic-speech-recognition"),
        "speech models are mostly ggml files, so the hub filters them by tag"
    );
    assert!(!sent.contains_key("filter"));
}

#[tokio::test]
async fn an_embedding_browse_merges_both_pipeline_tags_in_hub_order() {
    let fixture = fixture().await;
    let item = |id: &str, pipeline: &str, score: u64, file: &str| {
        json!({"id": id, "trendingScore": score, "pipeline_tag": pipeline, "tags": ["gguf"],
               "gguf": {"total": 300_000_000, "context_length": 512, "architecture": "bert"},
               "siblings": [{"rfilename": file}]})
    };
    *fixture.fake.listing.lock().unwrap() = Some(vec![
        item("fixture/A", "feature-extraction", 90, "A-Q8_0.gguf"),
        item("fixture/B", "sentence-similarity", 80, "B-Q8_0.gguf"),
        item("fixture/C", "feature-extraction", 70, "C-Q8_0.gguf"),
        item("fixture/D", "text-generation", 65, "D-Q8_0.gguf"),
        item("fixture/E", "sentence-similarity", 60, "E-Q8_0.gguf"),
        item("fixture/F", "sentence-similarity", 50, "F-Q8_0.gguf"),
        item("fixture/G", "feature-extraction", 40, "G-Q8_0.gguf"),
        item("fixture/H", "feature-extraction", 35, "README.md"),
        item("fixture/I", "sentence-similarity", 30, "I-Q8_0.gguf"),
    ]);
    let library = paged_library(&fixture, 3);
    let walk = |limit: usize| {
        let library = library.clone();
        async move {
            let mut cursor: Option<String> = None;
            let mut seen: Vec<String> = Vec::new();
            for _ in 0..20 {
                let page = library
                    .search(
                        None,
                        SearchQuery {
                            task: Some(Task::Embeddings),
                            limit: Some(limit),
                            cursor: cursor.clone(),
                            ..query("")
                        },
                    )
                    .await
                    .unwrap();
                let rows = ids(&page);
                assert!(rows.len() <= limit, "{page}");
                seen.extend(rows.iter().map(|id| (*id).to_owned()));
                match page["page"]["next_cursor"].as_str() {
                    Some(next) => {
                        assert!(next.contains('~'), "one resume point per stream: {next}");
                        cursor = Some(next.to_owned());
                    }
                    None => return seen,
                }
            }
            panic!("the walk never ended: {seen:?}");
        }
    };
    let merged = [
        "fixture/A",
        "fixture/B",
        "fixture/C",
        "fixture/E",
        "fixture/F",
        "fixture/G",
        "fixture/I",
    ];
    for limit in [1, 2, 3] {
        assert_eq!(walk(limit).await, merged, "by {limit}");
    }
    for sent in fixture.fake.queries.lock().unwrap().iter() {
        assert_eq!(sent.get("filter").map(String::as_str), Some("gguf"));
        assert!(
            matches!(
                sent.get("pipeline_tag").map(String::as_str),
                Some("feature-extraction" | "sentence-similarity")
            ),
            "{sent:?}"
        );
    }
    let text = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Embeddings),
                limit: Some(3),
                ..query("fixture")
            },
        )
        .await
        .unwrap();
    let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
    assert!(
        !sent.contains_key("pipeline_tag"),
        "a text search finds untagged repositories by name"
    );
    assert!(ids(&text).contains(&"fixture/A"));
    assert!(
        library
            .search(
                None,
                SearchQuery {
                    task: Some(Task::Embeddings),
                    limit: Some(3),
                    cursor: Some("from-2".into()),
                    ..query("")
                },
            )
            .await
            .is_err(),
        "a merged listing's cursor names every stream"
    );
}

#[tokio::test]
async fn a_browse_lists_what_runs_adapters_as_adapters_and_the_size_its_evidence_states() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(vec![
        json!({"id": "fixture/Speech-GGUF", "downloads": 50, "pipeline_tag": "text-to-speech", "tags": ["gguf"],
               "siblings": [{"rfilename": "Speech-Q8_0.gguf"}]}),
        json!({"id": "fixture/Fix-LoRA", "downloads": 40, "pipeline_tag": "image-text-to-text", "tags": ["gguf", "lora"],
               "baseModels": {"relation": "adapter", "models": [{"id": "base/Model-35B-A3B"}]},
               "gguf": {"total": 9_263_616, "architecture": "qwen4exp"},
               "siblings": [{"rfilename": "model-fix.gguf"}, {"rfilename": "peft/adapter_model.safetensors"}]}),
        json!({"id": "fixture/Model-35B-A3B-GGUF", "downloads": 30, "pipeline_tag": "text-generation", "tags": ["gguf"],
               "gguf": {"total": 26_817_024, "architecture": "qwen4exp", "context_length": 4096},
               "siblings": [{"rfilename": "Model-35B-A3B-IQ2_XXS.gguf"}, {"rfilename": "Model-35B-A3B-LoRA-F16.gguf"}]}),
        json!({"id": "fixture/Small-1B-GGUF", "downloads": 20, "pipeline_tag": "text-generation", "tags": ["gguf"],
               "gguf": {"total": 1_000_000_000, "architecture": "llama", "context_length": 4096},
               "siblings": [{"rfilename": "Small-1B-Q4_K_M.gguf"}]}),
    ]);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let browse = library.search(None, query("")).await.unwrap();
    assert_eq!(
        ids(&browse),
        [
            "fixture/Fix-LoRA",
            "fixture/Model-35B-A3B-GGUF",
            "fixture/Small-1B-GGUF"
        ],
        "a browse leaves out the speech GGUF no engine runs"
    );
    let adapter = entry(&browse, "fixture/Fix-LoRA");
    assert_eq!(adapter["task"], Value::Null);
    assert_eq!(adapter["quants"], json!([]));
    assert_eq!(adapter["adapters"][0]["file"], "model-fix.gguf");
    assert_eq!(adapter["adapters"][0]["base_model"], "base/Model-35B-A3B");
    let model = entry(&browse, "fixture/Model-35B-A3B-GGUF");
    assert_eq!(model["quants"].as_array().unwrap().len(), 1);
    assert_eq!(model["adapters"][0]["file"], "Model-35B-A3B-LoRA-F16.gguf");
    let chat = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Chat),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert!(
        !ids(&chat).contains(&"fixture/Fix-LoRA"),
        "an adapter has no task"
    );
    let named = library.search(None, query("speech")).await.unwrap();
    assert_eq!(
        entry(&named, "fixture/Speech-GGUF")["quants"][0]["unsupported"],
        "no_engine",
        "a text search shows a row it names with the reason it can't run"
    );
    let small = library
        .search(
            None,
            SearchQuery {
                size: Some(super::listing::Size::Small),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert!(
        !ids(&small).contains(&"fixture/Model-35B-A3B-GGUF"),
        "the hub counts 27M parameters, the name states 35B: {:?}",
        ids(&small)
    );
    assert!(ids(&small).contains(&"fixture/Small-1B-GGUF"));
}

/// Listing rows recorded from Hugging Face for each task-only engine's query.
fn recorded_listing() -> Vec<Value> {
    let recorded: Value =
        serde_json::from_str(include_str!("fixtures/task-engine-listings.json")).unwrap();
    recorded["rows"].as_array().unwrap().clone()
}

#[tokio::test]
async fn a_task_only_engine_lists_the_hub_repositories_laid_out_for_it() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(recorded_listing());
    let library = paged_library(&fixture, 20);
    /// Engine, the hub filter and search text it sends, the task its rows show and the rows.
    type Case = (
        &'static str,
        &'static str,
        Option<&'static str>,
        &'static str,
        &'static [&'static str],
    );
    let cases: &[Case] = &[
        (
            "whisper.cpp",
            "whisper.cpp",
            None,
            "transcription",
            &[
                "givia/whisper-large-v3-turbo-persian",
                "lucasparis1103/distil-whisper-large-v3-ptbr-ggml",
                "rohitag13/whisper-hindi2hinglish-swift-GGUF",
                "armantee/whisper-base-persian-ggml",
                "pejmans21/whisper-large-v3-turbo-persian-ggml",
                "Loudness-ai/urdu-sukhan-asr-v1",
                "MedHachim/whisper-medium-darija-ggml",
                "Pomni/distil-large-v3.5-ggml-allquants",
            ],
        ),
        (
            "parakeet",
            "parakeet.cpp",
            None,
            "transcription",
            &[
                "luizhrocha/parakeet-tdt-0.6b-v3-ptBR-gguf",
                "FluidVoice-Labs/fluid-speech-pro-gguf",
                "mudler/parakeet-cpp-gguf",
                "omi-health/omi-med-stt-v1-gguf",
            ],
        ),
        (
            "kokoros",
            "onnx",
            Some("kokoro"),
            "tts",
            &["fastrtc/kokoro-onnx", "davidchi123/kokoro"],
        ),
        (
            "moonshine",
            "onnx",
            Some("moonshine"),
            "transcription",
            &[
                "moonshine-ai/moonshine-streaming",
                "nenad1002/moonshine-streaming-tiny-official",
                "nenad1002/moonshine-streaming-small-official",
            ],
        ),
        (
            "openmoss",
            "gguf",
            Some("moss"),
            "audio-generation",
            &["ilintar/moss-soundeffect-gguf"],
        ),
        (
            "trellis",
            "gguf",
            Some("trellis"),
            "3d",
            &["ilintar/trellis2-gguf", "biali/trellis2-gguf"],
        ),
        (
            "acestep",
            "gguf",
            Some("ace-step"),
            "audio-generation",
            &["Serveurperso/ACE-Step-1.5-GGUF"],
        ),
        (
            "thinksound",
            "gguf",
            Some("thinksound"),
            "audio-generation",
            &["ilintar/thinksound-gguf"],
        ),
    ];
    let mut bundles: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    for &(engine, filter, search, task, expected) in cases {
        let result = library
            .search(
                None,
                SearchQuery {
                    engine: Some(engine.to_owned()),
                    ..query("")
                },
            )
            .await
            .unwrap();
        let sent = fixture.fake.queries.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            sent.get("filter").map(String::as_str),
            Some(filter),
            "{engine}"
        );
        assert_eq!(sent.get("search").map(String::as_str), search, "{engine}");
        assert!(!sent.contains_key("pipeline_tag"), "{engine}: {sent:?}");
        assert_eq!(ids(&result), expected, "{engine}");
        assert!(
            result["engine_note"]
                .as_str()
                .is_some_and(|note| !note.is_empty()),
            "{engine}: {result}"
        );
        bundles.extend(result["data"].as_array().unwrap().iter().map(|row| {
            let files: Vec<Vec<String>> = row["quants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|quant| {
                    quant["files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|file| file["file"].as_str().unwrap().to_owned())
                        .collect()
                })
                .collect();
            (row["repo"].as_str().unwrap().to_owned(), files)
        }));
        for row in result["data"].as_array().unwrap() {
            assert_eq!(row["task"], task, "{engine}: {row}");
            let quants = row["quants"].as_array().unwrap();
            assert!(!quants.is_empty(), "{engine}: {row}");
            for quant in quants {
                assert!(
                    quant["engines"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|name| Engine::parse(name.as_str().unwrap())
                            .and_then(engine_listing)
                            .is_some()),
                    "{engine}: {quant}"
                );
            }
        }
    }
    let pairs = |repo: &str| {
        let mut pairs = bundles[repo].clone();
        pairs.sort();
        pairs
    };
    assert_eq!(
        pairs("davidchi123/kokoro"),
        [
            ["kokoro-v1.0.onnx", "voices-v1.0.bin"],
            ["kokoro-v1.1-zh.onnx", "voices-v1.1-zh.bin"]
        ],
        "a model pairs with the voice pack of its own version"
    );
    assert_eq!(
        pairs("nenad1002/moonshine-streaming-tiny-official")[0][0],
        "encoder.ort",
        "a mirror of a known set matches from its own folder"
    );
    assert_eq!(
        pairs("biali/trellis2-gguf"),
        pairs("ilintar/trellis2-gguf"),
        "an exact mirror lists the same sets, and a set's components don't run alone"
    );
    assert_eq!(pairs("ilintar/trellis2-gguf").len(), 3);
    assert_eq!(
        pairs("ilintar/moss-soundeffect-gguf"),
        [[
            "moss-soundeffect-2.0.gguf",
            "moss-soundeffect-2.0.extras.gguf"
        ]],
        "the sidecar never stands alone"
    );
}

#[tokio::test]
async fn a_task_browse_merges_the_listings_of_the_engines_that_serve_it() {
    let fixture = fixture().await;
    let trending: Value = serde_json::from_str(include_str!("fixtures/tts-trending.json")).unwrap();
    let mut rows = trending["rows"].as_array().unwrap().clone();
    rows.extend(recorded_listing());
    *fixture.fake.listing.lock().unwrap() = Some(rows);
    let library = paged_library(&fixture, 20);
    let cases: &[(Task, &[&str], &[&str])] = &[
        (
            Task::Tts,
            &["kokoros", "openmoss"],
            &["fastrtc/kokoro-onnx", "davidchi123/kokoro"],
        ),
        (
            Task::Transcription,
            &[
                "whisper.cpp",
                "parakeet.cpp",
                "moonshine",
                "futo-transcribe.cpp",
            ],
            &[
                "givia/whisper-large-v3-turbo-persian",
                "luizhrocha/parakeet-tdt-0.6b-v3-ptBR-gguf",
                "moonshine-ai/moonshine-streaming",
            ],
        ),
    ];
    for &(task, engines, expected) in cases {
        let mut seen: Vec<String> = Vec::new();
        let mut cursor = None;
        for _ in 0..40 {
            let result = library
                .search(
                    None,
                    SearchQuery {
                        task: Some(task),
                        limit: Some(5),
                        cursor: cursor.clone(),
                        ..query("")
                    },
                )
                .await
                .unwrap();
            assert!(
                result["engine_note"]
                    .as_str()
                    .is_some_and(|note| note.contains("merges")),
                "{task:?}: {result}"
            );
            let data = result["data"].as_array().unwrap();
            for row in data {
                assert_eq!(row["task"], json!(task), "{row}");
                assert!(
                    row["quants"].as_array().unwrap().iter().any(|quant| {
                        quant["unsupported"].is_null()
                            && !quant["engines"].as_array().unwrap().is_empty()
                    }),
                    "a browse lists only what an engine runs: {row}"
                );
            }
            seen.extend(
                data.iter()
                    .map(|row| row["repo"].as_str().unwrap().to_owned()),
            );
            match result["page"]["next_cursor"].as_str() {
                Some(next) => {
                    assert_eq!(next.split('~').count(), engines.len() + 1, "{next}");
                    if result["page"]["partial"] == false {
                        assert_eq!(data.len(), 5, "a full page is exact");
                    }
                    cursor = Some(next.to_owned());
                }
                None => break,
            }
        }
        let unique: BTreeSet<&String> = seen.iter().collect();
        assert_eq!(unique.len(), seen.len(), "no page repeats a row: {seen:?}");
        for repo in expected {
            assert!(
                seen.iter().any(|id| id == repo),
                "{task:?} lists {repo}: {seen:?}"
            );
        }
        for engine in engines {
            let alone = library
                .search(
                    None,
                    SearchQuery {
                        task: Some(task),
                        engine: Some((*engine).to_owned()),
                        limit: Some(20),
                        ..query("")
                    },
                )
                .await
                .unwrap();
            for repo in ids(&alone) {
                assert!(
                    seen.iter().any(|id| id == repo),
                    "{task:?} lists what {engine} lists alone: {repo}"
                );
            }
        }
    }
    assert!(
        !fixture.fake.queries.lock().unwrap().iter().any(|sent| sent
            .get("search")
            .is_some_and(|text| text == "kokoro")
            && sent.contains_key("pipeline_tag")),
        "an engine's listing sends its own query, without the task's pipeline tag"
    );
}

#[tokio::test]
async fn a_companion_gguf_without_a_context_length_is_no_build() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let result = library
        .search(
            None,
            SearchQuery {
                repo: Some(COMPANION_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let row = entry(&result, COMPANION_REPO);
    assert!(
        row["quants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|quant| quant["file"] != "audio.gguf"),
        "{row}"
    );
    let language = quant(row, "language-Q8_0.gguf");
    assert!(language["unsupported"].is_null(), "{row}");
    assert_eq!(language["engines"][0], "llama.cpp");
}

/// The recorded hub rows of speech-recognition GGUF repositories and of vision chat builds
/// whose summary describes their projector.
fn recorded_language_models() -> Vec<Value> {
    let recorded: Value =
        serde_json::from_str(include_str!("fixtures/asr-vision-gguf.json")).unwrap();
    recorded["rows"].as_array().unwrap().clone()
}

fn runnable(row: &Value) -> Vec<&Value> {
    row["quants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|quant| quant["unsupported"].is_null())
        .collect()
}

#[tokio::test]
async fn gguf_language_models_run_on_llama_cpp_whatever_the_hub_tags_or_summarises() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(recorded_language_models());
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let speech = [
        "ggml-org/Qwen3-ASR-1.7B-GGUF",
        "AtomicChat/NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-GGUF",
        "microsoft/VibeVoice-ASR-BitNet",
    ];
    let transcription = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Transcription),
                limit: Some(20),
                ..query("")
            },
        )
        .await
        .unwrap();
    for repo in speech {
        let row = entry(&transcription, repo);
        let builds = runnable(row);
        assert!(!builds.is_empty(), "{row}");
        assert!(
            builds
                .iter()
                .all(|quant| quant["engines"][0] == "llama.cpp"),
            "{row}"
        );
    }
    assert!(
        !ids(&transcription).contains(&"esatapedico/Qwen3.8-27B-NVFP4-MTP-GGUF"),
        "{transcription}"
    );
    let browse = library.search(None, query("")).await.unwrap();
    let vision = entry(&browse, "esatapedico/Qwen3.8-27B-NVFP4-MTP-GGUF");
    assert_eq!(vision["task"], "chat");
    assert_eq!(runnable(vision).len(), 9, "{vision}");
    let named = library.search(None, query("qwen3.8")).await.unwrap();
    let vision = entry(&named, "esatapedico/Qwen3.8-27B-NVFP4-MTP-GGUF");
    assert_eq!(runnable(vision).len(), 9, "{vision}");
}

#[tokio::test]
async fn a_speech_recognition_language_model_opens_pulls_and_updates_on_llama_cpp() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(vec![
        json!({"id": ASR_REPO, "pipeline_tag": "automatic-speech-recognition", "tags": ["gguf"],
               "gguf": {"total": 2_031_739_904_u64, "architecture": "qwen3vl", "context_length": 65536}}),
        json!({"id": CLIP_SUMMARY_REPO, "pipeline_tag": "text-generation", "tags": ["gguf"],
               "gguf": {"total": 460_730_096, "architecture": "clip"}}),
    ]);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let opened = |repo: &str| {
        let library = library.clone();
        let repo = repo.to_owned();
        async move {
            library
                .search(
                    None,
                    SearchQuery {
                        repo: Some(repo),
                        ..query("")
                    },
                )
                .await
                .unwrap()
        }
    };
    let speech = opened(ASR_REPO).await;
    let row = entry(&speech, ASR_REPO);
    assert_eq!(row["task"], "transcription");
    let build = quant(row, "Speech-ASR-Q8_0.gguf");
    assert!(build["unsupported"].is_null(), "{row}");
    assert_eq!(build["engines"][0], "llama.cpp");
    assert_eq!(
        build["projectors"][0]["file"],
        "mmproj-Speech-ASR-Q8_0.gguf"
    );
    let vision = opened(CLIP_SUMMARY_REPO).await;
    let row = entry(&vision, CLIP_SUMMARY_REPO);
    assert_eq!(row["task"], "chat");
    for file in ["Vision-NVFP4-HIGH.gguf", "Vision-NVFP4-LOW.gguf"] {
        let build = quant(row, file);
        assert!(build["unsupported"].is_null(), "{row}");
        assert_eq!(build["engines"][0], "llama.cpp");
    }

    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let pulled = library
        .pull(
            store.clone(),
            PullRequest {
                repo: ASR_REPO.into(),
                file: Some("Speech-ASR-Q8_0.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await;
    assert!(pulled.is_ok(), "{pulled:?}");
    // Its own series' header, read on opening, says this file is an audio encoder of an
    // architecture without a context length, which llama.cpp can't load.
    assert!(
        entry(&speech, ASR_REPO)["quants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|quant| quant["file"] != "Speech-ASR-Encoder-F16.gguf"),
        "{speech}"
    );
    let refused = library
        .pull(
            store.clone(),
            PullRequest {
                repo: ASR_REPO.into(),
                file: Some("Speech-ASR-Encoder-F16.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, "library_companion_file");
    let update = library
        .update_files(
            &store,
            ASR_REPO,
            "Speech-ASR-Q8_0.gguf",
            &super::KeptCompanions {
                projector: Some("mmproj-Speech-ASR-Q8_0.gguf".into()),
                ..super::KeptCompanions::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        update.files,
        ["Speech-ASR-Q8_0.gguf", "mmproj-Speech-ASR-Q8_0.gguf"]
    );
}

#[tokio::test]
async fn an_opened_repository_reads_one_header_per_name_series_before_choosing_its_builds() {
    let fixture = fixture().await;
    let recorded: Value =
        serde_json::from_str(include_str!("fixtures/nemotron-transcribe-gguf.json")).unwrap();
    *fixture.fake.listing.lock().unwrap() = Some(recorded["rows"].as_array().unwrap().clone());
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let mut opened = Vec::new();
    for repo in NEMOTRON_REPOS {
        let before = fixture.fake.header_requests.load(Ordering::Acquire);
        let result = library
            .search(
                Some(store.clone()),
                SearchQuery {
                    repo: Some(repo.into()),
                    ..query("")
                },
            )
            .await
            .unwrap();
        let row = entry(&result, repo).clone();
        let reads = fixture.fake.header_requests.load(Ordering::Acquire) - before;
        let builds: Vec<&str> = row["quants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|quant| quant["file"].as_str().unwrap())
            .collect();
        assert!(
            builds.iter().all(|file| !file.contains("Encoder")),
            "an encoder is no build: {row}"
        );
        for quant in row["quants"].as_array().unwrap() {
            assert_eq!(quant["engines"][0], "llama.cpp", "{row}");
            assert_eq!(quant["pullable"], true, "{row}");
            assert_eq!(
                quant["projectors"],
                json!([]),
                "a nemo-speech encoder is no projector"
            );
        }
        opened.push((builds.len(), reads, row));
    }
    let (count, reads, nvidia) = &opened[0];
    assert_eq!(*count, 2, "{nvidia}");
    assert_eq!(
        *reads, 3,
        "one header each for the drafter, the encoder and the builds"
    );
    assert_eq!(nvidia["estimate"]["label"], "IQ4_NL", "{nvidia}");
    let build = quant(nvidia, "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-IQ4_NL.gguf");
    assert_eq!(
        build["drafters"][0]["file"],
        "NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-DFlash2-BF16.gguf"
    );
    assert_eq!(build["drafters"][0]["kind"], "dflash");
    let (count, reads, jmica) = &opened[1];
    assert_eq!(*count, 4, "{jmica}");
    assert_eq!(*reads, 2, "the encoder and one build of the series");
    let (count, _, rocmfpx) = &opened[2];
    assert_eq!(*count, 3, "{rocmfpx}");

    let refused = library
        .pull(
            store.clone(),
            PullRequest {
                repo: NEMOTRON_REPOS[0].into(),
                file: Some("NVIDIA-Nemotron-3.5-Transcribe-30B-A4B-Encoder-F16.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, "library_companion_file");
}

#[tokio::test]
async fn a_reranker_tagged_text_classification_is_listed_for_rerank() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(vec![
        json!({"id": RERANKER_REPO, "pipeline_tag": "text-classification", "tags": ["gguf"],
               "gguf": {"total": 567_753_729, "architecture": "bert", "context_length": 8192, "causal": false},
               "siblings": [{"rfilename": "bge-reranker-v2-m3-Q8_0.gguf"}]}),
    ]);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let listed = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Classify),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert!(!ids(&listed).contains(&RERANKER_REPO), "{listed}");
    let listed = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Rerank),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert!(ids(&listed).contains(&RERANKER_REPO), "{listed}");
    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some(RERANKER_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let row = entry(&opened, RERANKER_REPO);
    assert_eq!(row["task"], "rerank");
    let build = quant(row, "bge-reranker-v2-m3-Q8_0.gguf");
    assert_eq!(build["unsupported"], Value::Null, "{row}");
    assert_eq!(build["engines"], json!(["llama.cpp"]));
}

#[test]
fn a_ranking_repository_runs_only_builds_that_kept_their_ranking_head() {
    let engines = |task, pooling| {
        let mut header = test_gguf::Gguf::model("qwen3", Some("Ranker"), 3);
        if let Some(pooling) = pooling {
            header = header.u32("qwen3.pooling_type", pooling);
        }
        let evidence = header.tokens(4).evidence(false);
        let variant = super::quant::Variant {
            primary: "Ranker-Q8_0.gguf".into(),
            header: Some(super::quant::ModelHeader {
                architecture: evidence.architecture.unwrap(),
                language: evidence.context_length.is_some(),
                encoder: evidence.causal == Some(false),
                pooling: evidence.pooling_type,
            }),
            ..Default::default()
        };
        super::gguf_engines("fixture/Ranker-GGUF", Some(task), None, &variant)
    };
    assert_eq!(engines(Task::Rerank, Some(4)), [Engine::LlamaCpp]);
    assert_eq!(engines(Task::Classify, Some(4)), [Engine::LlamaCpp]);
    assert!(engines(Task::Rerank, None).is_empty());
}

#[tokio::test]
async fn an_adapter_only_repository_has_no_task_when_opened_or_named() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(vec![
        json!({"id": LORA_ONLY_REPO, "pipeline_tag": "text-generation", "tags": ["gguf", "lora"],
               "gguf": {"total": 9_263_616, "architecture": "qwen4exp"},
               "siblings": [{"rfilename": "multilingual-fix.gguf"}]}),
    ]);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let opened = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(LORA_ONLY_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let row = entry(&opened, LORA_ONLY_REPO);
    assert_eq!(row["task"], Value::Null, "{row}");
    assert_eq!(row["quants"], json!([]));
    assert_eq!(row["adapters"][0]["file"], "multilingual-fix.gguf");
    for text in ["multilingual", LORA_ONLY_REPO] {
        let named = library
            .search(Some(store.clone()), query(text))
            .await
            .unwrap();
        assert_eq!(
            entry(&named, LORA_ONLY_REPO)["task"],
            Value::Null,
            "{named}"
        );
    }
}

/// A transcription listing in trending order: whisper.cpp repositories, checkpoints no Juiced
/// engine runs for the task, and one speech-recognition GGUF that runs on llama.cpp.
fn transcription_listing() -> Vec<Value> {
    let whisper = |id: &str, score: u64| {
        json!({"id": id, "trendingScore": score, "pipeline_tag": "automatic-speech-recognition",
               "tags": ["whisper.cpp"], "siblings": [{"rfilename": "ggml-base.bin"}]})
    };
    let checkpoint = |index: usize, score: u64| {
        json!({"id": format!("fixture/Speech-Checkpoint-{index}"), "trendingScore": score,
               "pipeline_tag": "automatic-speech-recognition", "tags": ["safetensors"],
               "siblings": [{"rfilename": "config.json"}, {"rfilename": "model.safetensors"}]})
    };
    let mut rows = vec![whisper("fixture/Whisper-Hot-ggml", 30)];
    rows.extend((0..20).map(|index| checkpoint(index, 20 - index as u64)));
    rows.push(json!({"id": "fixture/Speech-LM-GGUF", "trendingScore": 1,
        "pipeline_tag": "automatic-speech-recognition", "tags": ["gguf"],
        "gguf": {"total": 2_000_000_000_u64, "architecture": "qwen3vl", "context_length": 65536},
        "siblings": [{"rfilename": "Speech-LM-Q8_0.gguf"}, {"rfilename": "mmproj-Speech-LM-Q8_0.gguf"}]}));
    rows.push(whisper("fixture/Whisper-Cold-ggml", 0));
    rows.push(whisper("fixture/Whisper-Colder-ggml", 0));
    rows.extend((20..50).map(|index| checkpoint(index, 0)));
    rows
}

/// Every page of a browse until it ends, at most `pages`, with the last page's note.
async fn walk(library: &Library, query: SearchQuery, pages: usize) -> (Vec<String>, Value) {
    let mut seen = Vec::new();
    let mut cursor = None;
    for _ in 0..pages {
        let page = library
            .search(
                None,
                SearchQuery {
                    cursor: cursor.clone(),
                    ..query.clone()
                },
            )
            .await
            .unwrap();
        seen.extend(ids(&page).into_iter().map(str::to_owned));
        cursor = page["page"]["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            return (seen, page["engine_note"].clone());
        }
    }
    panic!("the browse did not end within {pages} pages: {seen:?}");
}

#[tokio::test]
async fn a_merged_task_browse_ends_once_its_engine_listings_and_matches_run_out() {
    let fixture = fixture().await;
    *fixture.fake.listing.lock().unwrap() = Some(transcription_listing());
    let library = paged_library(&fixture, 4);
    let mut expected = [
        "fixture/Speech-LM-GGUF",
        "fixture/Whisper-Cold-ggml",
        "fixture/Whisper-Colder-ggml",
        "fixture/Whisper-Hot-ggml",
    ];
    expected.sort_unstable();
    for limit in [1, 2, 4] {
        let (seen, note) = walk(
            &library,
            SearchQuery {
                task: Some(Task::Transcription),
                limit: Some(limit),
                ..query("")
            },
            12,
        )
        .await;
        let mut sorted = seen.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, expected, "limit {limit}: {seen:?}");
        let note = note.as_str().unwrap_or_default();
        assert!(
            note.contains("the list ends here") && note.contains("automatic-speech-recognition"),
            "limit {limit}: {note}"
        );
    }
}

#[tokio::test]
async fn a_merged_task_browse_serves_no_empty_page_while_an_engine_listing_has_rows() {
    let fixture = fixture().await;
    let mut rows = transcription_listing();
    // An engine listing whose tail is pages of repositories with no file Juiced runs.
    rows.extend((0..30).map(|index| {
        json!({"id": format!("fixture/Whisper-Notes-{index}"), "trendingScore": 0,
               "pipeline_tag": "automatic-speech-recognition", "tags": ["whisper.cpp"],
               "siblings": [{"rfilename": "README.md"}]})
    }));
    *fixture.fake.listing.lock().unwrap() = Some(rows);
    let library = paged_library(&fixture, 4);
    let mut cursor = None;
    let mut pages = Vec::new();
    for _ in 0..12 {
        let page = library
            .search(
                None,
                SearchQuery {
                    task: Some(Task::Transcription),
                    limit: Some(4),
                    cursor: cursor.clone(),
                    ..query("")
                },
            )
            .await
            .unwrap();
        pages.push(ids(&page).len());
        cursor = page["page"]["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert!(cursor.is_none(), "the browse did not end: {pages:?}");
    assert_eq!(pages.iter().sum::<usize>(), 4, "{pages:?}");
    assert!(
        pages[..pages.len() - 1].iter().all(|rows| *rows > 0),
        "only the page that ends the list may be empty: {pages:?}"
    );
}

#[tokio::test]
async fn bounded_upstream_failures_are_reported_without_failing_the_search() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    for (mode, code) in [
        (SLOW, "huggingface_timeout"),
        (MALFORMED, "huggingface_malformed"),
        (OVERSIZED, "huggingface_response_too_large"),
    ] {
        fixture.fake.mode.store(mode, Ordering::Release);
        let started = Instant::now();
        let result = library
            .search(None, query(&format!("qwen3 {mode}")))
            .await
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(result["sources"]["huggingface"]["status"], "unavailable");
        assert_eq!(result["sources"]["huggingface"]["error"], code);
        assert_eq!(result["sources"]["local"]["status"], "unavailable");
    }
    fixture.fake.mode.store(MALFORMED, Ordering::Release);
    let result = library.search(None, query("qwen3")).await.unwrap();
    assert_eq!(result["data"], json!([]));
    assert_eq!(result["page"]["next_cursor"], Value::Null);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let error = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SINGLE_REPO.into(),
                file: Some("Tiny-Q4_K_M.gguf".into()),
                files: None,
                revision: None,
                expected_generation: store.generation(),
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (StatusCode::BAD_GATEWAY, "huggingface_malformed")
    );
    fixture.fake.mode.store(SLOW, Ordering::Release);
    let started = Instant::now();
    let error = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SINGLE_REPO.into(),
                file: Some("Tiny-Q4_K_M.gguf".into()),
                files: None,
                revision: Some(REVISION.into()),
                expected_generation: store.generation(),
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(
        (error.status, error.code),
        (StatusCode::GATEWAY_TIMEOUT, "huggingface_timeout")
    );
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn offline_policy_serves_local_files_without_network() {
    let fixture = fixture().await;
    let online = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let started = online
        .pull(
            store.clone(),
            PullRequest {
                repo: SINGLE_REPO.into(),
                file: Some("Tiny-Q4_K_M.gguf".into()),
                files: None,
                revision: None,
                expected_generation: store.generation(),
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        wait_for_pull(&online, started["pull"].as_str().unwrap()).await["state"],
        "complete"
    );
    let requests = (
        fixture.fake.search_requests.load(Ordering::Acquire),
        fixture.fake.info_requests.load(Ordering::Acquire),
    );
    let offline = library(&fixture, SourcePolicy::Offline, None);
    let result = offline
        .search(Some(store.clone()), query("tiny"))
        .await
        .unwrap();
    assert_eq!(result["offline"], true);
    assert_eq!(result["sources"]["huggingface"]["status"], "offline");
    assert_eq!(
        result["sources"]["huggingface"]["error"],
        "huggingface_offline"
    );
    let local = entry(&result, SINGLE_REPO);
    assert_eq!(local["source"], "local");
    assert_eq!(local["metadata"], "local");
    assert_eq!(local["revision"], REVISION);
    let tiny = quant(local, "Tiny-Q4_K_M.gguf");
    assert_eq!(tiny["local"]["present"], true);
    assert_eq!(tiny["pullable"], false);
    assert_eq!(
        tiny["sha256"],
        digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf"))
    );
    let front = offline
        .search(Some(store.clone()), query(""))
        .await
        .unwrap();
    assert_eq!(
        ids(&front),
        [SINGLE_REPO],
        "offline, the files on disk are all there is to list"
    );
    assert_eq!(
        (
            fixture.fake.search_requests.load(Ordering::Acquire),
            fixture.fake.info_requests.load(Ordering::Acquire),
        ),
        requests
    );
    let offline_directory = tempfile::tempdir().unwrap();
    let offline_store = self::store(&offline_directory, SourcePolicy::Offline);
    let error = online
        .pull(
            offline_store.clone(),
            PullRequest {
                repo: SINGLE_REPO.into(),
                file: Some("Tiny-Q4_K_M.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (StatusCode::FORBIDDEN, "artifact_offline")
    );
    let blocked = library(&fixture, SourcePolicy::PublicHttps, None);
    let result = blocked.search(None, query("qwen3")).await.unwrap();
    assert_eq!(result["sources"]["huggingface"]["status"], "blocked");
    assert_eq!(
        result["sources"]["huggingface"]["error"],
        "huggingface_source_policy"
    );
}

#[tokio::test]
async fn split_pull_pins_revision_queues_parts_and_publishes_one_set() {
    let fixture = fixture().await;
    let library = library(
        &fixture,
        SourcePolicy::AllowLoopbackHttp,
        Some("hub-secret-token"),
    );
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    hold(&fixture, true);
    let stale = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SPLIT_REPO.into(),
                file: Some("Split-Q4_K_M-00002-of-00003.gguf".into()),
                files: None,
                revision: None,
                expected_generation: store.generation() + 1,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(stale.code, "artifact_revision_conflict");
    let started = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SPLIT_REPO.into(),
                file: Some("Split-Q4_K_M-00002-of-00003.gguf".into()),
                files: None,
                revision: None,
                expected_generation: store.generation(),
                then: None,
                skip_projector: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(started["revision"], REVISION);
    assert_eq!(started["label"], "Q4_K_M");
    assert_eq!(started["file"], "Split-Q4_K_M-00001-of-00003.gguf");
    assert_eq!(started["provenance"]["repo"], SPLIT_REPO);
    assert_eq!(started["files"].as_array().unwrap().len(), 3);
    assert_eq!(started["files"][2]["state"], "queued");
    assert_eq!(started["jobs"].as_array().unwrap().len(), 2);
    for (index, part) in started["files"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            part["source_url"],
            format!(
                "{}{SPLIT_REPO}/resolve/{REVISION}/Split-Q4_K_M-0000{}-of-00003.gguf",
                fixture.base,
                index + 1
            )
        );
    }
    let set = started["set"].as_str().unwrap().to_owned();
    assert_eq!(started["set_state"], "pending");
    let id = started["pull"].as_str().unwrap().to_owned();
    let repeated = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SPLIT_REPO.into(),
                file: None,
                files: Some(vec!["Split-Q4_K_M-00003-of-00003.gguf".into()]),
                revision: Some(REVISION.into()),
                expected_generation: 0,
                then: None,
                skip_projector: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(repeated["pull"], id);
    assert_eq!(repeated["reused_pull"], true);
    hold(&fixture, false);
    let finished = wait_for_pull(&library, &id).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    assert_eq!(finished["set_state"], "published");
    let published = store.artifact_set(&set).unwrap();
    assert_eq!(
        published.specification.primary,
        "Split-Q4_K_M-00001-of-00003.gguf"
    );
    assert_eq!(published.specification.origin.importer_id, "huggingface");
    assert_eq!(published.specification.origin.source_revision, REVISION);
    let roles: Vec<_> = published
        .specification
        .members
        .iter()
        .map(|member| (member.name.as_str(), member.role))
        .collect();
    assert_eq!(
        roles,
        [
            ("Split-Q4_K_M-00001-of-00003.gguf", ArtifactRole::Model),
            (
                "Split-Q4_K_M-00002-of-00003.gguf",
                ArtifactRole::WeightShard
            ),
            (
                "Split-Q4_K_M-00003-of-00003.gguf",
                ArtifactRole::WeightShard
            ),
        ]
    );
    assert!(published.members_present);
    let downloads = fixture.fake.download_requests.load(Ordering::Acquire);
    assert_eq!(downloads, 3);
    let observed = fixture.fake.authorization.lock().unwrap().clone();
    assert!(
        observed
            .iter()
            .filter(|(_, api)| !*api)
            .all(|(authorization, _)| authorization.is_empty())
    );
    let result = library
        .search(Some(store.clone()), query("split"))
        .await
        .unwrap();
    let three = quant(
        entry(&result, SPLIT_REPO),
        "Split-Q4_K_M-00001-of-00003.gguf",
    );
    assert_eq!(three["local"]["present"], true);
    assert_eq!(three["local"]["present_files"], 3);
    assert_eq!(three["local"]["set"], set);
    assert_eq!(three["jobs"], json!([]));
    let again = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SPLIT_REPO.into(),
                file: Some("Split-Q4_K_M-00001-of-00003.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: true,
            },
        )
        .await
        .unwrap();
    assert!(
        again["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|part| part["state"] == "present")
    );
    assert_eq!(
        wait_for_pull(&library, again["pull"].as_str().unwrap()).await["set_state"],
        "published"
    );
    assert_eq!(
        fixture.fake.download_requests.load(Ordering::Acquire),
        downloads
    );
}

#[tokio::test]
async fn active_downloads_are_marked_and_reused_by_later_pulls() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    hold(&fixture, true);
    let job = store
        .start_download(
            DownloadRequest {
                source_url: format!(
                    "{}{SINGLE_REPO}/resolve/{REVISION}/Tiny-Q4_K_M.gguf",
                    fixture.base
                ),
                expected_sha256: digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf")),
                expected_bytes: Some(50_000),
                maximum_bytes: 50_000,
            },
            store.generation(),
        )
        .unwrap();
    let result = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(SINGLE_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let tiny = quant(entry(&result, SINGLE_REPO), "Tiny-Q4_K_M.gguf");
    assert_eq!(tiny["jobs"][0]["id"], job.id);
    assert_eq!(tiny["jobs"][0]["writer_active"], true);
    assert_eq!(tiny["local"]["present"], false);
    let reused = library
        .pull(
            store.clone(),
            PullRequest {
                repo: SINGLE_REPO.into(),
                file: Some("Tiny-Q4_K_M.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(reused["files"][0]["job"], job.id);
    assert_eq!(reused["files"][0]["reused_job"], true);
    assert_eq!(reused["set"], Value::Null);
    hold(&fixture, false);
    let finished = wait_for_pull(&library, reused["pull"].as_str().unwrap()).await;
    assert_eq!(finished["state"], "complete");
    assert_eq!(finished["files"][0]["state"], "present");
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 1);
}

fn tiny_pull() -> PullRequest {
    PullRequest {
        repo: SINGLE_REPO.into(),
        file: Some("Tiny-Q4_K_M.gguf".into()),
        files: None,
        revision: None,
        expected_generation: 0,
        then: None,
        skip_projector: false,
    }
}

#[tokio::test]
async fn a_dropped_connection_resumes_instead_of_failing_the_pull() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    fixture.fake.mode.store(DROP_ONCE, Ordering::Release);
    let started = library.pull(store.clone(), tiny_pull()).await.unwrap();
    let job = started["files"][0]["job"].as_str().unwrap().to_owned();
    let finished = wait_for_pull(&library, started["pull"].as_str().unwrap()).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    assert_eq!(finished["files"][0]["job"], job);
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn a_new_pull_picks_up_the_bytes_of_a_download_whose_connection_dropped() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    fixture.fake.mode.store(DROP_ONCE, Ordering::Release);
    let dropped = store
        .start_download(
            DownloadRequest {
                source_url: format!(
                    "{}{SINGLE_REPO}/resolve/{REVISION}/Tiny-Q4_K_M.gguf",
                    fixture.base
                ),
                expected_sha256: digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf")),
                expected_bytes: Some(50_000),
                maximum_bytes: 50_000,
            },
            store.generation(),
        )
        .unwrap();
    let failed = tokio::time::timeout(Duration::from_secs(5), store.wait(&dropped.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.error.as_deref(), Some("artifact_network"));
    assert!(failed.downloaded_bytes > 0);
    let pulled = library.pull(store.clone(), tiny_pull()).await.unwrap();
    assert_eq!(pulled["files"][0]["job"], dropped.id);
    assert_eq!(pulled["files"][0]["reused_job"], true);
    let finished = wait_for_pull(&library, pulled["pull"].as_str().unwrap()).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn resuming_a_failed_pull_continues_its_dropped_part_and_its_follow_up() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    fixture.fake.mode.store(DROP_ONCE, Ordering::Release);
    let request = DownloadRequest {
        source_url: format!(
            "{}{SINGLE_REPO}/resolve/{REVISION}/Tiny-Q4_K_M.gguf",
            fixture.base
        ),
        expected_sha256: digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf")),
        expected_bytes: Some(50_000),
        maximum_bytes: 50_000,
    };
    let dropped = store
        .start_download(request.clone(), store.generation())
        .unwrap();
    let failed = tokio::time::timeout(Duration::from_secs(5), store.wait(&dropped.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.error.as_deref(), Some("artifact_network"));
    // The record a pull leaves after its resumes ran out.
    library
        .pulls
        .lock()
        .unwrap()
        .push(Arc::new(Mutex::new(PullRecord {
            id: "failedpull".into(),
            key: format!("{SINGLE_REPO}@{REVISION}:Tiny-Q4_K_M.gguf"),
            repo: SINGLE_REPO.into(),
            revision: REVISION.into(),
            label: Some("Q4_K_M".into()),
            parts: vec![Part {
                file: "Tiny-Q4_K_M.gguf".into(),
                name: None,
                request,
                status: PartStatus::Failed("artifact_network"),
            }],
            set: None,
            checkpoint: None,
            follow_up: Some(follow_up::Saved {
                then: FollowUp::Add {
                    id: None,
                    policy: crate::config::Policy::OnDemand,
                    engine: None,
                },
                outcome: FollowUpOutcome::failed("download_failed", "The download didn't finish."),
            }),
            released: false,
            removed: false,
        })));
    assert_eq!(library.pull_view("failedpull").unwrap()["state"], "failed");
    let resumed = library.resume_pull(store.clone(), "failedpull").unwrap();
    assert_eq!(resumed["files"][0]["job"], dropped.id);
    assert_eq!(resumed["then"]["state"], "pending");
    let finished = wait_for_pull(&library, "failedpull").await;
    assert_eq!(finished["state"], "complete", "{finished}");
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 2);
    let again = library.resume_pull(store, "failedpull").unwrap_err();
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn pull_rejects_ambiguous_incomplete_unverifiable_and_unknown_files() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let request =
        |file: Option<&str>, files: Option<Vec<&str>>, revision: Option<&str>| PullRequest {
            repo: SPLIT_REPO.into(),
            file: file.map(str::to_owned),
            files: files.map(|files| files.into_iter().map(str::to_owned).collect()),
            revision: revision.map(str::to_owned),
            expected_generation: 0,
            then: None,
            skip_projector: false,
        };
    for (request, status, code) in [
        (
            request(None, None, None),
            StatusCode::BAD_REQUEST,
            "invalid_library_pull",
        ),
        (
            request(Some("../x.gguf"), None, None),
            StatusCode::BAD_REQUEST,
            "invalid_library_pull",
        ),
        (
            request(Some("a.gguf"), None, Some("main")),
            StatusCode::BAD_REQUEST,
            "invalid_library_pull",
        ),
        (
            request(
                None,
                Some(vec![
                    "Split-IQ4_NL.gguf",
                    "Split-Q4_K_M-00001-of-00003.gguf",
                ]),
                None,
            ),
            StatusCode::BAD_REQUEST,
            "invalid_library_pull",
        ),
        (
            request(Some("Split-Q8_0-00001-of-00002.gguf"), None, None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "library_split_incomplete",
        ),
        (
            request(Some("Split-F16.gguf"), None, None),
            StatusCode::UNPROCESSABLE_ENTITY,
            "library_file_unverifiable",
        ),
        (
            request(Some("mmproj-Split-F16.gguf"), None, None),
            StatusCode::NOT_FOUND,
            "library_file_not_found",
        ),
        (
            request(Some("Absent-Q4_0.gguf"), None, None),
            StatusCode::NOT_FOUND,
            "library_file_not_found",
        ),
        (
            request(
                Some("Split-IQ4_NL.gguf"),
                None,
                Some("fedcba9876543210fedcba9876543210fedcba98"),
            ),
            StatusCode::NOT_FOUND,
            "library_repo_not_found",
        ),
    ] {
        let error = library.pull(store.clone(), request).await.unwrap_err();
        assert_eq!((error.status, error.code), (status, code));
    }
    let mut missing = request(Some("x.gguf"), None, None);
    missing.repo = "fixture/Missing".into();
    let error = library.pull(store.clone(), missing).await.unwrap_err();
    assert_eq!(error.code, "library_repo_not_found");
    assert_eq!(fixture.fake.download_requests.load(Ordering::Acquire), 0);
    assert_eq!(store.generation(), 0);
    assert_eq!(
        library
            .pull_view("00000000000000000000000000000000")
            .unwrap_err()
            .code,
        "library_pull_not_found"
    );
}

#[tokio::test]
async fn hub_skipped_search_reads_only_the_cache() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let fast = |q: &str| SearchQuery {
        hub: Some(false),
        ..query(q)
    };
    let cold = library
        .search(Some(store.clone()), fast("fixture"))
        .await
        .unwrap();
    assert_eq!(cold["sources"]["huggingface"]["status"], "skipped");
    assert_eq!(cold["page"]["next_cursor"], Value::Null);
    assert_eq!(fixture.fake.search_requests.load(Ordering::Acquire), 0);
    assert_eq!(fixture.fake.info_requests.load(Ordering::Acquire), 0);
    assert!(
        cold["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["source"] != "huggingface")
    );
    let full = library
        .search(Some(store.clone()), query("fixture"))
        .await
        .unwrap();
    let requests = (
        fixture.fake.search_requests.load(Ordering::Acquire),
        fixture.fake.info_requests.load(Ordering::Acquire),
    );
    let warm = library
        .search(Some(store.clone()), fast("fixture"))
        .await
        .unwrap();
    assert_eq!(warm["sources"]["huggingface"]["status"], "skipped");
    assert_eq!(ids(&warm), ids(&full), "a cached page answers at once");
    assert_eq!(warm["page"]["next_cursor"], full["page"]["next_cursor"]);
    assert_eq!(
        (
            fixture.fake.search_requests.load(Ordering::Acquire),
            fixture.fake.info_requests.load(Ordering::Acquire),
        ),
        requests
    );
}

#[test]
fn a_search_names_only_layouts_a_gguf_listing_cannot_stand_for() {
    let named = |text: &str| {
        let terms: Vec<String> = text
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        layouts::known().named(&terms)
    };
    for text in [
        "qwen3", "it", "q", "en", "gemma", "granite", "embed", "sd-turbo",
    ] {
        assert!(
            named(text).is_empty(),
            "{text:?} named the curated repositories {:?}",
            named(text)
        );
    }
    assert_eq!(named("kokoro"), ["mikkoph/kokoro-onnx"]);
    assert_eq!(named("kokoro-v1"), ["mikkoph/kokoro-onnx"]);
    assert_eq!(named("moonshine"), ["moonshine-ai/moonshine-streaming"]);
    assert_eq!(named("whisper"), ["ggerganov/whisper.cpp"]);
    assert_eq!(named("whisper large"), ["ggerganov/whisper.cpp"]);
    assert!(named("oonshine").is_empty(), "a term starts a word");
}

#[test]
fn known_layouts_pin_engines_and_complete_their_moonshine_sets() {
    let known = super::layouts::known();
    assert_eq!(
        known.engine("mudler/parakeet-cpp-gguf"),
        Some(crate::engines::catalog::Engine::Parakeet)
    );
    assert_eq!(
        known.resolve("parakeet-cpp-gguf-redux-packed"),
        Some(("mudler/parakeet-cpp-gguf", Some("redux-packed.gguf")))
    );
    let file = |path: &str, sha: Option<&str>| super::quant::FileMeta {
        path: path.into(),
        bytes: Some(10),
        sha256: sha.map(str::to_owned),
        blob: None,
    };
    let mut files = Vec::new();
    for size in ["tiny", "small"] {
        for name in [
            "encoder.ort",
            "adapter.ort",
            "cross_kv.ort",
            "decoder.ort",
            "decoder_kv.ort",
            "frontend.ort",
            "ten-vad.onnx",
        ] {
            files.push(file(&format!("onnx/{size}/{name}"), Some(&"a".repeat(64))));
        }
        files.push(file(&format!("onnx/{size}/streaming_config.json"), None));
        files.push(file(&format!("onnx/{size}/tokenizer.json"), None));
    }
    let repo = "moonshine-ai/moonshine-streaming";
    assert_eq!(
        known.engine(repo),
        Some(crate::engines::catalog::Engine::Moonshine)
    );
    let set = |name: &str| {
        known
            .sets(repo)
            .iter()
            .find(|set| set.name == name)
            .unwrap()
    };
    for (native, size) in [
        ("Moonshine-Tiny-Streaming", "tiny"),
        ("Moonshine-Small-Streaming", "small"),
    ] {
        let bundle = set(native).bundle(&files).unwrap();
        assert!(bundle.complete && bundle.verifiable());
        assert_eq!(bundle.primary, format!("onnx/{size}/encoder.ort"));
        assert_eq!(bundle.files.len(), 9);
        assert!(
            bundle
                .files
                .iter()
                .all(|file| file.path.starts_with(&format!("onnx/{size}/")))
        );
        assert_eq!(
            known
                .set_for(repo, &bundle.primary)
                .map(|set| set.name.as_str()),
            Some(native)
        );
        let config = bundle
            .files
            .iter()
            .position(|file| file.path.ends_with("streaming_config.json"))
            .unwrap();
        assert_eq!(
            bundle.roles[config],
            crate::artifacts::ArtifactRole::Configuration
        );
    }
    let variants = super::grouped(repo, &files, None, &super::resolve::Headers::new(), false);
    assert_eq!(
        variants
            .iter()
            .filter(|variant| variant.primary == "onnx/tiny/encoder.ort")
            .count(),
        1,
        "a set's primary is offered once, as the set"
    );
    files.retain(|file| !file.path.ends_with("onnx/small/tokenizer.json"));
    assert!(
        !set("Moonshine-Small-Streaming")
            .bundle(&files)
            .unwrap()
            .complete
    );
    assert!(super::quant::is_listed_file("onnx/tiny/encoder.ort"));
    assert!(super::quant::is_listed_file("onnx/tiny/tokenizer.json"));
    assert!(!super::quant::is_listed_file("config.json"));
}

#[tokio::test]
async fn add_intent_is_journaled_with_its_pull_and_holds_it_until_settled() {
    let fixture = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let lease = DirectoryLease::acquire(directory.path().join("state")).unwrap();
    let scope = crate::storage::LiveRoots::single(lease.clone()).unwrap();
    let journal = crate::acquisitions::Journal::open(lease, scope);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    library.attach_journal(journal.clone());
    let request = |id: &str, policy| PullRequest {
        repo: SINGLE_REPO.into(),
        file: Some("Tiny-Q4_K_M.gguf".into()),
        files: None,
        revision: None,
        expected_generation: store.generation(),
        then: Some(AddWhenDone {
            id: Some(id.into()),
            policy,
            engine: None,
        }),
        skip_projector: false,
    };
    hold(&fixture, true);
    let started = library
        .pull(
            store.clone(),
            request("tiny", crate::config::Policy::OnDemand),
        )
        .await
        .unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(started["then"]["kind"], "add");
    assert_eq!(started["then"]["id"], "tiny");
    assert_eq!(started["then"]["policy"], "on-demand");
    assert_eq!(started["then"]["state"], "pending");
    let joined = library
        .pull(store.clone(), request("other", crate::config::Policy::Hot))
        .await
        .unwrap();
    assert_eq!(joined["pull"], id.as_str());
    assert_eq!(joined["then"]["id"], "tiny");
    hold(&fixture, false);
    assert_eq!(wait_for_pull(&library, &id).await["state"], "complete");
    assert_eq!(library.pending_follow_ups(), vec![id.clone()]);
    assert_eq!(
        library.dismiss_pull(&id).unwrap_err().code,
        "library_pull_active"
    );
    drop(library);

    let restarted = self::library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let journal_again = journal.clone();
    restarted.attach_journal(journal);
    restarted.recover(store.clone()).await;
    assert_eq!(
        restarted.pull_view(&id).unwrap()["then"]["state"],
        "pending"
    );
    assert!(restarted.claim_follow_up(&id));
    assert!(!restarted.claim_follow_up(&id));
    restarted.settle_follow_up(&id, FollowUpOutcome::done("tiny"));
    let settled = restarted.pull_view(&id).unwrap();
    assert_eq!(settled["then"]["state"], "done");
    assert_eq!(settled["then"]["model"], "tiny");
    assert!(restarted.pending_follow_ups().is_empty());
    assert!(
        restarted.pulls_view()["data"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    drop(restarted);

    let again = self::library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    again.attach_journal(journal_again);
    again.recover(store.clone()).await;
    assert_eq!(
        again.pull_view(&id).unwrap_err().code,
        "library_pull_not_found",
        "a restart forgets a download whose model exists"
    );
}

#[tokio::test]
async fn a_restart_does_not_download_deleted_files_again() {
    for outcome in [
        FollowUpOutcome::done("tiny"),
        FollowUpOutcome::failed("artifact_limit", "Too large."),
    ] {
        let fixture = fixture().await;
        let directory = tempfile::tempdir().unwrap();
        let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
        let lease = DirectoryLease::acquire(directory.path().join("state")).unwrap();
        let scope = crate::storage::LiveRoots::single(lease.clone()).unwrap();
        let journal = crate::acquisitions::Journal::open(lease, scope);
        let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
        library.attach_journal(journal.clone());
        let mut request = tiny_pull();
        request.expected_generation = store.generation();
        request.then = Some(AddWhenDone {
            id: None,
            policy: crate::config::Policy::Disabled,
            engine: None,
        });
        let started = library.pull(store.clone(), request).await.unwrap();
        let id = started["pull"].as_str().unwrap().to_owned();
        wait_for_pull(&library, &id).await;
        let section = crate::acquisitions::Section::Pulls;
        let mut saved = journal.entries(section).remove(0).1;
        assert!(library.claim_follow_up(&id));
        library.settle_follow_up(&id, outcome.clone());
        saved["follow_up"]["outcome"] = serde_json::to_value(&outcome).unwrap();
        drop(library);
        journal.put(section, &id, saved);

        let empty = tempfile::tempdir().unwrap();
        let emptied = self::store(&empty, SourcePolicy::AllowLoopbackHttp);
        let restarted = self::library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
        restarted.attach_journal(journal.clone());
        restarted.recover(emptied).await;
        assert_eq!(
            restarted.pull_view(&id).unwrap_err().code,
            "library_pull_not_found"
        );
        assert!(journal.entries(section).is_empty());
    }
}

#[tokio::test]
async fn a_finished_pull_leaves_the_list_once_its_model_exists_and_a_failed_one_can_retry() {
    let fixture = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    request.then = Some(AddWhenDone {
        id: None,
        policy: crate::config::Policy::Disabled,
        engine: None,
    });
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(started["then"]["policy"], "disabled");
    let finished = wait_for_pull(&library, &id).await;
    assert_eq!(finished["state"], "complete");
    let digest = finished["files"][0]["sha256"].as_str().unwrap().to_owned();
    let listed = |library: &Library| library.pulls_view()["data"].as_array().unwrap().len();
    assert_eq!(listed(&library), 1, "registering is still pending");
    assert!(library.claimed_artifacts().contains(&digest));
    assert_eq!(
        library.retry_follow_up(&id).unwrap_err().code,
        "library_pull_not_failed"
    );

    assert!(library.claim_follow_up(&id));
    library.settle_follow_up(
        &id,
        FollowUpOutcome::failed("engine_not_installed", "No engine."),
    );
    assert_eq!(listed(&library), 1, "a failed registration stays listed");
    assert!(library.claimed_artifacts().contains(&digest));
    assert_eq!(library.engine_blocked_follow_ups(false), vec![id.clone()]);
    assert!(library.engine_blocked_follow_ups(true).is_empty());
    let retried = library.retry_follow_up(&id).unwrap();
    assert_eq!(retried["then"]["state"], "pending");
    assert_eq!(library.pending_follow_ups(), vec![id.clone()]);

    assert!(library.claim_follow_up(&id));
    library.settle_follow_up(&id, FollowUpOutcome::done("Tiny-Q4_K_M"));
    assert_eq!(
        listed(&library),
        0,
        "the model exists, so the download is gone"
    );
    assert!(library.claimed_artifacts().is_empty());
    assert_eq!(
        library.pull_view(&id).unwrap()["then"]["model"],
        "Tiny-Q4_K_M",
        "the client that started it can still read how it ended"
    );
}

#[tokio::test]
async fn finished_pulls_without_a_model_leave_the_list_unless_one_is_still_wanted() {
    let fixture = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let listed = |library: &Library| library.pulls_view()["data"].as_array().unwrap().len();
    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    let finished = wait_for_pull(&library, &id).await;
    assert_eq!(finished["state"], "complete");
    let digest = finished["files"][0]["sha256"].as_str().unwrap().to_owned();
    library.release_finished(|_| false, |pull| pull == id);
    assert_eq!(listed(&library), 1, "its owner still drives it");
    assert!(library.claimed_artifacts().contains(&digest));
    library.release_finished(|_| false, |_| false);
    assert_eq!(listed(&library), 0);
    assert!(library.claimed_artifacts().is_empty());
    assert_eq!(
        library.pull_view(&id).unwrap()["state"],
        "complete",
        "the client that started it can still read how it ended"
    );

    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    request.then = Some(AddWhenDone {
        id: None,
        policy: crate::config::Policy::Disabled,
        engine: None,
    });
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(wait_for_pull(&library, &id).await["state"], "complete");
    assert!(library.claim_follow_up(&id));
    library.settle_follow_up(&id, FollowUpOutcome::failed("model_exists", "Taken."));
    library.release_finished(|_| false, |_| false);
    assert_eq!(
        listed(&library),
        1,
        "a failed registration waits for a retry"
    );
    library.release_finished(|_| true, |_| false);
    assert_eq!(listed(&library), 0, "a model made by hand settles it");
}

#[tokio::test]
async fn removing_a_download_cancels_it_and_deletes_only_its_own_files() {
    let fixture = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    // An earlier download of the same file that already left the list claims nothing.
    let mut earlier = tiny_pull();
    earlier.expected_generation = store.generation();
    let earlier = library.pull(store.clone(), earlier).await.unwrap();
    let earlier = earlier["pull"].as_str().unwrap().to_owned();
    let finished = wait_for_pull(&library, &earlier).await;
    assert_eq!(finished["state"], "complete");
    library.release_finished(|_| false, |_| false);
    let digest = finished["files"][0]["sha256"].as_str().unwrap().to_owned();
    store.remove(&digest, store.generation()).unwrap();

    hold(&fixture, true);
    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    request.then = Some(AddWhenDone {
        id: None,
        policy: crate::config::Policy::Disabled,
        engine: None,
    });
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(started["files"][0]["sha256"], digest.as_str());
    let removed = library.remove_pull(store.clone(), &id).await.unwrap();
    assert_eq!(removed["removed"], true);
    hold(&fixture, false);
    assert!(library.pull_view(&id).is_err());
    assert!(library.pulls_view()["data"].as_array().unwrap().is_empty());
    let digests = BTreeSet::from([digest.clone()]);
    let presence = store.presence(&digests).unwrap();
    assert!(presence.artifacts.is_empty());
    assert!(
        presence
            .jobs
            .values()
            .flatten()
            .all(|job| !job.writer_active)
    );
    assert_eq!(
        library
            .remove_pull(store.clone(), &id)
            .await
            .unwrap_err()
            .code,
        "library_pull_not_found"
    );

    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    request.then = Some(AddWhenDone {
        id: None,
        policy: crate::config::Policy::Disabled,
        engine: None,
    });
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(wait_for_pull(&library, &id).await["state"], "complete");
    assert_eq!(
        library
            .remove_pull(store.clone(), &id)
            .await
            .unwrap_err()
            .code,
        "library_pull_active",
        "registering is still pending"
    );
    assert!(library.claim_follow_up(&id));
    library.settle_follow_up(
        &id,
        FollowUpOutcome::failed("engine_not_installed", "No engine."),
    );
    store
        .reference(&digest, "model:other", true, store.generation())
        .unwrap();
    let kept = library.remove_pull(store.clone(), &id).await.unwrap();
    assert_eq!(kept["freed_bytes"], 0, "a file a model references stays");
    assert!(
        store
            .presence(&digests)
            .unwrap()
            .artifacts
            .contains_key(&digest)
    );
    store
        .reference(&digest, "model:other", false, store.generation())
        .unwrap();

    let mut request = tiny_pull();
    request.expected_generation = store.generation();
    request.then = Some(AddWhenDone {
        id: None,
        policy: crate::config::Policy::Disabled,
        engine: None,
    });
    let started = library.pull(store.clone(), request).await.unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    assert_eq!(wait_for_pull(&library, &id).await["state"], "complete");
    assert!(library.claim_follow_up(&id));
    library.settle_follow_up(
        &id,
        FollowUpOutcome::failed("unsupported_model_format", "Unknown."),
    );
    let freed = library.remove_pull(store.clone(), &id).await.unwrap();
    assert!(freed["freed_bytes"].as_u64().unwrap() > 0, "{freed}");
    assert!(store.presence(&digests).unwrap().artifacts.is_empty());
}

/// Data files under the store's directory, by path, with their sizes: its manifest, lock and
/// header cache left out.
fn stored_files(root: &std::path::Path) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for item in std::fs::read_dir(&directory).unwrap().flatten() {
            let path = item.path();
            let metadata = item.metadata().unwrap();
            if metadata.is_dir() {
                pending.push(path);
            } else if !item.file_name().to_string_lossy().ends_with(".json")
                && !item.file_name().to_string_lossy().ends_with(".lock")
            {
                found.insert(path.display().to_string(), metadata.len());
            }
        }
    }
    found
}

#[tokio::test]
async fn a_removed_queued_pull_never_starts_and_a_removed_running_one_leaves_no_file() {
    let fixture = fixture().await;
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let split = |expected_generation| PullRequest {
        repo: SPLIT_REPO.into(),
        file: Some("Split-Q4_K_M-00001-of-00003.gguf".into()),
        files: None,
        revision: None,
        expected_generation,
        then: None,
        skip_projector: true,
    };
    let empty = stored_files(directory.path());
    hold(&fixture, true);
    let running = library
        .pull(store.clone(), split(store.generation()))
        .await
        .unwrap();
    assert_eq!(running["files"][2]["state"], "queued", "{running}");
    // The running pull still advances the generation, so a stale one is read again.
    let queued = loop {
        let mut tiny = tiny_pull();
        tiny.expected_generation = store.generation();
        match library.pull(store.clone(), tiny).await {
            Err(error) if error.code == "artifact_revision_conflict" => {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            queued => break queued.unwrap(),
        }
    };
    assert_eq!(queued["files"][0]["state"], "queued", "{queued}");
    let queued = queued["pull"].as_str().unwrap().to_owned();
    let removed = library.remove_pull(store.clone(), &queued).await.unwrap();
    assert_eq!(removed["freed_bytes"], 0);
    hold(&fixture, false);
    let running = running["pull"].as_str().unwrap().to_owned();
    assert_eq!(wait_for_pull(&library, &running).await["state"], "complete");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let tiny = BTreeSet::from([digest(&fake_bytes(SINGLE_REPO, "Tiny-Q4_K_M.gguf"))]);
    let presence = store.presence(&tiny).unwrap();
    assert!(presence.artifacts.is_empty(), "the removed pull downloaded");
    assert!(
        presence.jobs.is_empty(),
        "the removed pull started: {:?}",
        presence.jobs
    );
    library.remove_pull(store.clone(), &running).await.unwrap();
    assert_eq!(stored_files(directory.path()), empty);

    hold(&fixture, true);
    let running = library
        .pull(store.clone(), split(store.generation()))
        .await
        .unwrap();
    assert_eq!(running["files"][2]["state"], "queued", "{running}");
    let running = running["pull"].as_str().unwrap().to_owned();
    library.remove_pull(store.clone(), &running).await.unwrap();
    hold(&fixture, false);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let parts: BTreeSet<String> = (1..=3)
        .map(|part| {
            digest(&fake_bytes(
                SPLIT_REPO,
                &format!("Split-Q4_K_M-0000{part}-of-00003.gguf"),
            ))
        })
        .collect();
    let presence = store.presence(&parts).unwrap();
    assert!(presence.artifacts.is_empty());
    assert!(
        presence
            .jobs
            .values()
            .flatten()
            .all(|job| !job.writer_active
                && matches!(job.state, JobState::Cancelled | JobState::Complete)),
        "{:?}",
        presence.jobs
    );
    assert_eq!(
        stored_files(directory.path()),
        empty,
        "a partial file stayed"
    );
}

#[test]
fn the_hub_token_comes_from_the_variable_then_the_token_files() {
    let directory = tempfile::tempdir().unwrap();
    let named = directory.path().join("named-token");
    std::fs::write(&named, "hf_from_path\n").unwrap();
    let home = directory.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("token"), "hf_from_home").unwrap();
    let cache = directory.path().join("cache");
    std::fs::create_dir_all(cache.join("huggingface")).unwrap();
    std::fs::write(cache.join("huggingface").join("token"), "hf_from_cache").unwrap();
    let token = |pairs: &[(&str, &std::path::Path)], variable: Option<&str>| {
        let pairs: BTreeMap<String, String> = pairs
            .iter()
            .map(|(name, path)| ((*name).to_owned(), path.display().to_string()))
            .chain(variable.map(|value| ("HF_TOKEN".to_owned(), value.to_owned())))
            .collect();
        Token::from_variables(|name| pairs.get(name).cloned(), true).map(|token| token.0)
    };
    let all: &[(&str, &std::path::Path)] = &[
        ("HF_TOKEN_PATH", &named),
        ("HF_HOME", &home),
        ("XDG_CACHE_HOME", &cache),
    ];
    assert_eq!(
        token(all, Some("hf_variable")).as_deref(),
        Some("hf_variable")
    );
    assert_eq!(token(all, Some("")).as_deref(), Some("hf_from_path"));
    assert_eq!(token(&all[1..], None).as_deref(), Some("hf_from_home"));
    assert_eq!(token(&all[2..], None).as_deref(), Some("hf_from_cache"));
    let missing = directory.path().join("absent");
    assert_eq!(token(&[("HF_TOKEN_PATH", &missing)], None), None);
    let profile = directory.path().join("profile");
    std::fs::create_dir_all(profile.join(".cache").join("huggingface")).unwrap();
    std::fs::write(
        profile.join(".cache").join("huggingface").join("token"),
        "hf_from_profile",
    )
    .unwrap();
    assert_eq!(
        token(&[("USERPROFILE", &profile)], None).as_deref(),
        Some("hf_from_profile")
    );
    std::fs::write(&named, "not a token").unwrap();
    assert_eq!(token(&all[..1], None), None);
}

#[test]
fn token_files_go_only_to_the_hub_and_an_explicit_token_to_any_base() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("token"), "hf_from_home").unwrap();
    let lookup = |variable: Option<&'static str>| {
        let home = home.display().to_string();
        move |name: &str| match name {
            "HF_HOME" => Some(home.clone()),
            "HF_TOKEN" => variable.map(str::to_owned),
            _ => None,
        }
    };
    let hub = |base: &str| hub::is_hub(&hub::parse_base(base).unwrap());
    assert!(hub(hub::DEFAULT_BASE) && hub("https://huggingface.co/"));
    for mirror in [
        "https://hf-mirror.com",
        "http://huggingface.co",
        "https://huggingface.co:8443",
        "https://huggingface.co.evil.example",
    ] {
        assert!(!hub(mirror), "{mirror}");
    }
    let read =
        |variable, at_hub| Token::from_variables(lookup(variable), at_hub).map(|token| token.0);
    assert_eq!(read(None, true).as_deref(), Some("hf_from_home"));
    assert_eq!(
        read(None, false),
        None,
        "a mirror never sees the login file"
    );
    assert_eq!(
        read(Some("hf_explicit"), false).as_deref(),
        Some("hf_explicit")
    );
}

#[test]
fn rate_limit_pauses_follow_the_ratelimit_reset() {
    let headers = |pairs: &[(&str, &str)]| {
        let mut map = reqwest::header::HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                reqwest::header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        map
    };
    let pause = |pairs: &[(&str, &str)]| super::hub::rate_limit_pause(&headers(pairs));
    assert_eq!(
        pause(&[("ratelimit", "\"api\";r=0;t=42")]),
        Duration::from_secs(42)
    );
    assert_eq!(
        pause(&[("ratelimit", "\"resolvers\";r=0;t=0"), ("retry-after", "9")]),
        Duration::from_secs(1)
    );
    assert_eq!(pause(&[("retry-after", "9")]), Duration::from_secs(9));
    assert_eq!(
        pause(&[("ratelimit", "\"api\";t=99999")]),
        Duration::from_secs(3600)
    );
    assert_eq!(pause(&[]), Duration::from_secs(60));
}

#[tokio::test]
async fn a_rate_limited_header_read_pauses_further_reads() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let open = || {
        library.search(
            None,
            SearchQuery {
                repo: Some(SPLIT_REPO.into()),
                ..query("")
            },
        )
    };
    fixture.fake.limited.store(true, Ordering::Release);
    let limited = open().await.unwrap();
    let reads = fixture.fake.header_requests.load(Ordering::Acquire);
    assert!((1..=4).contains(&reads), "{reads}");
    let split = entry(&limited, SPLIT_REPO);
    assert_eq!(split["metadata_note"], "headers_rate_limited");
    assert!((1..=7).contains(&split["retry_after"].as_u64().unwrap()));
    let files: Vec<&str> = split["quants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|quant| quant["file"].as_str().unwrap())
        .collect();
    assert!(
        files.contains(&"Split-IQ4_NL.gguf") && files.contains(&"Split-F16.gguf"),
        "a mid-upload repository keeps the files it could not read: {files:?}"
    );
    assert_eq!(quant(split, "Split-IQ4_NL.gguf")["complete"], true);
    fixture.fake.limited.store(false, Ordering::Release);
    open().await.unwrap();
    assert_eq!(fixture.fake.header_requests.load(Ordering::Acquire), reads);

    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let error = library
        .pull(
            store,
            PullRequest {
                repo: SPLIT_REPO.into(),
                file: Some("Split-IQ4_NL.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error.code, "library_rate_limited");
    assert!(error.message.contains("Retry in "), "{}", error.message);
}

#[tokio::test]
async fn a_header_that_fails_to_read_leaves_the_file_listed_by_its_name() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some(BROKEN_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let broken = entry(&opened, BROKEN_REPO);
    assert_eq!(broken["metadata_note"], "headers_unread");
    assert_eq!(broken["retry_after"], Value::Null);
    let lone = quant(broken, "Broken-IQ4_NL.gguf");
    assert_eq!(
        (lone["complete"].clone(), lone["parts"].clone()),
        (json!(true), json!(1))
    );
    assert_eq!(
        quant(broken, "Broken-Q4_K_M-00001-of-00002.gguf")["complete"],
        false
    );
    assert!(
        broken["quants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|quant| quant.get("default").is_none()),
        "a file taken by its name may be a table, so nothing is the default"
    );
    let refused = library
        .select_checkpoint(BROKEN_REPO, None, None, None)
        .await
        .expect_err("a default pick over unread headers is refused");
    assert_eq!(refused.code, "library_headers_unread");
    let named = library
        .select_checkpoint(BROKEN_REPO, Some("IQ4_NL"), None, None)
        .await
        .unwrap();
    assert_eq!(named.files, ["Broken-IQ4_NL.gguf"]);

    let incidental = library
        .search(
            None,
            SearchQuery {
                repo: Some("fixture/Incidental-GGUF".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let incidental = entry(&incidental, "fixture/Incidental-GGUF");
    assert_eq!(
        incidental["metadata_note"],
        Value::Null,
        "an unread importance matrix changes no variant"
    );
    assert!(quant(incidental, "Incidental-Q8_0.gguf")["default"].is_object());
}

#[tokio::test]
async fn an_opening_reads_at_most_ninety_six_headers_and_lists_the_rest_by_name() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some(MANY_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        fixture.fake.header_requests.load(Ordering::Acquire),
        super::resolve::MAXIMUM_HEADER_READS
    );
    let many = entry(&opened, MANY_REPO);
    assert_eq!(many["metadata_note"], "headers_capped");
    let quants = many["quants"].as_array().unwrap();
    assert_eq!(quants.len(), MANY_FILES + 1);
    assert_eq!(
        quants
            .iter()
            .filter(|quant| quant["complete"] == true)
            .count(),
        MANY_FILES
    );
}

#[tokio::test]
async fn a_table_slot_pull_publishes_the_table_as_the_missing_part() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let opened = library
        .search(
            Some(store.clone()),
            SearchQuery {
                repo: Some(TABLE_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let quants = entry(&opened, TABLE_REPO)["quants"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(quants.len(), 1, "{quants:?}");
    let variant = &quants[0];
    assert_eq!(variant["complete"], true);
    assert_eq!(variant["pullable"], true);
    assert_eq!(variant["table"]["part"], 2);
    assert_eq!(variant["table"]["file"], "ngram/Table-ngram-BF16.gguf");
    let candidates: Vec<&str> = variant["table"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|candidate| candidate["file"].as_str().unwrap())
        .collect();
    assert_eq!(
        candidates,
        ["ngram/Table-ngram-BF16.gguf", "ngram/Table-ngram-Q8_0.gguf"]
    );
    assert_eq!(variant["projectors"][0]["file"], "mmproj-Table-F16.gguf");
    let pull = |files: Vec<&str>| PullRequest {
        repo: TABLE_REPO.into(),
        file: None,
        files: Some(files.into_iter().map(str::to_owned).collect()),
        revision: None,
        expected_generation: store.generation(),
        then: None,
        skip_projector: false,
    };
    let error = library
        .pull(store.clone(), pull(vec!["ngram/Table-ngram-Q8_0.gguf"]))
        .await
        .unwrap_err();
    assert_eq!(error.code, "library_file_not_found");
    let error = library
        .pull(
            store.clone(),
            pull(vec![
                "Table-Q4_K_M-00001-of-00002.gguf",
                "ngram/Table-ngram-Q8_0.gguf",
                "ngram/Table-ngram-BF16.gguf",
            ]),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, "invalid_library_pull");
    let started = library
        .pull(
            store.clone(),
            pull(vec![
                "Table-Q4_K_M-00001-of-00002.gguf",
                "ngram/Table-ngram-Q8_0.gguf",
                "mmproj-Table-F16.gguf",
            ]),
        )
        .await
        .unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    let set = started["set"].as_str().unwrap().to_owned();
    let finished = wait_for_pull(&library, &id).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    let published = store.artifact_set(&set).unwrap();
    let members: Vec<_> = published
        .specification
        .members
        .iter()
        .map(|member| (member.name.as_str(), member.role))
        .collect();
    assert_eq!(
        members,
        [
            ("Table-Q4_K_M-00001-of-00002.gguf", ArtifactRole::Model),
            (
                "Table-Q4_K_M-00002-of-00002.gguf",
                ArtifactRole::WeightShard
            ),
            ("mmproj-Table-F16.gguf", ArtifactRole::Projector),
        ]
    );
    let table = &published.specification.members[1];
    assert_eq!(
        std::fs::read(store.stored_path(&table.artifact).unwrap()).unwrap(),
        fake_bytes(TABLE_REPO, "ngram/Table-ngram-Q8_0.gguf")
    );
}

#[tokio::test]
async fn a_table_whose_tensor_total_disagrees_with_part_one_is_not_published() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let started = library
        .pull(
            store.clone(),
            PullRequest {
                repo: MISMATCH_REPO.into(),
                file: Some("Table-Q4_K_M-00001-of-00002.gguf".into()),
                files: None,
                revision: None,
                expected_generation: store.generation(),
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap();
    let id = started["pull"].as_str().unwrap().to_owned();
    let finished = wait_for_pull(&library, &id).await;
    assert_eq!(finished["state"], "failed", "{finished}");
    assert_eq!(finished["set_error"], "library_split_mismatch");
}

#[test]
fn a_local_split_missing_its_table_part_is_completed_by_the_table_beside_it() {
    use super::test_gguf::Gguf;
    let directory = tempfile::tempdir().unwrap();
    let hub = directory.path().join("hub");
    let root = hub
        .join("models--org--Qwen4-GGUF")
        .join("snapshots")
        .join(REVISION);
    std::fs::create_dir_all(root.join("ngram")).unwrap();
    let first = root.join("Qwen4-IQ3_S-00001-of-00002.gguf");
    std::fs::write(
        &first,
        Gguf::model("qwen4exp", Some("Qwen4"), 3)
            .tokens(4)
            .split(0, 2, 4)
            .file(1, 4_000),
    )
    .unwrap();
    std::fs::write(
        root.join("ngram/Qwen4-ngram-BF16.gguf"),
        Gguf::ngram_table(1, 2, 4).file(2, 2_000),
    )
    .unwrap();
    std::fs::write(
        root.join("ngram/Qwen4-ngram-Q8_0.gguf"),
        Gguf::ngram_table(1, 2, 4).file(3, 1_000),
    )
    .unwrap();
    std::fs::write(
        root.join("ngram/Other-ngram-BF16.gguf"),
        Gguf::ngram_table(1, 2, 5).file(5, 3_000),
    )
    .unwrap();
    std::fs::write(
        root.join("imatrix-qwen4.gguf"),
        Gguf::new(0).text("general.type", "imatrix").file(4, 500),
    )
    .unwrap();
    let inventory = local::scan(
        &local::ScanInputs {
            hubs: vec![local::Hub {
                path: hub.clone(),
                owned: true,
                read_only: false,
            }],
            roots: vec![directory.path().to_owned()],
            store: None,
            store_read_only: false,
            registrations: Vec::new(),
        },
        &|_: &str| None,
    );
    let quants: Vec<&local::LocalQuant> = inventory
        .groups
        .iter()
        .flat_map(|group| &group.quants)
        .collect();
    assert_eq!(quants.len(), 1, "{quants:?}");
    let quant = quants[0];
    assert!(quant.complete);
    assert_eq!(quant.parts, 2);
    assert_eq!(quant.bytes, 4_000 + 2_000);
    assert_eq!(
        quant.add,
        Some(json!({"path": first, "table": root.join("ngram/Qwen4-ngram-BF16.gguf")})),
        "a larger table of another tensor total is never paired"
    );
    let roles: BTreeMap<&str, &str> = inventory
        .groups
        .iter()
        .flat_map(|group| &group.files)
        .map(|file| (file.path.as_str(), file.role))
        .collect();
    assert_eq!(roles.get("ngram/Qwen4-ngram-Q8_0.gguf"), Some(&"table"));
    assert_eq!(roles.get("imatrix-qwen4.gguf"), Some(&"imatrix"));
}

#[tokio::test]
async fn a_text_search_also_finds_other_formats_exact_repositories_and_known_layouts() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let sent_since = |from: usize| -> Vec<BTreeMap<String, String>> {
        fixture.fake.queries.lock().unwrap()[from..].to_vec()
    };

    let from = fixture.fake.queries.lock().unwrap().len();
    let kokoro = library.search(None, query("kokoro")).await.unwrap();
    assert_eq!(
        ids(&kokoro),
        ["fixture/Kokoro-82M-GGUF", KOKORO_REPO],
        "the GGUF page, then the known layout the hub's text search missed; an ONNX export no engine runs is left out"
    );
    let onnx = entry(&kokoro, KOKORO_REPO);
    assert_eq!(onnx["quants"][0]["kind"], "bundle");
    assert_eq!(onnx["quants"][0]["unsupported"], Value::Null);
    let gguf = entry(&kokoro, "fixture/Kokoro-82M-GGUF");
    assert_eq!(gguf["task"], "tts");
    assert_eq!(gguf["quants"][0]["unsupported"], "no_engine");
    assert_eq!(gguf["quants"][0]["pullable"], false);
    let filters: Vec<Option<&str>> = sent_since(from)
        .iter()
        .map(|sent| {
            sent.get("filter").map(|filter| match filter.as_str() {
                "gguf" => "gguf",
                _ => "other",
            })
        })
        .collect();
    assert_eq!(
        filters,
        [Some("gguf"), None],
        "a GGUF page, then every format"
    );

    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let refused = library
        .pull(
            store,
            PullRequest {
                repo: "fixture/Kokoro-82M-GGUF".into(),
                file: Some("Kokoro-82M-Q8_0.gguf".into()),
                files: None,
                revision: None,
                expected_generation: 0,
                then: None,
                skip_projector: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, "library_no_engine");

    let by_set_name = library.search(None, query("kokoro-v1")).await.unwrap();
    assert!(ids(&by_set_name).contains(&KOKORO_REPO), "{by_set_name}");

    let whisper = library.search(None, query("whisper")).await.unwrap();
    assert_eq!(ids(&whisper), ["ggerganov/whisper.cpp"]);
    let whisper = entry(&whisper, "ggerganov/whisper.cpp");
    assert_eq!(whisper["task"], "transcription");
    assert_eq!(whisper["quants"].as_array().unwrap().len(), 2);

    let moonshine = library.search(None, query("moonshine")).await.unwrap();
    assert_eq!(ids(&moonshine), ["moonshine-ai/moonshine-streaming"]);
    assert_eq!(
        entry(&moonshine, "moonshine-ai/moonshine-streaming")["engine"],
        "moonshine"
    );

    let typed = library.search(None, query(TABLE_REPO)).await.unwrap();
    assert_eq!(ids(&typed)[0], TABLE_REPO, "{typed}");
    assert_eq!(entry(&typed, TABLE_REPO)["metadata"], "huggingface");
    let listed_too = library.search(None, query(SINGLE_REPO)).await.unwrap();
    assert_eq!(ids(&listed_too), [SINGLE_REPO]);
    let next_page = library
        .search(
            None,
            SearchQuery {
                cursor: Some("from-10".into()),
                ..query("kokoro")
            },
        )
        .await
        .unwrap();
    assert!(ids(&next_page).is_empty(), "only a first page widens");

    let from = fixture.fake.queries.lock().unwrap().len();
    let speech = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Tts),
                ..query("kokoro")
            },
        )
        .await
        .unwrap();
    assert_eq!(ids(&speech), ["fixture/Kokoro-82M-GGUF", KOKORO_REPO]);
    let sent = sent_since(from);
    assert!(!sent.is_empty());
    assert!(sent.iter().all(|sent| {
        sent.get("pipeline_tag").map(String::as_str) == Some("text-to-speech")
            && !sent.contains_key("filter")
    }));
}
#[tokio::test]
async fn a_pull_adds_the_best_matched_projector_unless_told_to_skip_it() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let request = |skip_projector| PullRequest {
        repo: SPLIT_REPO.into(),
        file: Some("Split-IQ4_NL.gguf".into()),
        files: None,
        revision: None,
        expected_generation: 0,
        then: None,
        skip_projector,
    };
    let with = library.pull(store.clone(), request(false)).await.unwrap();
    let files: Vec<&str> = with["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["Split-IQ4_NL.gguf", "mmproj-Split-F16.gguf"]);
    let without = library.pull(store.clone(), request(true)).await.unwrap();
    assert_ne!(without["pull"], with["pull"]);
    assert_eq!(without["files"].as_array().unwrap().len(), 1);
    let finished = wait_for_pull(&library, with["pull"].as_str().unwrap()).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    let set = store
        .artifact_set(finished["set"].as_str().unwrap())
        .unwrap();
    let roles: Vec<_> = set
        .specification
        .members
        .iter()
        .map(|member| member.role)
        .collect();
    assert_eq!(roles, [ArtifactRole::Model, ArtifactRole::Projector]);
}

#[test]
fn an_estimate_leaves_out_tables_and_distrusts_a_parameter_count_far_below_the_files() {
    use super::listing::estimate;
    let meta = |path: &str, bytes: Option<u64>| quant::FileMeta {
        path: path.into(),
        bytes,
        ..Default::default()
    };
    let table = meta("ngram/Qwen4-ngram-BF16.gguf", Some(40_000_000_000));
    let tabled = quant::Variant {
        label: Some("IQ2_S".into()),
        primary: "Qwen4-35B-A3B-IQ2_S-00001-of-00002.gguf".into(),
        files: vec![
            meta(
                "Qwen4-35B-A3B-IQ2_S-00001-of-00002.gguf",
                Some(13_000_000_000),
            ),
            table.clone(),
        ],
        parts: 2,
        complete: true,
        table: Some(quant::TableSlot {
            part: 2,
            parts: 2,
            candidates: vec![table],
        }),
        ..Default::default()
    };
    let opened = estimate("", Some(35_000_000_000), std::slice::from_ref(&tabled)).unwrap();
    assert_eq!(
        (opened.basis, opened.bytes),
        ("files", 13_000_000_000),
        "the table is read from disk, so the fit filter leaves it out"
    );

    let listed = |path: &str, label: &str| quant::Variant {
        label: Some(label.into()),
        primary: path.into(),
        files: vec![meta(path, None)],
        parts: 1,
        complete: true,
        ..Default::default()
    };
    let named = [listed("Qwen4-35B-A3B-Uncensored-Q4_K_M.gguf", "Q4_K_M")];
    let stated = estimate("", Some(26_817_024), &named).unwrap();
    assert_eq!(
        (stated.basis, stated.bytes),
        ("parameters", 35_000_000_000 * 505 / 800),
        "35B in the name outweighs a hub count of 27M parameters"
    );
    let unnamed = [listed("model-Q4_K_M.gguf", "Q4_K_M")];
    assert_eq!(
        estimate(
            "AtomicChat/Qwen4-35B-A3B-Uncensored-GGUF",
            Some(26_817_024),
            &unnamed
        )
        .map(|guess| guess.bytes),
        Some(35_000_000_000 * 505 / 800),
        "the repository name states the count too"
    );
    let adapter = quant::Variant {
        label: None,
        ..listed("Qwen4-35B-A3B-Uncensored-LoRA.gguf", "")
    };
    let mut sized_adapter = adapter.clone();
    sized_adapter.files[0].bytes = Some(107_000_000);
    let mut beside = named.to_vec();
    beside[0].files[0].bytes = Some(21_000_000_000);
    beside.push(sized_adapter);
    assert_eq!(
        estimate("", Some(26_817_024), &beside).map(|guess| guess.bytes),
        Some(21_000_000_000),
        "a GGUF whose name states no quantization is no build to size by"
    );
    let mut sized = named.clone();
    sized[0].complete = false;
    sized[0].files[0].bytes = Some(21_000_000_000);
    sized[0].primary = "model-Q4_K_M.gguf".into();
    let guess = estimate("", Some(26_817_024), &sized).unwrap();
    assert_eq!(
        (guess.basis, guess.bytes),
        ("files", 21_000_000_000),
        "a count far below the known sizes falls back to them"
    );
}

#[tokio::test]
async fn the_all_format_pass_adds_a_few_generative_checkpoints_only() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let wide = library.search(None, query("wide-base")).await.unwrap();
    let found = ids(&wide);
    assert!(
        found
            .iter()
            .all(|id| id.starts_with("fixture/Wide-Base-Chat-")),
        "fill-mask, image and time-series checkpoints are not vLLM chat models: {found:?}"
    );
    assert_eq!(found.len(), WIDE_ROWS, "{found:?}");
    for id in found {
        assert_eq!(entry(&wide, id)["quants"][0]["engine"], "vllm");
    }
    let vllm = library
        .search(
            None,
            SearchQuery {
                engine: Some("vllm".into()),
                ..query("wide-base")
            },
        )
        .await
        .unwrap();
    assert!(!ids(&vllm).is_empty());
    assert!(
        ids(&vllm)
            .iter()
            .all(|id| id.starts_with("fixture/Wide-Base-Chat-")),
        "{:?}",
        ids(&vllm)
    );

    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some("fixture/Wide-Base-Uncased".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let checkpoint = &entry(&opened, "fixture/Wide-Base-Uncased")["quants"][0];
    assert_eq!(
        (&checkpoint["engine"], &checkpoint["unsupported"]),
        (&json!("vllm"), &json!("no_engine")),
        "a repository opened by name is listed with the reason nothing runs it"
    );
}

#[tokio::test]
async fn a_build_beside_a_table_part_says_its_size_counts_a_table_inside() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some("fixture/Inside-GGUF".into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let inside = entry(&opened, "fixture/Inside-GGUF");
    let split = quant(inside, "Inside-BF16-00001-of-00002.gguf");
    assert_eq!(split["table"]["file"], "Inside-BF16-00002-of-00002.gguf");
    assert_eq!(split["model_bytes"], 8_000);
    assert_eq!(split.get("table_inside"), None);
    let single = quant(inside, "Inside-IQ1_M.gguf");
    assert_eq!(single["table_inside"], true);
    assert_eq!(single["model_bytes"], 5_000);
    assert_eq!(
        single["resident_bytes"],
        5_000 - 844,
        "the BF16 table part, scaled to 4.5 bits, is read from disk"
    );
}

#[tokio::test]
async fn a_read_tensor_table_makes_an_embedded_table_size_exact() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let open = || {
        library.search(
            Some(store.clone()),
            SearchQuery {
                repo: Some("fixture/Inside-GGUF".into()),
                ..query("")
            },
        )
    };
    let file_bytes = embedded_table().with_data().len() as u64;
    let opened = open().await.unwrap();
    let before = quant(entry(&opened, "fixture/Inside-GGUF"), "Inside-Q4_K_M.gguf").clone();
    assert_eq!(before["table_inside"], true);
    assert_eq!(before["size_basis"], "estimate");
    assert_eq!(
        before.get("tensors"),
        None,
        "a tensor table is read only when asked"
    );
    assert_eq!(
        before.get("bits_per_weight"),
        None,
        "never guessed from the label"
    );

    let read = library
        .tensors(
            Some(store.clone()),
            TensorQuery {
                repo: "fixture/Inside-GGUF".into(),
                file: "Inside-Q4_K_M.gguf".into(),
                revision: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(read["size_basis"], "exact");
    assert_eq!(read["tensors"]["table_bytes"], 8_704);
    assert_eq!(read["tensors"]["bytes"], 15_904);
    assert_eq!(read["tensors"]["bits_per_weight"], 5.12);
    assert_eq!(
        read["tensors"]["summary"],
        "5.12 bpw, mostly Q4_K (72%), Q6_K output"
    );
    assert_eq!(read["resident_bytes"], file_bytes - 8_704);

    let reopened = open().await.unwrap();
    let after = quant(
        entry(&reopened, "fixture/Inside-GGUF"),
        "Inside-Q4_K_M.gguf",
    );
    assert_eq!(after["size_basis"], "exact");
    assert_eq!(after["resident_bytes"], file_bytes - 8_704);
    assert_eq!(after["bits_per_weight"], 5.12);
    assert_eq!(after["bits_source"], "tensors");
    assert_eq!(after["tensors"]["types"][0]["type"], "Q4_K");

    let missing = library
        .tensors(
            Some(store.clone()),
            TensorQuery {
                repo: "fixture/Inside-GGUF".into(),
                file: "Inside-BF16-00002-of-00002.gguf".into(),
                revision: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        missing.code, "library_file_not_found",
        "a table part is no model"
    );
}

#[tokio::test]
async fn an_adapter_is_never_a_build_its_default_or_its_size() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let fitting = library
        .search(
            None,
            SearchQuery {
                fit_bytes: Some(2_000_000_000),
                ..query("Qwen4-35B")
            },
        )
        .await
        .unwrap();
    assert!(
        !ids(&fitting).contains(&ADAPTER_REPO),
        "a listing sizes the 35B builds, not the adapter"
    );

    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some(ADAPTER_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let repo = entry(&opened, ADAPTER_REPO);
    assert_eq!(repo["metadata_note"], Value::Null);
    let adapters = repo["adapters"].as_array().unwrap();
    assert_eq!(adapters.len(), 2, "{repo}");
    assert!(
        adapters
            .iter()
            .all(|adapter| adapter["architecture"] == "qwen4exp"
                && adapter["adapter_type"] == "lora"
                && adapter["bytes"] == 900)
    );
    let files: Vec<&str> = repo["quants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|quant| quant["file"].as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        [
            "Qwen4-35B-A3B-Uncensored-AD-IQ2_XS.gguf",
            "Qwen4-35B-A3B-Uncensored-Q8_0.gguf"
        ],
        "both adapter copies are read and left out"
    );
    assert_eq!(repo["estimate"]["bytes"], 6_000);
    assert!(
        repo["quants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|quant| quant["default"].is_object())
    );

    let selection = library
        .select_checkpoint(ADAPTER_REPO, None, None, None)
        .await
        .unwrap();
    assert!(
        !selection.files[0].contains("LoRA"),
        "{:?}",
        selection.files
    );
    let native = library.native_variants(ADAPTER_REPO).await.unwrap();
    assert!(
        native["variants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|variant| !variant["primary_file"].as_str().unwrap().contains("LoRA")),
        "{native}"
    );
}

#[tokio::test]
async fn a_gguf_encoder_is_listed_with_no_task_and_no_engine() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let found = library.search(None, query("umt5")).await.unwrap();
    let encoder = entry(&found, "fixture/umt5-xxl-encoder-gguf");
    assert_eq!(encoder["task"], Value::Null);
    assert_eq!(encoder["quants"][0]["unsupported"], "no_engine");
    let chat = library
        .search(
            None,
            SearchQuery {
                task: Some(Task::Chat),
                ..query("umt5")
            },
        )
        .await
        .unwrap();
    assert!(ids(&chat).is_empty(), "{:?}", ids(&chat));
}

#[tokio::test]
async fn the_native_api_offers_no_build_an_engine_cannot_run() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let native = library
        .native_variants("fixture/umt5-xxl-encoder-gguf")
        .await
        .unwrap();
    assert_eq!(native["variants"], json!([]));
    let error = library
        .select_checkpoint("fixture/umt5-xxl-encoder-gguf", None, None, None)
        .await
        .unwrap_err();
    assert_eq!(error.code, "library_no_engine");
}

#[test]
fn exl3_branches_list_one_variant_per_bitrate_with_its_commit() {
    let branches = hub::parse_branches(
        br#"{"branches":[
            {"name":"main","targetCommit":"ae608a6054100aa0a60ec63f7cabb45d44a35a3a"},
            {"name":"4.0bpw","targetCommit":"c24eb896c739f9dea5801dea865866d940d139e6"},
            {"name":"../evil","targetCommit":"c24eb896c739f9dea5801dea865866d940d139e6"},
            {"name":"short","targetCommit":"c24eb8"}],"tags":[]}"#,
    )
    .unwrap();
    assert_eq!(
        branches,
        [
            hub::Branch {
                name: "main".into(),
                commit: "ae608a6054100aa0a60ec63f7cabb45d44a35a3a".into()
            },
            hub::Branch {
                name: "4.0bpw".into(),
                commit: "c24eb896c739f9dea5801dea865866d940d139e6".into()
            },
        ]
    );
    let summary = hub::parse_info(
        br#"{"id":"turboderp/Qwen3-0.6B-exl3","sha":"ae608a6054100aa0a60ec63f7cabb45d44a35a3a","tags":["exl3"],"siblings":[{"rfilename":"README.md"}]}"#,
        64,
    )
    .unwrap();
    let file = |path: &str, lfs: bool| {
        json!({"rfilename": path, "size": 100, "blobId": "b".repeat(40),
               "lfs": if lfs { json!({"sha256": "a".repeat(64), "size": 100}) } else { Value::Null }})
    };
    let branch = hub::parse_info(
        serde_json::to_vec(&json!({
            "id": "turboderp/Qwen3-0.6B-exl3", "sha": "c24eb896c739f9dea5801dea865866d940d139e6",
            "tags": ["safetensors", "exl3"], "pipeline_tag": "text-generation",
            "siblings": [file("config.json", false), file("model.safetensors", true),
                file("quantization_config.json", false), file("tokenizer.json", true)],
        }))
        .unwrap()
        .as_slice(),
        64,
    )
    .unwrap();
    assert!(summary.summary.formats.unwrap().exl3);
    let summary = Arc::new(summary);
    let mut entry = super::repo_entry("turboderp/Qwen3-0.6B-exl3", &summary);
    apply_info(
        &mut entry,
        Some(&Ok(summary)),
        &super::resolve::Headers::new(),
        true,
        Some(&[(branches[1].clone(), Arc::new(branch))]),
    );
    let variants = entry.variants.unwrap();
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].label.as_deref(), Some("4.0bpw"));
    assert_eq!(variants[0].checkpoint, Some(checkpoint::Kind::Exl3));
    assert_eq!(
        variants[0].revision.as_deref(),
        Some("c24eb896c739f9dea5801dea865866d940d139e6")
    );
    assert_eq!(
        entry.revision.as_deref(),
        Some("ae608a6054100aa0a60ec63f7cabb45d44a35a3a")
    );
}

#[tokio::test]
async fn a_requested_drafter_joins_the_set_as_a_draft_model_and_detail_lists_it() {
    let fixture = fixture().await;
    let library = library(&fixture, SourcePolicy::AllowLoopbackHttp, None);
    let opened = library
        .search(
            None,
            SearchQuery {
                repo: Some(DRAFT_REPO.into()),
                ..query("")
            },
        )
        .await
        .unwrap();
    let repo = entry(&opened, DRAFT_REPO);
    let q4 = quant(repo, "Draft-Q4_K_M.gguf");
    assert_eq!(q4["drafters"][0]["file"], "dflash-Draft-Q8_0.gguf");
    assert_eq!(q4["drafters"][0]["kind"], "dflash");
    assert_eq!(q4["drafters"][0]["spec_type"], "draft-dflash");
    assert_eq!(q4["drafters"][0]["bytes"], 700);
    assert_eq!(q4["default_drafter"], "dflash-Draft-Q8_0.gguf");

    let directory = tempfile::tempdir().unwrap();
    let store = store(&directory, SourcePolicy::AllowLoopbackHttp);
    let pull_from = |repo: &str, files: Vec<&str>| PullRequest {
        repo: repo.into(),
        file: None,
        files: Some(files.into_iter().map(str::to_owned).collect()),
        revision: None,
        expected_generation: store.generation(),
        then: None,
        skip_projector: false,
    };
    let plain = library
        .pull(
            store.clone(),
            pull_from(DRAFT_REPO, vec!["Draft-Q4_K_M.gguf"]),
        )
        .await
        .unwrap();
    assert_eq!(
        plain["files"].as_array().unwrap().len(),
        1,
        "a drafter is opt-in"
    );
    wait_for_pull(&library, plain["pull"].as_str().unwrap()).await;
    let started = library
        .pull(
            store.clone(),
            pull_from(
                DRAFT_REPO,
                vec!["Draft-Q4_K_M.gguf", "dflash-Draft-Q8_0.gguf"],
            ),
        )
        .await
        .unwrap();
    assert_ne!(started["pull"], plain["pull"]);
    let finished = wait_for_pull(&library, started["pull"].as_str().unwrap()).await;
    assert_eq!(finished["state"], "complete", "{finished}");
    let set = store
        .artifact_set(finished["set"].as_str().unwrap())
        .unwrap();
    let members: Vec<_> = set
        .specification
        .members
        .iter()
        .map(|member| (member.name.as_str(), member.role))
        .collect();
    assert_eq!(
        members,
        [
            ("Draft-Q4_K_M.gguf", ArtifactRole::Model),
            ("dflash-Draft-Q8_0.gguf", ArtifactRole::DraftModel),
        ]
    );
}
