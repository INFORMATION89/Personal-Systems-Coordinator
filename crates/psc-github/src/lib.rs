//! GitHub Git-data operations used by a guarded synchronization cycle.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use psc_transport::header::{self, HeaderMap, HeaderValue};
use psc_transport::{
    HttpClient, HttpError, Method, Request, RequestPolicy, StatusCode, Url, retry_after,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;

mod adapter;
mod publish;

pub use adapter::AdapterConfig;
pub use publish::Change;

const API: &str = "https://api.github.com";
const API_VERSION: &str = "2026-03-10";
const COMPARE_FILE_LIMIT: usize = 300;

/// Repository configuration selected by the host.
pub struct RepositoryConfig {
    /// Repository owner.
    pub owner: String,
    /// Repository name.
    pub name: String,
    /// Chosen branch without the refs/heads prefix.
    pub branch: String,
    /// Host application User-Agent sent to GitHub.
    pub user_agent: String,
    /// Byte limit for one JSON response.
    pub max_response_bytes: u64,
    /// Byte limit for one application file.
    pub max_file_bytes: u64,
    /// Maximum subtree requests per snapshot when the recursive listing is truncated.
    pub max_tree_requests: u32,
    /// Total bytes of small UTF-8 files sent inline in one tree request. Zero disables inlining.
    pub max_inline_bytes: u64,
}

/// GitHub route failures safe for a host to report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryError {
    /// Credentials, headers or repository settings are invalid.
    Configuration,
    /// The repository is public or the token lacks confirmed push permission.
    RepositoryNotWritablePrivate,
    /// The chosen ref is absent.
    BranchMissing,
    /// GitHub reported a Git database conflict. An empty repository also returns this status.
    GitDatabaseConflict,
    /// A provider response could not safely establish a complete result.
    Incomplete,
    /// A blob exceeded the configured content size limit.
    BlobTooLarge,
    /// The branch or file did not match the observation.
    StaleObservation,
    /// The transport failed.
    Transport(HttpError),
    /// GitHub reported a primary or secondary request limit.
    RateLimited {
        /// Minimum delay before another request, if available.
        retry_after_seconds: Option<u64>,
    },
    /// GitHub returned a non-success status.
    Http(u16),
}

impl fmt::Display for RepositoryError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        // This enum contains only public status codes and sanitized transport outcomes.
        write!(output, "{self:?}")
    }
}

impl std::error::Error for RepositoryError {}

/// A regular Git blob in the selected branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobEntry {
    /// Git blob ID for comparing a known version.
    pub sha: String,
    /// Git mode of the stored file.
    pub mode: String,
}

/// A complete observation made against one immutable Git commit.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    repository_id: u64,
    branch: String,
    commit: String,
    tree: String,
    files: BTreeMap<String, BlobEntry>,
    unavailable: BTreeSet<String>,
}

/// Result of comparing two known commit IDs.
#[derive(Debug, PartialEq, Eq)]
pub enum ChangeSet {
    /// Paths of changed files, including old paths of renamed files.
    Paths(BTreeSet<String>),
    /// The comparison cannot prove completeness. Obtain a full snapshot.
    FullSnapshotRequired,
}

/// GitHub client for a single repository and branch.
pub struct GitHubRepository {
    client: HttpClient,
    repository: Repository,
}

impl GitHubRepository {
    /// Configure a selected repository with a token from secure storage.
    pub fn new(
        config: RepositoryConfig,
        access_token: &str,
        client: HttpClient,
    ) -> Result<Self, RepositoryError> {
        Ok(Self {
            client,
            repository: Repository::new(config, access_token)?,
        })
    }

    /// Verify private writable repository access and read the chosen branch.
    pub async fn snapshot(&self) -> Result<Snapshot, RepositoryError> {
        self.repository.snapshot(&self.client).await
    }

    /// Create the first workspace marker on the chosen branch of an empty repository.
    pub async fn bootstrap(
        &self,
        marker_path: &str,
        marker_bytes: &[u8],
        message: &str,
    ) -> Result<String, RepositoryError> {
        self.repository
            .bootstrap(&self.client, marker_path, marker_bytes, message)
            .await
    }

