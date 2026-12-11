use crate::artifacts::{ArtifactError, SourcePolicy, policy_client, source_url};
use reqwest::{StatusCode, header};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;

const MAX_REDIRECTS: usize = 5;
const RELEASE_DOCUMENT_BYTES: usize = 2 * 1024 * 1024;
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const TRANSFER_DEADLINE: Duration = Duration::from_secs(2 * 60 * 60);
const USER_AGENT: &str = "juiced-engine-installer";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadError {
    Offline,
    SourcePolicy,
    Network,
    Status,
    DigestUnavailable,
    HashMismatch,
    SizeMismatch,
    Storage,
    Deadline,
    Cancelled,
}

impl DownloadError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Offline => "engine_source_offline",
            Self::SourcePolicy => "engine_source_policy",
            Self::Network => "engine_network",
            Self::Status => "engine_source_status",
            Self::DigestUnavailable => "engine_digest_unavailable",
            Self::HashMismatch => "engine_hash_mismatch",
            Self::SizeMismatch => "engine_size_mismatch",
            Self::Storage => "engine_storage",
            Self::Deadline => "engine_download_deadline",
            Self::Cancelled => "cancelled",
        }
    }
}

impl From<ArtifactError> for DownloadError {
    fn from(error: ArtifactError) -> Self {
        match error {
            ArtifactError::Offline => Self::Offline,
            ArtifactError::SourcePolicy => Self::SourcePolicy,
            _ => Self::Network,
        }
    }
}

/// A bearer token and the URL prefix it is sent to. It never follows a redirect elsewhere.
#[derive(Clone, Copy)]
pub struct Auth<'a> {
    pub prefix: &'a str,
    pub token: &'a str,
}

async fn open_with(
    url: &str,
    policy: SourcePolicy,
    accept: &'static str,
    auth: Option<Auth<'_>>,
    query: bool,
) -> Result<reqwest::Response, DownloadError> {
    let mut url = source_url(url, policy, query)?;
    for _ in 0..=MAX_REDIRECTS {
        let client = policy_client(&url, policy).await?;
        let mut request = client
            .get(url.clone())
            .header(header::ACCEPT, accept)
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::USER_AGENT, USER_AGENT);
        if let Some(auth) = auth.filter(|auth| url.as_str().starts_with(auth.prefix)) {
            request = request.bearer_auth(auth.token);
        }
        let request = request.send();
        let response = tokio::time::timeout(IDLE_TIMEOUT, request)
            .await
            .map_err(|_| DownloadError::Network)?
            .map_err(|_| DownloadError::Network)?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or(DownloadError::SourcePolicy)?;
            let next = url
                .join(location)
                .map_err(|_| DownloadError::SourcePolicy)?;
            url = source_url(next.as_str(), policy, true)?;
            continue;
        }
        if response.status() != StatusCode::OK {
            return Err(DownloadError::Status);
        }
        if response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|value| value != "identity")
        {
            return Err(DownloadError::SourcePolicy);
        }
        return Ok(response);
    }
    Err(DownloadError::SourcePolicy)
}

const GITHUB_API_PREFIX: &str = "https://api.github.com/";
const RELEASE_LISTING_BYTES: usize = 16 * 1024 * 1024;

async fn document(
    url: &str,
    policy: SourcePolicy,
    limit: usize,
    token: Option<&str>,
) -> Result<Vec<u8>, DownloadError> {
    let auth = token.map(|token| Auth {
        prefix: GITHUB_API_PREFIX,
        token,
    });
    read_document(
        url,
        policy,
        "application/vnd.github+json",
        limit,
        auth,
        false,
    )
    .await
}

