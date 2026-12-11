use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

pub const REVISION: &str = "89abcdef0123456789abcdef0123456789abcdef";

pub struct HubFile {
    pub path: String,
    pub bytes: Vec<u8>,
}
impl HubFile {
    pub fn sha256(&self) -> String {
        format!("{:x}", Sha256::digest(&self.bytes))
    }
}

#[derive(Clone, Debug)]
pub struct Observed {
    pub path: String,
    pub authorization: Option<String>,
}

type Replaced = Arc<Mutex<BTreeMap<(String, String), Vec<u8>>>>;
type Hidden = Arc<Mutex<std::collections::BTreeSet<(String, String)>>>;

pub struct Hub {
    pub base: String,
    pub repos: Arc<BTreeMap<String, Vec<HubFile>>>,
    observed: Arc<Mutex<Vec<Observed>>>,
    replaced: Replaced,
    hidden: Hidden,
    task: JoinHandle<()>,
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn bytes(seed: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| (index % 239) as u8 ^ seed)
        .collect()
}

/// A split GGUF part whose header carries the split keys Juiced checks before publishing,
/// padded to `length`.
fn split_bytes(seed: u8, length: usize, part: u32, parts: u32) -> Vec<u8> {
    use super::gguf::Entry::*;
    let mut entries = Vec::new();
    if part == 1 {
        entries.push(("general.architecture", Text("llama")));
    }
    entries.extend([("split.no", U32(part - 1)), ("split.count", U32(parts))]);
    let mut header = super::gguf::build(&entries);
    let padding = bytes(seed, length);
    header.extend(&padding[header.len().min(length)..]);
    header
}

async fn respond(socket: &mut TcpStream, status: &str, headers: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{headers}Connection: close\r\n\r\n",
        body.len()
    );
    if socket.write_all(head.as_bytes()).await.is_ok() {
        let _ = socket.write_all(body).await;
    }
}

/// A file's current bytes: the published ones unless a test replaced them upstream.
fn current(repo: &str, file: &HubFile, replaced: &Replaced) -> HubFile {
    let bytes = replaced
        .lock()
        .unwrap()
        .get(&(repo.to_owned(), file.path.clone()))
        .cloned()
        .unwrap_or_else(|| file.bytes.clone());
    HubFile {
        path: file.path.clone(),
        bytes,
    }
}

fn info(repo: &str, files: &[HubFile], replaced: &Replaced, hidden: &Hidden) -> Value {
    let hidden = hidden.lock().unwrap().clone();
    let siblings: Vec<Value> = files
        .iter()
        .filter(|file| !hidden.contains(&(repo.to_owned(), file.path.clone())))
        .map(|file| current(repo, file, replaced))
        .map(|file| json!({"rfilename": file.path, "size": file.bytes.len(), "lfs": {"sha256": file.sha256(), "size": file.bytes.len(), "pointerSize": 134}}))
        .chain([json!({"rfilename": ".gitattributes", "size": 1519})])
        .collect();
    json!({"id": repo, "sha": REVISION, "downloads": 41, "likes": 2, "pipeline_tag": "text-generation", "cardData": {"license": "apache-2.0"}, "siblings": siblings})
}