    /// Publish one non-force commit for a guarded batch based on an earlier snapshot.
    pub async fn publish(
        &self,
        snapshot: &Snapshot,
        changes: &[Change<'_>],
        message: &str,
    ) -> Result<String, RepositoryError> {
        self.repository
            .publish(&self.client, snapshot, changes, message)
            .await
    }

    /// Read the bytes of one immutable blob, subject to the file-size limit.
    pub async fn read_blob(
        &self,
        sha: &str,
        max_file_bytes: u64,
    ) -> Result<Vec<u8>, RepositoryError> {
        self.repository
            .read_blob(&self.client, sha, max_file_bytes)
            .await
    }

    /// Compare immutable revisions or request a complete scan.
    pub async fn changed_paths(
        &self,
        before: &str,
        after: &str,
    ) -> Result<ChangeSet, RepositoryError> {
        self.repository
            .changed_paths(&self.client, before, after)
            .await
    }
}

struct Repository {
    endpoint: Url,
    branch: String,
    headers: HeaderMap,
    max_response_bytes: u64,
    max_file_bytes: u64,
    max_tree_requests: u32,
    max_inline_bytes: u64,
}

impl Repository {
    fn new(config: RepositoryConfig, token: &str) -> Result<Self, RepositoryError> {
        if token.is_empty()
            || !component(&config.owner)
            || !component(&config.name)
            || !valid_path(&config.branch)
            || config.max_response_bytes == 0
            || config.max_file_bytes == 0
            || config.max_tree_requests == 0
            || config.user_agent.trim().is_empty()
        {
            return Err(RepositoryError::Configuration);
        }
        let mut endpoint = Url::parse(API).map_err(|_| RepositoryError::Configuration)?;
        endpoint
            .path_segments_mut()
            .map_err(|()| RepositoryError::Configuration)?
            .extend(["repos", &config.owner, &config.name]);
        let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| RepositoryError::Configuration)?;
        value.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, value);
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_str(&config.user_agent)
                .map_err(|_| RepositoryError::Configuration)?,
        );
        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        headers.insert(
            "x-github-api-version",
            HeaderValue::from_static(API_VERSION),
        );
        Ok(Self {
            endpoint,
            branch: config.branch,
            headers,
            max_response_bytes: config.max_response_bytes,
            max_file_bytes: config.max_file_bytes,
            max_tree_requests: config.max_tree_requests,
            max_inline_bytes: config.max_inline_bytes,
        })
    }

    async fn repository_id(&self, transport: &impl Transport) -> Result<u64, RepositoryError> {
        let info: RepositoryInfo = self.get(transport, [], false).await?;
        if !info.private || !info.permissions.is_some_and(|permission| permission.push) {
            return Err(RepositoryError::RepositoryNotWritablePrivate);
        }
        Ok(info.id)
    }

    async fn tip(&self, transport: &impl Transport) -> Result<GitObjectId, RepositoryError> {
        let reference: Reference = self
            .get(
                transport,
                ["git", "ref", "heads"]
                    .into_iter()
                    .chain(self.branch.split('/')),
                false,
            )
            .await
            .map_err(|error| match error {
                RepositoryError::Http(404) => RepositoryError::BranchMissing,
                RepositoryError::Http(409) => RepositoryError::GitDatabaseConflict,
                error => error,
            })?;
        let commit_id = checked_sha(reference.object.sha)?;
        if reference.reference != format!("refs/heads/{}", self.branch) {
            return Err(RepositoryError::Incomplete);
        }
        Ok(commit_id)
    }

    async fn snapshot(&self, transport: &impl Transport) -> Result<Snapshot, RepositoryError> {
        let repository_id = self.repository_id(transport).await?;
        let commit_id = self.tip(transport).await?;
        let commit: Commit = self
            .get(transport, ["git", "commits", commit_id.0.as_str()], false)
            .await?;
        if commit.sha != commit_id.0 {
            return Err(RepositoryError::Incomplete);
        }
        let tree_id = checked_sha(commit.tree.sha)?;
        let mut snapshot = Snapshot {
            repository_id,
            branch: self.branch.clone(),
            commit: commit_id.0,
            tree: tree_id.0.clone(),
            files: BTreeMap::new(),
            unavailable: BTreeSet::new(),
        };
        self.read_files(transport, &tree_id, &mut snapshot).await?;
        Ok(snapshot)
    }

    /// Read every file of a tree into `snapshot`, walking subtrees if the listing is truncated.
    async fn read_files(
        &self,
        transport: &impl Transport,
        tree_id: &GitObjectId,
        snapshot: &mut Snapshot,
    ) -> Result<(), RepositoryError> {
        let tree = self.tree(transport, tree_id, true).await?;
        let mut observed = BTreeSet::new();
        if tree.truncated {
            let mut pending = vec![(String::new(), tree_id.to_owned())];
            let mut requests = 0;
            while let Some((prefix, id)) = pending.pop() {
                requests += 1;
                if requests > self.max_tree_requests {
                    return Err(RepositoryError::Incomplete);
                }
                let tree = self.tree(transport, &id, false).await?;
                if tree.truncated {
                    return Err(RepositoryError::Incomplete);
                }
                for entry in tree.tree {
                    if !component(&entry.path) {
                        return Err(RepositoryError::Incomplete);
                    }
                    let path = if prefix.is_empty() {
                        entry.path.clone()
                    } else {
                        format!("{prefix}/{}", entry.path)
                    };
                    if !observed.insert(path.clone()) {
                        return Err(RepositoryError::Incomplete);
                    }
                    if entry.kind == "tree" && entry.mode == "040000" {
                        pending.push((path, checked_sha(entry.sha)?));
                    } else {
                        snapshot.insert(path, entry)?;
                    }
                }
            }
        } else {
            for entry in tree.tree {
                if !valid_path(&entry.path) || !observed.insert(entry.path.clone()) {
                    return Err(RepositoryError::Incomplete);
                }
                if entry.kind == "tree" && entry.mode == "040000" {
                    checked_sha(entry.sha)?;
                } else {
                    snapshot.insert(entry.path.clone(), entry)?;
                }
            }
        }
        Ok(())
    }

    async fn tree(
        &self,
        transport: &impl Transport,
        id: &GitObjectId,
        recursive: bool,
    ) -> Result<Tree, RepositoryError> {
        let tree: Tree = self
            .get(transport, ["git", "trees", id.0.as_str()], recursive)
            .await?;
        if tree.sha != id.0 {
            return Err(RepositoryError::Incomplete);
        }
        Ok(tree)
    }

    async fn read_blob(
        &self,
        transport: &impl Transport,
        sha: &str,
        max_file_bytes: u64,
    ) -> Result<Vec<u8>, RepositoryError> {
        if !valid_sha(sha) {
            return Err(RepositoryError::Configuration);
        }
        let blob: RemoteBlob = self.get(transport, ["git", "blobs", sha], false).await?;
        if blob.sha != sha || blob.encoding != "base64" {
            return Err(RepositoryError::Incomplete);
        }
        if blob.size > max_file_bytes.min(self.max_file_bytes) {
            return Err(RepositoryError::BlobTooLarge);
        }
        let mut encoded: Vec<u8> = blob.content.into_bytes();
        encoded.retain(|byte| !matches!(byte, b'\r' | b'\n'));
        let advertised_bytes =
            usize::try_from(blob.size).map_err(|_| RepositoryError::BlobTooLarge)?;
        let max_encoded = advertised_bytes
            .div_ceil(3)
            .checked_mul(4)
            .ok_or(RepositoryError::BlobTooLarge)?;
        if encoded.len() > max_encoded {
            return Err(RepositoryError::Incomplete);
        }
        let decoded = STANDARD
            .decode(encoded)
            .map_err(|_| RepositoryError::Incomplete)?;
        if decoded.len() != advertised_bytes {
            return Err(RepositoryError::Incomplete);
        }
        Ok(decoded)
    }

    async fn changed_paths(
        &self,
        transport: &impl Transport,
        before: &str,
        after: &str,
    ) -> Result<ChangeSet, RepositoryError> {
        if !valid_sha(before) || !valid_sha(after) {
            return Err(RepositoryError::Configuration);
        }
        if before == after {
            return Ok(ChangeSet::Paths(BTreeSet::new()));
        }
        let span = format!("{before}...{after}");
        let comparison: Compare = match self.get(transport, ["compare", &span], false).await {
            Ok(body) => body,
            Err(RepositoryError::Http(404 | 409 | 422)) => {
                return Ok(ChangeSet::FullSnapshotRequired);
            }
            Err(error) => return Err(error),
        };
        let Some(files) = comparison.files else {
            return Ok(ChangeSet::FullSnapshotRequired);
        };
        if comparison.status != "ahead"
            || comparison.base_commit.sha != before
            || comparison.merge_base_commit.sha != before
            || files.len() >= COMPARE_FILE_LIMIT
        {
            return Ok(ChangeSet::FullSnapshotRequired);
        }
        let mut paths = BTreeSet::new();
        for file in files {
            if !valid_path(&file.filename) {
                return Ok(ChangeSet::FullSnapshotRequired);
            }
            paths.insert(file.filename);
            if let Some(old) = file.previous_filename {
                if !valid_path(&old) {
                    return Ok(ChangeSet::FullSnapshotRequired);
                }
                paths.insert(old);
            } else if file.status == "renamed" {
                return Ok(ChangeSet::FullSnapshotRequired);
            }
        }
        Ok(ChangeSet::Paths(paths))
    }

    async fn get<'a, T: DeserializeOwned>(
        &self,
        transport: &impl Transport,
        segments: impl IntoIterator<Item = &'a str>,
        recursive: bool,
    ) -> Result<T, RepositoryError> {
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .map_err(|()| RepositoryError::Configuration)?
            .extend(segments);
        if recursive {
            url.query_pairs_mut().append_pair("recursive", "1");
        }
        let mut request = Request::new(Method::GET, url);
        *request.headers_mut() = self.headers.clone();
        let (status, body) = transport.send(request, self.max_response_bytes).await?;
        if status != StatusCode::OK {
            return Err(RepositoryError::Http(status.as_u16()));
        }
        serde_json::from_slice(&body).map_err(|_| RepositoryError::Incomplete)
    }
}

