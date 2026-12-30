use super::{
    Task,
    listing::{Size, Sort},
    quant, valid_file, valid_repo, valid_revision,
};
use crate::artifacts::{ArtifactError, SourcePolicy};
use reqwest::{StatusCode, Url, header};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const DEFAULT_BASE: &str = "https://huggingface.co";
pub const BASE_VARIABLE: &str = "JUICED_HUGGINGFACE_URL";
pub const TOKEN_VARIABLE: &str = "HF_TOKEN";
const TOKEN_PATH_VARIABLE: &str = "HF_TOKEN_PATH";
const HOME_VARIABLE: &str = "HF_HOME";
const CURSOR_BYTES: usize = 1024;
const TOKEN_FILE_BYTES: u64 = 4096;
const CARD_TTL: Duration = Duration::from_secs(60 * 60);

/// How long header reads pause after a 429 that names no reset time.
const RATE_LIMIT_PAUSE: Duration = Duration::from_secs(60);
const FULL_HEADER_TIMEOUT: Duration = Duration::from_secs(120);
const TAGS: usize = 64;
/// Listing fields; `siblings` gives file names only, so a page needs no call per repository.
const EXPAND: &[&str] = &[
    "downloads",
    "likes",
    "trendingScore",
    "lastModified",
    "createdAt",
    "pipeline_tag",
    "tags",
    "gguf",
    "baseModels",
    "gated",
    "siblings",
    "sha",
];

#[derive(Clone, Debug)]
pub struct HubLimits {
    pub request_timeout: Duration,
    pub search_deadline: Duration,
    pub search_bytes: usize,
    pub info_bytes: usize,
    pub maximum_repos: usize,
    pub maximum_files: usize,
    pub ttl: Duration,
    pub cache_entries: usize,
    pub cache_bytes: usize,
    pub concurrency: usize,
}

impl Default for HubLimits {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(10),
            search_deadline: Duration::from_secs(20),
            search_bytes: 2 * 1024 * 1024,
            info_bytes: 8 * 1024 * 1024,
            maximum_repos: 20,
            maximum_files: 256,
            ttl: Duration::from_secs(900),
            cache_entries: 512,
            cache_bytes: 32 * 1024 * 1024,
            concurrency: 4,
        }
    }
}