async fn read_document(
    url: &str,
    policy: SourcePolicy,
    accept: &'static str,
    limit: usize,
    auth: Option<Auth<'_>>,
    query: bool,
) -> Result<Vec<u8>, DownloadError> {
    let mut response = open_with(url, policy, accept, auth, query).await?;
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(DownloadError::DigestUnavailable);
    }
    let mut body = Vec::new();
    while let Some(chunk) = tokio::time::timeout(IDLE_TIMEOUT, response.chunk())
        .await
        .map_err(|_| DownloadError::Network)?
        .map_err(|_| DownloadError::Network)?
    {
        if body.len() + chunk.len() > limit {
            return Err(DownloadError::DigestUnavailable);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// The newest releases of a GitHub repository. `JUICED_GITHUB_TOKEN`, when set, raises
/// GitHub's limit of 60 anonymous API requests an hour.
pub async fn releases(
    url: &str,
    policy: SourcePolicy,
) -> Result<Vec<super::upstream::Release>, DownloadError> {
    let token = std::env::var("JUICED_GITHUB_TOKEN").ok();
    let body = document(url, policy, RELEASE_LISTING_BYTES, token.as_deref()).await?;
    super::upstream::parse_releases(&body).ok_or(DownloadError::DigestUnavailable)
}

/// The newest release of a PyPI package.
pub async fn pypi(
    url: &str,
    policy: SourcePolicy,
) -> Result<super::upstream::PypiRelease, DownloadError> {
    let body = document(url, policy, RELEASE_LISTING_BYTES, None).await?;
    super::upstream::parse_pypi(&body).ok_or(DownloadError::DigestUnavailable)
}

const MANIFEST_TYPES: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// An anonymous pull token for one repository of an OCI registry.
pub async fn registry_token(
    base: &str,
    repository: &str,
    policy: SourcePolicy,
) -> Result<String, DownloadError> {
    let url = format!(
        "{}/token?scope=repository:{repository}:pull",
        base.trim_end_matches('/')
    );
    let body = read_document(
        &url,
        policy,
        "application/json",
        RELEASE_DOCUMENT_BYTES,
        None,
        true,
    )
    .await?;
    serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|document| document["token"].as_str().map(str::to_owned))
        .ok_or(DownloadError::DigestUnavailable)
}

fn registry_auth<'a>(base: &'a str, token: &'a str) -> Auth<'a> {
    Auth {
        prefix: base.trim_end_matches('/'),
        token,
    }
}

/// The tags of an image repository.
pub async fn image_tags(
    base: &str,
    repository: &str,
    policy: SourcePolicy,
) -> Result<Vec<String>, DownloadError> {
    let token = registry_token(base, repository, policy).await?;
    let url = format!(
        "{}/v2/{repository}/tags/list?n=10000",
        base.trim_end_matches('/')
    );
    let body = read_document(
        &url,
        policy,
        "application/json",
        RELEASE_LISTING_BYTES,
        Some(registry_auth(base, &token)),
        true,
    )
    .await?;
    super::upstream::parse_tags(&body).ok_or(DownloadError::DigestUnavailable)
}

/// The linux/amd64 manifest of an image tag: its digest and its layers' digests and sizes.
pub async fn image_manifest(
    base: &str,
    repository: &str,
    tag: &str,
    policy: SourcePolicy,
) -> Result<super::upstream::Manifest, DownloadError> {
    let token = registry_token(base, repository, policy).await?;
    let auth = Some(registry_auth(base, &token));
    let base = base.trim_end_matches('/');
    let mut reference = tag.to_owned();
    for _ in 0..2 {
        let url = format!("{base}/v2/{repository}/manifests/{reference}");
        let body = read_document(
            &url,
            policy,
            MANIFEST_TYPES,
            RELEASE_DOCUMENT_BYTES,
            auth,
            false,
        )
        .await?;
        match super::upstream::parse_manifest(&body).ok_or(DownloadError::DigestUnavailable)? {
            super::upstream::Parsed::Index(digest) => reference = format!("sha256:{digest}"),
            super::upstream::Parsed::Manifest(layers) => {
                let digest = format!("{:x}", Sha256::digest(&body));
                return Ok(super::upstream::Manifest { digest, layers });
            }
        }
    }
    Err(DownloadError::DigestUnavailable)
}

pub async fn published_digest(
    release_url: &str,
    asset: &str,
    policy: SourcePolicy,
) -> Result<(String, u64), DownloadError> {
    let body = document(release_url, policy, RELEASE_DOCUMENT_BYTES, None).await?;
    digest_from_release(&body, asset)
}

pub fn digest_from_release(body: &[u8], asset: &str) -> Result<(String, u64), DownloadError> {
    let document: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| DownloadError::DigestUnavailable)?;
    let entry = document["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|entry| entry["name"] == asset))
        .ok_or(DownloadError::DigestUnavailable)?;
    let digest = entry["digest"]
        .as_str()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or(DownloadError::DigestUnavailable)?;
    let size = entry["size"]
        .as_u64()
        .filter(|size| *size > 0)
        .ok_or(DownloadError::DigestUnavailable)?;
    Ok((digest.to_owned(), size))
}

/// Size and SHA-256 are confirmed only at end of stream, so callers must not extract the
/// written file after an error.
pub async fn fetch(
    url: &str,
    policy: SourcePolicy,
    expected_sha256: &str,
    expected_bytes: u64,
    target: &Path,
    progress: &AtomicU64,
    stopped: impl Fn() -> bool,
) -> Result<(), DownloadError> {
    fetch_with(
        url,
        None,
        policy,
        (expected_sha256, expected_bytes),
        target,
        progress,
        stopped,
    )
    .await
}

/// Fetches one image layer blob; `progress` counts this layer's bytes only.
pub async fn fetch_layer(
    (base, token): (&str, &str),
    url: &str,
    policy: SourcePolicy,
    expected: (&str, u64),
    target: &Path,
    progress: &AtomicU64,
    stopped: impl Fn() -> bool,
) -> Result<(), DownloadError> {
    fetch_with(
        url,
        Some(registry_auth(base, token)),
        policy,
        expected,
        target,
        progress,
        stopped,
    )
    .await
}

async fn fetch_with(
    url: &str,
    auth: Option<Auth<'_>>,
    policy: SourcePolicy,
    (expected_sha256, expected_bytes): (&str, u64),
    target: &Path,
    progress: &AtomicU64,
    stopped: impl Fn() -> bool,
) -> Result<(), DownloadError> {
    let deadline = Instant::now() + TRANSFER_DEADLINE;
    let mut response = open_with(url, policy, "application/octet-stream", auth, false).await?;
    if response
        .content_length()
        .is_some_and(|length| length != expected_bytes)
    {
        return Err(DownloadError::SizeMismatch);
    }
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .await
        .map_err(|_| DownloadError::Storage)?;
    let mut digest = Sha256::new();
    let mut written = 0u64;
    loop {
        if stopped() {
            return Err(DownloadError::Cancelled);
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or(DownloadError::Deadline)?;
        let chunk = tokio::time::timeout(IDLE_TIMEOUT.min(remaining), response.chunk())
            .await
            .map_err(|_| DownloadError::Network)?
            .map_err(|_| DownloadError::Network)?;
        let Some(chunk) = chunk else {
            break;
        };
        written = written
            .checked_add(chunk.len() as u64)
            .filter(|bytes| *bytes <= expected_bytes)
            .ok_or(DownloadError::SizeMismatch)?;
        digest.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|_| DownloadError::Storage)?;
        progress.store(written, Ordering::Release);
    }
    if written != expected_bytes {
        return Err(DownloadError::SizeMismatch);
    }
    if format!("{:x}", digest.finalize()) != expected_sha256 {
        return Err(DownloadError::HashMismatch);
    }
    file.sync_all().await.map_err(|_| DownloadError::Storage)?;
    Ok(())
}