impl Snapshot {
    /// Commit ID pinned by the completed observation.
    pub fn commit(&self) -> &str {
        &self.commit
    }

    /// Regular files keyed by repository-relative path.
    pub fn files(&self) -> &BTreeMap<String, BlobEntry> {
        &self.files
    }

    /// Symlinks and submodules excluded from regular file operations.
    pub fn unavailable(&self) -> &BTreeSet<String> {
        &self.unavailable
    }

    fn insert(&mut self, path: String, entry: TreeEntry) -> Result<(), RepositoryError> {
        if !valid_path(&path) || self.files.contains_key(&path) || self.unavailable.contains(&path)
        {
            return Err(RepositoryError::Incomplete);
        }
        match (entry.kind.as_str(), entry.mode.as_str()) {
            ("blob", "100644" | "100755") => {
                let sha = checked_sha(entry.sha)?.0;
                self.files.insert(
                    path,
                    BlobEntry {
                        sha,
                        mode: entry.mode,
                    },
                );
            }
            ("blob", "120000") | ("commit", "160000") => {
                self.unavailable.insert(path);
            }
            _ => return Err(RepositoryError::Incomplete),
        }
        Ok(())
    }
}

fn component(value: &str) -> bool {
    !value.is_empty() && !matches!(value, "." | "..") && !value.contains(['/', '\\', '\0'])
}