pub struct Token(pub(super) String);
impl std::fmt::Debug for Token {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Token(<redacted>)")
    }
}
impl Token {
    /// The token Hugging Face's own tools use: `HF_TOKEN`, then the file `HF_TOKEN_PATH`
    /// names, then `$HF_HOME/token` (`HF_HOME` defaulting to `~/.cache/huggingface`). The
    /// files hold a Hugging Face login, so they are read only when `base` is the Hub itself;
    /// an explicit `HF_TOKEN` goes to any base.
    pub fn from_environment(base: Option<&Url>) -> Option<Self> {
        Self::from_variables(|name| std::env::var(name).ok(), base.is_some_and(is_hub))
    }
    pub(super) fn from_variables(
        lookup: impl Fn(&str) -> Option<String>,
        hub: bool,
    ) -> Option<Self> {
        let variable = |name: &str| lookup(name).filter(|value| !value.is_empty());
        if let Some(token) = variable(TOKEN_VARIABLE) {
            return Self::new(token.trim().to_owned());
        }
        if !hub {
            return None;
        }
        let path = variable(TOKEN_PATH_VARIABLE)
            .map(std::path::PathBuf::from)
            .or_else(|| {
                variable(HOME_VARIABLE).map(|home| std::path::Path::new(&home).join("token"))
            })
            .or_else(|| {
                let cache = variable("XDG_CACHE_HOME")
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        variable("HOME")
                            .or_else(|| variable("USERPROFILE"))
                            .map(|home| std::path::Path::new(&home).join(".cache"))
                    })?;
                Some(cache.join("huggingface").join("token"))
            })?;
        let file = std::fs::File::open(path).ok()?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(file, TOKEN_FILE_BYTES), &mut text)
            .ok()?;
        Self::new(text.trim().to_owned())
    }
    pub fn new(value: String) -> Option<Self> {
        (!value.is_empty()
            && value.len() <= 512
            && value.bytes().all(|byte| byte.is_ascii_graphic()))
        .then_some(Self(value))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HubError {
    Offline,
    Unconfigured,
    SourcePolicy,
    Unreachable,
    Timeout,
    NotFound,
    RateLimited,
    Status,
    TooLarge,
    Malformed,
}

impl HubError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Offline => "huggingface_offline",
            Self::Unconfigured => "huggingface_unconfigured",
            Self::SourcePolicy => "huggingface_source_policy",
            Self::Unreachable => "huggingface_unreachable",
            Self::Timeout => "huggingface_timeout",
            Self::NotFound => "huggingface_not_found",
            Self::RateLimited => "huggingface_rate_limited",
            Self::Status => "huggingface_status",
            Self::TooLarge => "huggingface_response_too_large",
            Self::Malformed => "huggingface_malformed",
        }
    }
    fn from_artifact(error: ArtifactError) -> Self {
        match error {
            ArtifactError::Offline => Self::Offline,
            ArtifactError::SourcePolicy => Self::SourcePolicy,
            _ => Self::Unreachable,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RepoSummary {
    pub id: String,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub pipeline_tag: Option<String>,
    pub gated: Option<bool>,
    pub license: Option<String>,
    /// Weight formats the repository tags name, when the hub listed its tags.
    pub formats: Option<Formats>,
    pub tags: Vec<String>,
    pub trending_score: Option<f64>,
    pub last_modified: Option<String>,
    pub created_at: Option<String>,
    /// The hub's GGUF summary: parameter count, architecture and context length.
    pub parameters: Option<u64>,
    pub architecture: Option<String>,
    /// The Transformers class a checkpoint's `config.json` names.
    pub model_class: Option<String>,
    pub context_length: Option<u64>,
    /// `false` when the summarised file's attention isn't causal: an encoder.
    pub causal: Option<bool>,
    pub base_models: Vec<String>,
    /// How the repository relates to its base models: `adapter`, `quantized`, `finetune`…
    pub base_relation: Option<String>,
    pub revision: Option<String>,
    /// File names a listing reported, without sizes; `None` when it reported none.
    pub siblings: Option<Vec<String>>,
    /// Whether the repository ships a chat format: a `chat_template` in its tokenizer config,
    /// a `chat_template.*` file or an `encoding_*.py` chat encoder. `None` when the hub did
    /// not report the tokenizer config and the file names.
    pub chat_format: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Formats {
    pub gguf: bool,
    pub safetensors: bool,
    pub onnx: bool,
    pub exl3: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stream {
    /// `filter=gguf`; the task is classified from each row, never sent upstream.
    Gguf,
    /// `filter=gguf` narrowed by this pipeline tag, for tasks too rare in the whole GGUF
    /// listing to fill a page; each row's task is still classified.
    GgufPipeline(&'static str),
    /// Every format, narrowed by the task's pipeline tag when one is set: speech models
    /// published as ggml files, ONNX text to speech, and the checkpoints a text search finds.
    Any,
    /// Original checkpoints with this weight tag: Transformers or diffusion safetensors and
    /// ONNX exports.
    Checkpoint(&'static str),
    /// Every repository with this tag, whatever its pipeline tag: the files an engine loads
    /// decide what is kept.
    Tag(&'static str),
}

impl Stream {
    /// Whether the hub lists `repo` in this stream, judged by the tags and name it filters on.
    pub fn lists(self, task: Option<Task>, query: &str, repo: &RepoSummary) -> bool {
        let tagged = |name: &str| repo.tags.iter().any(|tag| tag == name);
        let pipeline = |name: &str| repo.pipeline_tag.as_deref() == Some(name);
        let filtered = match self {
            Self::Gguf => tagged("gguf"),
            Self::GgufPipeline(name) => tagged("gguf") && pipeline(name),
            Self::Checkpoint(name) | Self::Tag(name) => tagged(name),
            Self::Any => true,
        };
        let task_filtered = !matches!(self, Self::Any | Self::Checkpoint(_))
            || task.and_then(Task::pipeline_filter).is_none_or(pipeline);
        filtered
            && task_filtered
            && query.split_whitespace().all(|word| {
                repo.id
                    .to_ascii_lowercase()
                    .contains(&word.to_ascii_lowercase())
            })
    }
}

/// One upstream listing request.
#[derive(Clone, Copy, Debug)]
pub struct Listing<'a> {
    pub query: &'a str,
    pub task: Option<Task>,
    pub sort: Sort,
    pub size: Option<Size>,
    pub limit: usize,
    pub cursor: Option<&'a str>,
    pub stream: Stream,
}

#[derive(Clone, Debug)]
pub struct SearchPage {
    pub repos: Vec<RepoSummary>,
    pub next_cursor: Option<String>,
    pub skipped: usize,
}

#[derive(Clone, Debug)]
pub struct RepoInfo {
    pub id: String,
    pub revision: Option<String>,
    /// The parameter count the hub read from the repository's GGUF files.
    pub parameters: Option<u64>,
    pub files: Vec<quant::FileMeta>,
    pub files_truncated: bool,
    pub summary: RepoSummary,
}

pub struct TtlCache<V> {
    ttl: Duration,
    entries: usize,
    bytes: usize,
    state: Mutex<CacheState<V>>,
}
struct CacheState<V> {
    values: BTreeMap<String, (Instant, usize, Arc<V>)>,
    bytes: usize,
}
impl<V> TtlCache<V> {
    pub fn new(ttl: Duration, entries: usize, bytes: usize) -> Self {
        Self {
            ttl,
            entries,
            bytes,
            state: Mutex::new(CacheState {
                values: BTreeMap::new(),
                bytes: 0,
            }),
        }
    }
    pub fn get(&self, key: &str) -> Option<Arc<V>> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let (stored, weight, value) = state.values.get(key)?;
        if stored.elapsed() < self.ttl {
            return Some(value.clone());
        }
        let weight = *weight;
        state.values.remove(key);
        state.bytes -= weight;
        None
    }
    pub fn insert(&self, key: String, value: Arc<V>, weight: usize) {
        let weight = weight.saturating_add(key.len());
        if self.entries == 0 || weight > self.bytes {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, previous, _)) = state.values.remove(&key) {
            state.bytes -= previous;
        }
        let ttl = self.ttl;
        let expired: Vec<String> = state
            .values
            .iter()
            .filter(|(_, (stored, _, _))| stored.elapsed() >= ttl)
            .map(|(key, _)| key.clone())
            .collect();
        for key in expired {
            let (_, previous, _) = state.values.remove(&key).expect("expired entry");
            state.bytes -= previous;
        }
        while state.values.len() >= self.entries || state.bytes + weight > self.bytes {
            let oldest = state
                .values
                .iter()
                .min_by_key(|(_, (stored, _, _))| *stored)
                .map(|(key, _)| key.clone())
                .expect("bounded cache has an entry to evict");
            let (_, previous, _) = state.values.remove(&oldest).expect("oldest entry");
            state.bytes -= previous;
        }
        state.bytes += weight;
        state.values.insert(key, (Instant::now(), weight, value));
    }
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values
            .len()
    }
}

pub struct Hub {
    base: Option<Url>,
    token: Option<Token>,
    policy: SourcePolicy,
    pub limits: HubLimits,
    searches: TtlCache<SearchPage>,
    infos: TtlCache<RepoInfo>,
    paused_until: Mutex<Option<Instant>>,
    branches: TtlCache<Vec<Branch>>,
    cards: TtlCache<Vec<super::card::Command>>,
}

/// A repository branch and the commit it points at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Branch {
    pub name: String,
    pub commit: String,
}

const MAXIMUM_BRANCHES: usize = 32;

fn branch_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub fn parse_branches(body: &[u8]) -> Result<Vec<Branch>, HubError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| HubError::Malformed)?;
    Ok(value["branches"]
        .as_array()
        .ok_or(HubError::Malformed)?
        .iter()
        .filter_map(|branch| {
            let name = branch["name"].as_str().filter(|name| branch_name(name))?;
            let commit = branch["targetCommit"]
                .as_str()
                .filter(|commit| valid_revision(commit))?;
            Some(Branch {
                name: name.to_owned(),
                commit: commit.to_owned(),
            })
        })
        .take(MAXIMUM_BRANCHES)
        .collect())
}