async fn serve(
    mut socket: TcpStream,
    repos: Arc<BTreeMap<String, Vec<HubFile>>>,
    observed: Arc<Mutex<Vec<Observed>>>,
    replaced: Replaced,
    hidden: Hidden,
) {
    let mut request = Vec::new();
    while request.len() < 16384 && !request.ends_with(b"\r\n\r\n") {
        let mut byte = [0];
        if socket.read_exact(&mut byte).await.is_err() {
            return;
        }
        request.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&request).into_owned();
    let target = text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("GET "))
        .and_then(|line| line.split(' ').next())
        .unwrap_or("")
        .to_owned();
    let authorization = text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("authorization")
            .then(|| value.trim().to_owned())
    });
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    observed.lock().unwrap().push(Observed {
        path: path.to_owned(),
        authorization,
    });
    if path == "/api/models" {
        let parameters: Vec<(String, String)> = query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(name, value)| {
                (
                    name.replace("%5B%5D", "[]"),
                    value
                        .replace('+', " ")
                        .replace("%20", " ")
                        .to_ascii_lowercase(),
                )
            })
            .collect();
        let value = |name: &str| {
            parameters
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let words: Vec<&str> = value("search")
            .map(|text| text.split_whitespace().collect())
            .unwrap_or_default();
        let items: Vec<Value> = repos
            .iter()
            .map(|(repo, files)| {
                let has = |extension: &str| files.iter().any(|file| file.path.ends_with(extension));
                let tags: Vec<&str> = [("gguf", ".gguf"), ("onnx", ".onnx"), ("safetensors", ".safetensors")]
                    .into_iter()
                    .filter(|(_, extension)| has(extension))
                    .map(|(tag, _)| tag)
                    .collect();
                let siblings: Vec<Value> = files.iter().map(|file| json!({"rfilename": file.path})).collect();
                json!({"id": repo, "sha": REVISION, "downloads": 41, "likes": 2, "pipeline_tag": "text-generation", "tags": tags, "siblings": siblings})
            })
            .filter(|item| {
                let id = item["id"].as_str().unwrap().to_ascii_lowercase();
                words.iter().all(|word| id.contains(word))
                    && value("filter").is_none_or(|filter| item["tags"].as_array().unwrap().iter().any(|tag| tag == filter))
                    && value("pipeline_tag").is_none_or(|pipeline| pipeline == "text-generation")
            })
            .collect();
        let body = serde_json::to_vec(&items).unwrap();
        return respond(
            &mut socket,
            "200 OK",
            "Content-Type: application/json\r\n",
            &body,
        )
        .await;
    }
    let segments: Vec<&str> = path.trim_start_matches('/').splitn(6, '/').collect();
    match segments.as_slice() {
        ["api", "models", owner, name] | ["api", "models", owner, name, "revision", REVISION]
            if query.contains("blobs=true") =>
        {
            let repo = format!("{owner}/{name}");
            match repos.get(&repo) {
                Some(files) => {
                    let body = serde_json::to_vec(&info(&repo, files, &replaced, &hidden)).unwrap();
                    respond(
                        &mut socket,
                        "200 OK",
                        "Content-Type: application/json\r\n",
                        &body,
                    )
                    .await
                }
                None => respond(&mut socket, "401 Unauthorized", "", b"{}").await,
            }
        }
        [owner, name, "resolve", REVISION, file] => {
            let repo = format!("{owner}/{name}");
            let shown = !hidden
                .lock()
                .unwrap()
                .contains(&(repo.clone(), (*file).to_owned()));
            match repos
                .get(&repo)
                .filter(|_| shown)
                .and_then(|files| files.iter().find(|known| known.path == *file))
                .map(|found| current(&repo, found, &replaced))
            {
                Some(found) => {
                    let headers = format!("ETag: \"{}\"\r\n", found.sha256());
                    respond(&mut socket, "200 OK", &headers, &found.bytes).await
                }
                None => respond(&mut socket, "404 Not Found", "", b"").await,
            }
        }
        _ => respond(&mut socket, "404 Not Found", "", b"").await,
    }
}

impl Hub {
    pub async fn start() -> Self {
        let file = |path: &str, seed, length| HubFile {
            path: path.to_owned(),
            bytes: bytes(seed, length),
        };
        Self::with_repos(BTreeMap::from([
            (
                "fixture/Process-GGUF".to_owned(),
                vec![
                    file("Process-Q4_K_M.gguf", 1, 24_000),
                    file("Process-Q8_0.gguf", 2, 25_000),
                    file("Process-IQ4_NL.gguf", 3, 26_000),
                    file("Process-MXFP4.gguf", 4, 27_000),
                ],
            ),
            (
                "fixture/Shard-GGUF".to_owned(),
                vec![
                    HubFile {
                        path: "Shard-Q4_K_M-00001-of-00002.gguf".to_owned(),
                        bytes: split_bytes(5, 30_000, 1, 2),
                    },
                    HubFile {
                        path: "Shard-Q4_K_M-00002-of-00002.gguf".to_owned(),
                        bytes: split_bytes(6, 20_000, 2, 2),
                    },
                ],
            ),
        ]))
        .await
    }

    pub async fn with_repos(repos: BTreeMap<String, Vec<HubFile>>) -> Self {
        let repos = Arc::new(repos);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let observed = Arc::new(Mutex::new(Vec::new()));
        let replaced: Replaced = Arc::new(Mutex::new(BTreeMap::new()));
        let hidden: Hidden = Arc::default();
        let served = repos.clone();
        let recorded = observed.clone();
        let swapped = replaced.clone();
        let concealed = hidden.clone();
        let task = tokio::spawn(async move {
            let mut clients = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let (socket, _) = accepted.unwrap();
                        clients.spawn(serve(socket, served.clone(), recorded.clone(), swapped.clone(), concealed.clone()));
                    }
                    _ = clients.join_next(), if !clients.is_empty() => {}
                }
            }
        });
        Self {
            base,
            repos,
            observed,
            replaced,
            hidden,
            task,
        }
    }

    /// Takes a file out of the repository listing and downloads, or puts it back.
    pub fn set_published(&self, repo: &str, path: &str, published: bool) {
        let key = (repo.to_owned(), path.to_owned());
        let mut hidden = self.hidden.lock().unwrap();
        if published {
            hidden.remove(&key);
        } else {
            hidden.insert(key);
        }
    }

    /// Publishes new bytes for a file at the same revision, as an upstream re-upload does.
    pub fn replace(&self, repo: &str, path: &str, bytes: Vec<u8>) {
        self.replaced
            .lock()
            .unwrap()
            .insert((repo.to_owned(), path.to_owned()), bytes);
    }

    pub fn file(&self, repo: &str, path: &str) -> &HubFile {
        self.repos[repo]
            .iter()
            .find(|file| file.path == path)
            .unwrap()
    }

    pub fn observed(&self) -> Vec<Observed> {
        self.observed.lock().unwrap().clone()
    }
}