fn valid_path(value: &str) -> bool {
    value.split('/').all(component)
}

fn valid_sha(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Clone, PartialEq, Eq)]
struct GitObjectId(String);

fn checked_sha(sha: String) -> Result<GitObjectId, RepositoryError> {
    if valid_sha(&sha) {
        Ok(GitObjectId(sha))
    } else {
        Err(RepositoryError::Incomplete)
    }
}

trait Transport {
    fn send(
        &self,
        request: Request,
        limit: u64,
    ) -> impl Future<Output = Result<(StatusCode, Vec<u8>), RepositoryError>> + Send;
}

impl Transport for HttpClient {
    async fn send(
        &self,
        request: Request,
        limit: u64,
    ) -> Result<(StatusCode, Vec<u8>), RepositoryError> {
        let retry_safe = request.method() == Method::GET;
        let response = self
            .send(
                request,
                RequestPolicy {
                    retry_safe,
                    defer_rate_limits: true,
                    ..RequestPolicy::default()
                },
            )
            .await
            .map_err(RepositoryError::Transport)?;
        let status = response.status();
        if matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        ) {
            let now = SystemTime::now();
            if let Some(error) = rate_limit(status, response.headers(), &[], now) {
                return Err(error);
            }
            // Some secondary limits use only an error message. Keep this read bounded
            // and retain the original HTTP status if the body cannot be inspected.
            if let Ok(body) = response.read_body(limit.min(4096)).await
                && let Some(error) = rate_limit(status, &HeaderMap::new(), &body, now)
            {
                return Err(error);
            }
            return Ok((status, Vec::new()));
        }
        let bytes = if status.is_success() {
            response
                .read_body(limit)
                .await
                .map_err(RepositoryError::Transport)?
        } else {
            Vec::new()
        };
        Ok((status, bytes))
    }
}