/// Whether `url` is the Hugging Face Hub rather than a mirror or another endpoint.
pub fn is_hub(url: &Url) -> bool {
    url.scheme() == "https" && url.host_str() == Some("huggingface.co") && url.port().is_none()
}

pub fn parse_base(value: &str) -> Option<Url> {
    let url = Url::parse(value.trim_end_matches('/')).ok()?;
    (matches!(url.scheme(), "https" | "http")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path() == "/")
        .then_some(url)
}

impl Hub {
    pub fn new(
        base: Option<Url>,
        token: Option<Token>,
        policy: SourcePolicy,
        limits: HubLimits,
    ) -> Self {
        let searches = TtlCache::new(limits.ttl, limits.cache_entries, limits.cache_bytes / 4);
        let infos = TtlCache::new(limits.ttl, limits.cache_entries, limits.cache_bytes);
        let branches = TtlCache::new(limits.ttl, limits.cache_entries, limits.cache_bytes / 16);
        let cards = TtlCache::new(CARD_TTL, limits.cache_entries, limits.cache_bytes / 16);
        Self {
            base,
            token,
            policy,
            limits,
            searches,
            infos,
            paused_until: Mutex::new(None),
            branches,
            cards,
        }
    }

    pub fn base_prefix(&self) -> Option<String> {
        self.base
            .as_ref()
            .map(|base| base.as_str().trim_end_matches('/').to_owned())
    }

    pub fn blocked(&self) -> Option<HubError> {
        if self.policy == SourcePolicy::Offline {
            return Some(HubError::Offline);
        }
        let Some(base) = &self.base else {
            return Some(HubError::Unconfigured);
        };
        crate::artifacts::policy_url(base.as_str(), self.policy)
            .err()
            .map(HubError::from_artifact)
    }

    fn url(&self, segments: &[&str]) -> Result<Url, HubError> {
        if let Some(error) = self.blocked() {
            return Err(error);
        }
        let mut url = self.base.clone().ok_or(HubError::Unconfigured)?;
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| HubError::Unconfigured)?;
            path.clear();
            for segment in segments {
                for part in segment.split('/') {
                    path.push(part);
                }
            }
        }
        Ok(url)
    }

    pub fn resolve_url(&self, repo: &str, revision: &str, file: &str) -> Result<String, HubError> {
        if !valid_repo(repo) || !valid_revision(revision) || !valid_file(file) {
            return Err(HubError::Malformed);
        }
        Ok(self.url(&[repo, "resolve", revision, file])?.to_string())
    }

    pub fn parse_resolve_url(&self, url: &str) -> Option<(String, String, String)> {
        parse_resolve(&self.base_prefix()?, url)
    }

    async fn fetch(&self, url: Url, maximum: usize) -> Result<(Vec<u8>, Option<String>), HubError> {
        let work = async {
            let client = crate::artifacts::policy_client(&url, self.policy)
                .await
                .map_err(HubError::from_artifact)?;
            let mut request = client
                .get(url.clone())
                .header(header::ACCEPT, "application/json")
                .header(header::ACCEPT_ENCODING, "identity")
                .header(header::USER_AGENT, "juiced-library/1");
            if let Some(token) = &self.token {
                request = request.bearer_auth(&token.0);
            }
            let mut response = request.send().await.map_err(|_| HubError::Unreachable)?;
            match response.status() {
                status if status.is_success() => {}
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                    return Err(HubError::NotFound);
                }
                StatusCode::TOO_MANY_REQUESTS => return Err(HubError::RateLimited),
                _ => return Err(HubError::Status),
            }
            if response
                .content_length()
                .is_some_and(|length| length > maximum as u64)
            {
                return Err(HubError::TooLarge);
            }
            let next = response
                .headers()
                .get(header::LINK)
                .and_then(|value| value.to_str().ok())
                .and_then(next_cursor);
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| HubError::Unreachable)? {
                if body.len() + chunk.len() > maximum {
                    return Err(HubError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok((body, next))
        };
        tokio::time::timeout(self.limits.request_timeout, work)
            .await
            .map_err(|_| HubError::Timeout)?
    }

    fn search_url(&self, listing: &Listing) -> Result<Url, HubError> {
        let mut url = self.url(&["api", "models"])?;
        {
            let mut pairs = url.query_pairs_mut();
            if !listing.query.is_empty() {
                pairs.append_pair("search", listing.query);
            }
            match listing.stream {
                Stream::Gguf => {
                    pairs.append_pair("filter", "gguf");
                }
                Stream::GgufPipeline(pipeline) => {
                    pairs
                        .append_pair("filter", "gguf")
                        .append_pair("pipeline_tag", pipeline);
                }
                Stream::Checkpoint(filter) | Stream::Tag(filter) => {
                    pairs.append_pair("filter", filter);
                }
                Stream::Any => {}
            }
            if matches!(listing.stream, Stream::Any | Stream::Checkpoint(_))
                && let Some(pipeline) = listing.task.and_then(Task::pipeline_filter)
            {
                pairs.append_pair("pipeline_tag", pipeline);
            }
            if let Some(size) = listing.size {
                pairs.append_pair("num_parameters", size.upstream());
            }
            pairs
                .append_pair("sort", listing.sort.upstream())
                .append_pair(
                    "limit",
                    &listing.limit.min(self.limits.maximum_repos).to_string(),
                );
            for field in EXPAND {
                pairs.append_pair("expand[]", field);
            }
            // The tokenizer config tells a checkpoint that chats from one run with task prompts.
            if !matches!(listing.stream, Stream::Gguf | Stream::GgufPipeline(_)) {
                pairs.append_pair("expand[]", "config");
            }
            if let Some(cursor) = listing.cursor {
                pairs.append_pair("cursor", cursor);
            }
        }
        Ok(url)
    }

    /// A listing page from the in-memory cache only.
    pub fn cached_search(&self, listing: &Listing) -> Option<Arc<SearchPage>> {
        self.searches.get(self.search_url(listing).ok()?.as_str())
    }

    pub async fn search(&self, listing: &Listing<'_>) -> Result<(Arc<SearchPage>, bool), HubError> {
        let url = self.search_url(listing)?;
        let key = url.to_string();
        if let Some(page) = self.searches.get(&key) {
            return Ok((page, true));
        }
        let (body, next) = self.fetch(url, self.limits.search_bytes).await?;
        let page = parse_search(
            &body,
            self.limits.maximum_repos,
            self.limits.maximum_files,
            next,
        )?;
        let weight = body.len().min(self.limits.search_bytes);
        let page = Arc::new(page);
        self.searches.insert(key, page.clone(), weight);
        Ok((page, false))
    }

    pub fn cached_info(&self, repo: &str) -> Option<Arc<RepoInfo>> {
        if !valid_repo(repo) {
            return None;
        }
        let mut url = self.url(&["api", "models", repo]).ok()?;
        url.query_pairs_mut().append_pair("blobs", "true");
        self.infos.get(url.as_str())
    }

    pub async fn info(
        &self,
        repo: &str,
        revision: Option<&str>,
        fresh: bool,
    ) -> Result<(Arc<RepoInfo>, bool), HubError> {
        if !valid_repo(repo) || revision.is_some_and(|revision| !valid_revision(revision)) {
            return Err(HubError::Malformed);
        }
        let mut url = match revision {
            Some(revision) => self.url(&["api", "models", repo, "revision", revision])?,
            None => self.url(&["api", "models", repo])?,
        };
        url.query_pairs_mut().append_pair("blobs", "true");
        let key = url.to_string();
        if !fresh && let Some(info) = self.infos.get(&key) {
            return Ok((info, true));
        }
        let (body, _) = self.fetch(url, self.limits.info_bytes).await?;
        let info = parse_info(&body, self.limits.maximum_files)?;
        if !info.id.eq_ignore_ascii_case(repo) {
            return Err(HubError::Malformed);
        }
        if revision.is_some_and(|revision| info.revision.as_deref() != Some(revision)) {
            return Err(HubError::Malformed);
        }
        let weight = info
            .files
            .iter()
            .map(|file| file.path.len() + 96)
            .sum::<usize>()
            + 256;
        let info = Arc::new(info);
        self.infos.insert(key, info.clone(), weight);
        Ok((info, false))
    }

    /// The llama.cpp commands the repository's model card suggests, read at the revision the
    /// repository listing names. A card without any, or a repository without a README, gives
    /// none; both are cached for an hour so opening a repo again does not ask the hub again.
    pub async fn card(&self, repo: &str) -> Result<Arc<Vec<super::card::Command>>, HubError> {
        if !valid_repo(repo) {
            return Err(HubError::Malformed);
        }
        let key = repo.to_ascii_lowercase();
        if let Some(commands) = self.cards.get(&key) {
            return Ok(commands);
        }
        if self.rate_limit_remaining().is_some() {
            return Err(HubError::RateLimited);
        }
        let (info, _) = self.info(repo, None, false).await?;
        let commands = match info.revision.as_deref() {
            Some(revision) => match self
                .fetch_file(
                    repo,
                    revision,
                    "README.md",
                    super::card::MAXIMUM_README_BYTES,
                )
                .await
            {
                Ok(body) => super::card::commands(&String::from_utf8_lossy(&body)),
                Err(HubError::NotFound) => Vec::new(),
                Err(error) => return Err(error),
            },
            None => Vec::new(),
        };
        let weight = commands
            .iter()
            .map(|command| command.flags.len() * 48 + 32)
            .sum::<usize>()
            + 64;
        let commands = Arc::new(commands);
        self.cards.insert(key, commands.clone(), weight);
        Ok(commands)
    }

    /// The repository's branches. Some quantizers publish each bitrate on its own branch.
    pub async fn branches(&self, repo: &str) -> Result<Arc<Vec<Branch>>, HubError> {
        if !valid_repo(repo) {
            return Err(HubError::Malformed);
        }
        let url = self.url(&["api", "models", repo, "refs"])?;
        let key = url.to_string();
        if let Some(branches) = self.branches.get(&key) {
            return Ok(branches);
        }
        let (body, _) = self.fetch(url, self.limits.info_bytes).await?;
        let branches = Arc::new(parse_branches(&body)?);
        let weight = branches
            .iter()
            .map(|branch| branch.name.len() + 96)
            .sum::<usize>()
            + 64;
        self.branches.insert(key, branches.clone(), weight);
        Ok(branches)
    }
}