fn rate_limit(
    status: StatusCode,
    headers: &HeaderMap,
    body: &[u8],
    now: SystemTime,
) -> Option<RepositoryError> {
    #[derive(Deserialize)]
    struct ErrorMessage {
        message: String,
    }

    let retry_header = headers.get(header::RETRY_AFTER);
    let exhausted = headers
        .get("x-ratelimit-remaining")
        .is_some_and(|value| value == "0");
    if status != StatusCode::TOO_MANY_REQUESTS
        && !(status == StatusCode::FORBIDDEN
            && (retry_header.is_some()
                || exhausted
                || serde_json::from_slice::<ErrorMessage>(body)
                    .is_ok_and(|error| error.message.to_ascii_lowercase().contains("rate limit"))))
    {
        return None;
    }
    let delay = retry_header
        .and_then(|value| retry_after(value.to_str().ok()?, now))
        .map(|delay| {
            delay
                .as_secs()
                .saturating_add(u64::from(delay.subsec_nanos() != 0))
        })
        .or_else(|| {
            if !exhausted {
                return None;
            }
            let reset: u64 = headers
                .get("x-ratelimit-reset")?
                .to_str()
                .ok()?
                .parse()
                .ok()?;
            let now = now.duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(reset.saturating_sub(now))
        });
    // GitHub asks clients to wait at least one minute when it provides no usable delay.
    Some(RepositoryError::RateLimited {
        retry_after_seconds: Some(delay.unwrap_or(60)),
    })
}

#[derive(Deserialize)]
struct RepositoryInfo {
    id: u64,
    private: bool,
    permissions: Option<Permission>,
}
#[derive(Deserialize)]
struct Permission {
    push: bool,
}
#[derive(Deserialize)]
struct Reference {
    #[serde(rename = "ref")]
    reference: String,
    object: GitId,
}
#[derive(Deserialize)]
struct GitId {
    sha: String,
}
#[derive(Deserialize)]
struct Commit {
    sha: String,
    tree: GitId,
}
#[derive(Deserialize)]
struct Tree {
    sha: String,
    truncated: bool,
    tree: Vec<TreeEntry>,
}
#[derive(Deserialize)]
struct TreeEntry {
    path: String,
    mode: String,
    sha: String,
    #[serde(rename = "type")]
    kind: String,
}
#[derive(Deserialize)]
struct RemoteBlob {
    sha: String,
    size: u64,
    encoding: String,
    content: String,
}

#[derive(Deserialize)]
struct Compare {
    status: String,
    base_commit: GitId,
    merge_base_commit: GitId,
    files: Option<Vec<ComparedFile>>,
}
#[derive(Deserialize)]
struct ComparedFile {
    filename: String,
    status: String,
    previous_filename: Option<String>,
}

#[cfg(all(test, unix))]
mod engine_tests;
#[cfg(test)]
mod tests;