impl Hub {
    /// Fetches one small repository file, following the hub's redirects within the source
    /// policy and sending the token only to the hub itself.
    pub async fn fetch_file(
        &self,
        repo: &str,
        revision: &str,
        file: &str,
        maximum: u64,
    ) -> Result<Vec<u8>, HubError> {
        let prefix = self.base_prefix().ok_or(HubError::Unconfigured)?;
        let mut url = Url::parse(&self.resolve_url(repo, revision, file)?)
            .map_err(|_| HubError::Malformed)?;
        let work = async {
            for _ in 0..=5 {
                let client = crate::artifacts::policy_client(&url, self.policy)
                    .await
                    .map_err(HubError::from_artifact)?;
                let mut request = client
                    .get(url.clone())
                    .header(header::ACCEPT_ENCODING, "identity")
                    .header(header::USER_AGENT, "juiced-library/1");
                if let Some(token) = &self.token
                    && url.as_str().starts_with(&format!("{prefix}/"))
                {
                    request = request.bearer_auth(&token.0);
                }
                let mut response = request.send().await.map_err(|_| HubError::Unreachable)?;
                if response.status().is_redirection() {
                    let location = response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|value| value.to_str().ok())
                        .ok_or(HubError::Malformed)?;
                    let next = url.join(location).map_err(|_| HubError::Malformed)?;
                    url = crate::artifacts::policy_url(next.as_str(), self.policy)
                        .map_err(HubError::from_artifact)?;
                    continue;
                }
                match response.status() {
                    status if status.is_success() => {}
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                        return Err(HubError::NotFound);
                    }
                    StatusCode::TOO_MANY_REQUESTS => return Err(HubError::RateLimited),
                    _ => return Err(HubError::Status),
                }
                let mut body = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|_| HubError::Unreachable)? {
                    if (body.len() + chunk.len()) as u64 > maximum {
                        return Err(HubError::TooLarge);
                    }
                    body.extend_from_slice(&chunk);
                }
                return Ok(body);
            }
            Err(HubError::Malformed)
        };
        tokio::time::timeout(self.limits.request_timeout * 3, work)
            .await
            .map_err(|_| HubError::Timeout)?
    }

    /// Reads one GGUF header with an open-ended ranged GET, stopping the transfer as soon as
    /// the parser has what it needs: the role keys, or with `tensors` every key and the whole
    /// tensor table. A 429 pauses every header read until the hub's reset time; a mirror that
    /// ignores Range still streams from the first byte.
    pub async fn read_header(
        &self,
        repo: &str,
        revision: &str,
        file: &quant::FileMeta,
        tensors: bool,
    ) -> Result<crate::profiles::GgufEvidence, HubError> {
        if self
            .paused_until
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_some_and(|until| Instant::now() < until)
        {
            return Err(HubError::RateLimited);
        }
        let prefix = self.base_prefix().ok_or(HubError::Unconfigured)?;
        let mut url = Url::parse(&self.resolve_url(repo, revision, &file.path)?)
            .map_err(|_| HubError::Malformed)?;
        let file_bytes = file.bytes.unwrap_or(u64::MAX);
        let work = async {
            for _ in 0..=5 {
                let client = crate::artifacts::policy_client(&url, self.policy)
                    .await
                    .map_err(HubError::from_artifact)?;
                let mut request = client
                    .get(url.clone())
                    .header(header::RANGE, "bytes=0-")
                    .header(header::ACCEPT_ENCODING, "identity")
                    .header(header::USER_AGENT, "juiced-library/1");
                if let Some(token) = &self.token
                    && url.as_str().starts_with(&format!("{prefix}/"))
                {
                    request = request.bearer_auth(&token.0);
                }
                let mut response = request.send().await.map_err(|_| HubError::Unreachable)?;
                if response.status().is_redirection() {
                    let location = response
                        .headers()
                        .get(header::LOCATION)
                        .and_then(|value| value.to_str().ok())
                        .ok_or(HubError::Malformed)?;
                    let next = url.join(location).map_err(|_| HubError::Malformed)?;
                    url = crate::artifacts::policy_url(next.as_str(), self.policy)
                        .map_err(HubError::from_artifact)?;
                    continue;
                }
                match response.status() {
                    StatusCode::OK | StatusCode::PARTIAL_CONTENT => {}
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                        return Err(HubError::NotFound);
                    }
                    StatusCode::TOO_MANY_REQUESTS => {
                        let pause = rate_limit_pause(response.headers());
                        *self
                            .paused_until
                            .lock()
                            .unwrap_or_else(|error| error.into_inner()) =
                            Some(Instant::now() + pause);
                        return Err(HubError::RateLimited);
                    }
                    _ => return Err(HubError::Status),
                }
                let (sender, receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
                let parser = tokio::task::spawn_blocking(move || {
                    let mut reader = StreamReader {
                        receiver,
                        chunk: Vec::new(),
                        offset: 0,
                    };
                    if tensors {
                        crate::profiles::read_gguf_tensors(&mut reader, file_bytes)
                    } else {
                        crate::profiles::read_gguf_evidence(&mut reader, file_bytes, false)
                    }
                });
                while let Ok(Some(chunk)) = response.chunk().await {
                    if sender.send(chunk.to_vec()).await.is_err() {
                        break;
                    }
                }
                drop(sender);
                drop(response);
                return parser
                    .await
                    .map_err(|_| HubError::Unreachable)?
                    .map_err(|_| HubError::Malformed);
            }
            Err(HubError::Malformed)
        };
        let deadline = if tensors {
            FULL_HEADER_TIMEOUT
        } else {
            self.limits.request_timeout * 3
        };
        tokio::time::timeout(deadline, work)
            .await
            .map_err(|_| HubError::Timeout)?
    }

    /// How long header reads stay paused after a 429.
    pub fn rate_limit_remaining(&self) -> Option<Duration> {
        self.paused_until
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .and_then(|until| until.checked_duration_since(Instant::now()))
            .filter(|remaining| !remaining.is_zero())
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_ref().map(|token| token.0.as_str())
    }
}

/// The wait a 429 asks for: the `t=` of the `RateLimit` header, else `Retry-After`.
pub(super) fn rate_limit_pause(headers: &header::HeaderMap) -> Duration {
    let field = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    field("ratelimit")
        .and_then(|value| {
            value.split(';').find_map(|parameter| {
                parameter
                    .trim()
                    .strip_prefix("t=")?
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
        })
        .or_else(|| field("retry-after")?.trim().parse::<u64>().ok())
        .map_or(RATE_LIMIT_PAUSE, |seconds| {
            Duration::from_secs(seconds.clamp(1, 3600))
        })
}

/// A forward-only reader over a streamed body, so the blocking GGUF parser can pull exactly
/// the bytes it needs; dropping it ends the transfer.
struct StreamReader {
    receiver: tokio::sync::mpsc::Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    offset: usize,
}

impl std::io::Read for StreamReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.offset == self.chunk.len() {
            match self.receiver.blocking_recv() {
                Some(chunk) => {
                    self.chunk = chunk;
                    self.offset = 0;
                }
                None => return Ok(0),
            }
        }
        let count = buffer.len().min(self.chunk.len() - self.offset);
        buffer[..count].copy_from_slice(&self.chunk[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}

impl std::io::Seek for StreamReader {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        let std::io::SeekFrom::Current(skip) = position else {
            return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        };
        let skip = u64::try_from(skip)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::Unsupported))?;
        let skipped = std::io::copy(
            &mut std::io::Read::take(&mut *self, skip),
            &mut std::io::sink(),
        )?;
        if skipped < skip {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
        }
        Ok(0)
    }
}

pub fn valid_cursor(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= CURSOR_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+/=_-".contains(&byte))
}

fn next_cursor(link: &str) -> Option<String> {
    link.split(',').find_map(|entry| {
        let (target, parameters) = entry.split_once(';')?;
        if !parameters
            .split(';')
            .any(|parameter| parameter.trim().eq_ignore_ascii_case("rel=\"next\""))
        {
            return None;
        }
        let target = target.trim().strip_prefix('<')?.strip_suffix('>')?;
        let url = Url::parse(target).ok()?;
        let cursor = url
            .query_pairs()
            .find(|(name, _)| name == "cursor")
            .map(|(_, value)| value.into_owned())?;
        valid_cursor(&cursor).then_some(cursor)
    })
}

fn count(value: &Value) -> Option<u64> {
    value.as_u64()
}

fn short_text(value: &Value, maximum: usize) -> Option<String> {
    value
        .as_str()
        .filter(|text| {
            !text.is_empty() && text.len() <= maximum && !text.chars().any(char::is_control)
        })
        .map(str::to_owned)
}

fn gated(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(gated) => Some(*gated),
        Value::String(mode) if !mode.is_empty() => Some(true),
        _ => None,
    }
}

fn license(item: &Value) -> Option<String> {
    let card = &item["cardData"]["license"];
    short_text(card, 64)
        .or_else(|| {
            card.as_array()
                .and_then(|values| values.first())
                .and_then(|value| short_text(value, 64))
        })
        .or_else(|| {
            item["tags"].as_array()?.iter().find_map(|tag| {
                tag.as_str()?
                    .strip_prefix("license:")
                    .filter(|license| !license.is_empty() && license.len() <= 64)
                    .map(str::to_owned)
            })
        })
}

fn summary(item: &Value) -> Option<RepoSummary> {
    let id = item["id"].as_str().filter(|id| valid_repo(id))?;
    let tags: Vec<String> = item["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tag| short_text(tag, 128))
        .take(TAGS)
        .collect();
    let gguf = &item["gguf"];
    Some(RepoSummary {
        id: id.to_owned(),
        downloads: count(&item["downloads"]),
        likes: count(&item["likes"]),
        pipeline_tag: short_text(&item["pipeline_tag"], 64),
        gated: gated(&item["gated"]),
        license: license(item),
        formats: item["tags"].as_array().map(|_| {
            let has = |name: &str| tags.iter().any(|tag| tag == name);
            Formats {
                gguf: has("gguf"),
                safetensors: has("safetensors") || has(super::SINGLE_FILE_TAG),
                onnx: has("onnx"),
                exl3: has("exl3"),
            }
        }),
        trending_score: item["trendingScore"]
            .as_f64()
            .filter(|score| score.is_finite()),
        last_modified: short_text(&item["lastModified"], 40),
        created_at: short_text(&item["createdAt"], 40),
        parameters: count(&gguf["total"]),
        architecture: short_text(&gguf["architecture"], 64),
        model_class: short_text(&item["config"]["architectures"][0], 96),
        context_length: count(&gguf["context_length"]).filter(|length| *length > 0),
        causal: gguf["causal"].as_bool(),
        base_models: item["baseModels"]["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|model| model["id"].as_str().filter(|id| valid_repo(id)))
            .map(str::to_owned)
            .take(8)
            .collect(),
        base_relation: short_text(&item["baseModels"]["relation"], 32),
        revision: item["sha"]
            .as_str()
            .filter(|revision| valid_revision(revision))
            .map(str::to_owned),
        siblings: None,
        chat_format: chat_format(item),
        tags,
    })
}

fn chat_format(item: &Value) -> Option<bool> {
    let shipped = item["siblings"].as_array().map(|siblings| {
        siblings
            .iter()
            .filter_map(|sibling| sibling["rfilename"].as_str())
            .map(|path| quant::basename(path).to_ascii_lowercase())
            .any(|name| {
                name.starts_with("chat_template.")
                    || (name.starts_with("encoding_") && name.ends_with(".py"))
            })
    });
    let tokenizer = item["config"]["tokenizer_config"].as_object();
    let declared = tokenizer
        .and_then(|config| config.get("chat_template"))
        .is_some_and(|template| match template {
            Value::String(text) => !text.trim().is_empty(),
            Value::Array(templates) => !templates.is_empty(),
            _ => false,
        });
    if declared || shipped == Some(true) {
        return Some(true);
    }
    (tokenizer.is_some() && shipped.is_some()).then_some(false)
}

/// Listed file names a variant can come from, at most `maximum`.
fn sibling_names(item: &Value, maximum: usize) -> Option<Vec<String>> {
    let siblings = item["siblings"].as_array()?;
    Some(
        siblings
            .iter()
            .filter_map(|sibling| sibling["rfilename"].as_str())
            .filter(|path| {
                valid_file(path)
                    && (quant::is_listed_file(path) || super::checkpoint::is_listed(path))
            })
            .take(maximum)
            .map(str::to_owned)
            .collect(),
    )
}

pub fn parse_search(
    body: &[u8],
    maximum: usize,
    maximum_files: usize,
    next_cursor: Option<String>,
) -> Result<SearchPage, HubError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| HubError::Malformed)?;
    let items = value.as_array().ok_or(HubError::Malformed)?;
    let mut page = SearchPage {
        repos: Vec::new(),
        next_cursor,
        skipped: 0,
    };
    for item in items.iter().take(maximum) {
        match summary(item) {
            Some(mut repo) if !page.repos.iter().any(|known| known.id == repo.id) => {
                repo.siblings = sibling_names(item, maximum_files);
                page.repos.push(repo)
            }
            _ => page.skipped += 1,
        }
    }
    Ok(page)
}

fn git_blob(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|blob| blob.len() == 40 && blob.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}

fn digest(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}

pub fn parse_info(body: &[u8], maximum_files: usize) -> Result<RepoInfo, HubError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| HubError::Malformed)?;
    let summary = summary(&value).ok_or(HubError::Malformed)?;
    let siblings = value["siblings"].as_array().ok_or(HubError::Malformed)?;
    let mut files = Vec::new();
    let mut files_truncated = false;
    for sibling in siblings {
        let Some(path) = sibling["rfilename"].as_str() else {
            continue;
        };
        if !valid_file(path) || !(quant::is_listed_file(path) || super::checkpoint::is_listed(path))
        {
            continue;
        }
        if files.len() == maximum_files {
            files_truncated = true;
            break;
        }
        let lfs = &sibling["lfs"];
        let declared = count(&sibling["size"]);
        let lfs_bytes = count(&lfs["size"]);
        let consistent = declared.is_none() || lfs_bytes.is_none() || declared == lfs_bytes;
        files.push(quant::FileMeta {
            path: path.to_owned(),
            bytes: consistent
                .then_some(lfs_bytes.or(declared))
                .flatten()
                .filter(|bytes| *bytes > 0),
            sha256: consistent.then(|| digest(&lfs["sha256"])).flatten(),
            blob: lfs
                .is_null()
                .then(|| git_blob(&sibling["blobId"]))
                .flatten(),
        });
    }
    Ok(RepoInfo {
        id: summary.id.clone(),
        revision: value["sha"]
            .as_str()
            .filter(|revision| valid_revision(revision))
            .map(str::to_owned),
        parameters: count(&value["gguf"]["total"]).filter(|total| *total > 0),
        files,
        files_truncated,
        summary,
    })
}

pub fn parse_resolve(prefix: &str, url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix(prefix)?.strip_prefix('/')?;
    let mut parts = rest.splitn(5, '/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next()? != "resolve" {
        return None;
    }
    let revision = parts.next()?;
    let file = parts.next()?;
    let repo = format!("{owner}/{name}");
    (valid_repo(&repo) && valid_revision(revision) && valid_file(file))
        .then(|| (repo, revision.to_owned(), file.to_owned()))
}
