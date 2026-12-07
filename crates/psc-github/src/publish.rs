//! Build one commit on the observed tip and never force-update a branch.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::*;

/// An explicit guarded change to a regular file.
pub enum Change<'a> {
    /// Create a missing path or replace the observed blob.
    Put {
        /// Repository-relative path.
        path: &'a str,
        /// Previously recorded Git blob ID, or None for creation.
        expected: Option<&'a str>,
        /// New file bytes.
        bytes: &'a [u8],
    },
    /// Point a path at a known blob from the observed tree.
    Reuse {
        /// Repository-relative destination.
        path: &'a str,
        /// Prior destination revision, or None if absent.
        expected: Option<&'a str>,
        /// Existing blob ID.
        source_sha: &'a str,
    },
    /// Remove one observed regular-file version.
    Remove {
        /// Repository-relative path.
        path: &'a str,
        /// Previously recorded Git blob ID.
        expected: &'a str,
    },
}

impl Change<'_> {
    fn guard(&self) -> (&str, Option<&str>) {
        match self {
            Self::Put { path, expected, .. } | Self::Reuse { path, expected, .. } => {
                (path, *expected)
            }
            Self::Remove { path, expected } => (path, Some(expected)),
        }
    }
}

#[derive(Serialize)]
struct TreeEdit<'a> {
    path: &'a str,
    mode: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(flatten)]
    object: TreeObject<'a>,
}

/// Either an existing object (null removes the path) or file text GitHub stores as a new blob.
#[derive(Serialize)]
#[serde(untagged)]
enum TreeObject<'a> {
    Sha { sha: Option<String> },
    Content { content: &'a str },
}

struct TreeEdits<'a> {
    edits: Vec<TreeEdit<'a>>,
    /// Expected blob IDs of the inline contents, to verify after the tree exists.
    inline: BTreeMap<&'a str, String>,
}

impl<'a> TreeEdits<'a> {
    /// Add changed text to the tree request and return the budget it used.
    ///
    /// One tree request creates the blob, which saves a request per file. The new
    /// tree is read back before any commit refers to it.
    fn inline(
        &mut self,
        snapshot: &Snapshot,
        path: &'a str,
        mode: &'a str,
        bytes: &'a [u8],
    ) -> Result<u64, RepositoryError> {
        let expected = super::adapter::blob_id(bytes);
        if snapshot.files.get(path).map(|entry| &entry.sha) == Some(&expected) {
            return Ok(0);
        }
        let content = std::str::from_utf8(bytes).map_err(|_| RepositoryError::Incomplete)?;
        self.inline.insert(path, expected);
        self.edits.push(TreeEdit {
            path,
            mode,
            kind: "blob",
            object: TreeObject::Content { content },
        });
        Ok(bytes.len() as u64)
    }
}

#[derive(Deserialize)]
struct FirstContent {
    commit: FirstCommit,
}

#[derive(Deserialize)]
struct FirstCommit {
    sha: String,
    parents: Vec<serde::de::IgnoredAny>,
}

impl Repository {
    pub(super) async fn bootstrap(
        &self,
        transport: &impl Transport,
        marker_path: &str,
        marker_bytes: &[u8],
        message: &str,
    ) -> Result<String, RepositoryError> {
        if !valid_path(marker_path) || message.trim().is_empty() {
            return Err(RepositoryError::Configuration);
        }
        if marker_bytes.len() as u64 > self.max_file_bytes {
            return Err(RepositoryError::BlobTooLarge);
        }
        let repository_id = self.repository_id(transport).await?;
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .map_err(|()| RepositoryError::Configuration)?
            .push("commits");
        url.query_pairs_mut().append_pair("per_page", "1");
        let mut request = Request::new(Method::GET, url);
        *request.headers_mut() = self.headers.clone();
        let (status, _) = transport.send(request, self.max_response_bytes).await?;
        match status {
            StatusCode::CONFLICT => {}
            StatusCode::OK => return Err(RepositoryError::StaleObservation),
            status => return Err(RepositoryError::Http(status.as_u16())),
        }
        let result: FirstContent = self.write(
            transport,
            Method::PUT,
            std::iter::once("contents").chain(marker_path.split('/')),
            json!({"message": message, "content": STANDARD.encode(marker_bytes), "branch": self.branch}),
            StatusCode::CREATED,
        ).await?;
        let sha = checked_sha(result.commit.sha)?;
        if !result.commit.parents.is_empty()
            || self.repository_id(transport).await? != repository_id
            || self.tip(transport).await? != sha
        {
            return Err(RepositoryError::StaleObservation);
        }
        Ok(sha.0)
    }

    pub(super) async fn publish(
        &self,
        transport: &impl Transport,
        snapshot: &Snapshot,
        changes: &[Change<'_>],
        message: &str,
    ) -> Result<String, RepositoryError> {
        if snapshot.branch != self.branch || message.trim().is_empty() {
            return Err(RepositoryError::Configuration);
        }
        let changes = self.checked_changes(transport, snapshot, changes).await?;
        let planned = self.tree_edits(transport, snapshot, changes).await?;
        if planned.edits.is_empty() {
            return Ok(snapshot.commit.clone());
        }
        let tree = self.create_tree(transport, snapshot, &planned).await?;
        self.advance(transport, snapshot, &tree, message).await
    }

    /// Refuse unusable changes and a moved branch before anything is uploaded.
    async fn checked_changes<'a>(
        &self,
        transport: &impl Transport,
        snapshot: &Snapshot,
        changes: &'a [Change<'a>],
    ) -> Result<BTreeMap<&'a str, &'a Change<'a>>, RepositoryError> {
        let changes = guarded_changes(snapshot, changes)?;
        if changes.values().any(|change| {
            matches!(change, Change::Put { bytes, .. } if bytes.len() as u64 > self.max_file_bytes)
        }) {
            return Err(RepositoryError::BlobTooLarge);
        }
        if self.repository_id(transport).await? != snapshot.repository_id
            || self.tip(transport).await?.0 != snapshot.commit
        {
            return Err(RepositoryError::StaleObservation);
        }
        let known: BTreeSet<_> = snapshot
            .files
            .values()
            .map(|entry| entry.sha.as_str())
            .collect();
        if changes.values().any(|change| {
            matches!(change, Change::Reuse { source_sha, .. } if !known.contains(source_sha))
        }) {
            return Err(RepositoryError::StaleObservation);
        }
        Ok(changes)
    }

    /// Turn the changes into tree edits, uploading a blob for any that cannot go inline.
    async fn tree_edits<'a>(
        &self,
        transport: &impl Transport,
        snapshot: &'a Snapshot,
        changes: BTreeMap<&'a str, &'a Change<'a>>,
    ) -> Result<TreeEdits<'a>, RepositoryError> {
        let mut planned = TreeEdits {
            edits: Vec::new(),
            inline: BTreeMap::new(),
        };
        let mut inline_budget = self.max_inline_bytes;
        for (path, change) in changes {
            let mode = snapshot
                .files
                .get(path)
                .map_or("100644", |entry| &entry.mode);
            let sha = match change {
                Change::Put { bytes, .. }
                    if bytes.len() as u64 <= inline_budget
                        && std::str::from_utf8(bytes).is_ok() =>
                {
                    inline_budget -= planned.inline(snapshot, path, mode, bytes)?;
                    continue;
                }
                Change::Put { bytes, .. } => Some(self.upload_blob(transport, bytes).await?),
                Change::Reuse { source_sha, .. } => Some((*source_sha).into()),
                Change::Remove { .. } => None,
            };
            if sha.as_ref() != snapshot.files.get(path).map(|entry| &entry.sha) {
                planned.edits.push(TreeEdit {
                    path,
                    mode,
                    kind: "blob",
                    object: TreeObject::Sha { sha },
                });
            }
        }
        Ok(planned)
    }

    async fn upload_blob(
        &self,
        transport: &impl Transport,
        bytes: &[u8],
    ) -> Result<String, RepositoryError> {
        let expected = super::adapter::blob_id(bytes);
        let response: GitId = self
            .write(
                transport,
                Method::POST,
                ["git", "blobs"],
                json!({"content": STANDARD.encode(bytes), "encoding": "base64"}),
                StatusCode::CREATED,
            )
            .await?;
        if response.sha != expected {
            return Err(RepositoryError::Incomplete);
        }
        Ok(expected)
    }

    /// Create the tree and verify the inline blobs by reading it back.
    async fn create_tree(
        &self,
        transport: &impl Transport,
        snapshot: &Snapshot,
        planned: &TreeEdits<'_>,
    ) -> Result<GitObjectId, RepositoryError> {
        let tree: GitId = self
            .write(
                transport,
                Method::POST,
                ["git", "trees"],
                json!({"base_tree": snapshot.tree, "tree": planned.edits}),
                StatusCode::CREATED,
            )
            .await?;
        let tree = checked_sha(tree.sha)?;
        if tree.0 == snapshot.tree {
            return Err(RepositoryError::Incomplete);
        }
        if !planned.inline.is_empty() {
            let mut created = Snapshot {
                repository_id: snapshot.repository_id,
                branch: snapshot.branch.clone(),
                commit: snapshot.commit.clone(),
                tree: tree.0.clone(),
                files: BTreeMap::new(),
                unavailable: BTreeSet::new(),
            };
            self.read_files(transport, &tree, &mut created).await?;
            if planned.inline.iter().any(|(path, expected)| {
                created.files.get(*path).map(|entry| &entry.sha) != Some(expected)
            }) {
                return Err(RepositoryError::Incomplete);
            }
        }
        Ok(tree)
    }

    /// Commit the tree on the observed tip and move the branch without force.
    async fn advance(
        &self,
        transport: &impl Transport,
        snapshot: &Snapshot,
        tree: &GitObjectId,
        message: &str,
    ) -> Result<String, RepositoryError> {
        let commit: GitId = self
            .write(
                transport,
                Method::POST,
                ["git", "commits"],
                json!({"message": message, "tree":tree.0, "parents":[snapshot.commit]}),
                StatusCode::CREATED,
            )
            .await?;
        let commit = checked_sha(commit.sha)?;

        // Check again after preparing the commit. The provider still has to reject
        // a divergent concurrent update to the reference.
        if self.tip(transport).await?.0 != snapshot.commit {
            return Err(RepositoryError::StaleObservation);
        }
        let published: Reference = match self
            .write(
                transport,
                Method::PATCH,
                ["git", "refs", "heads"]
                    .into_iter()
                    .chain(self.branch.split('/')),
                json!({"sha":commit.0, "force":false}),
                StatusCode::OK,
            )
            .await
        {
            Err(RepositoryError::Http(409 | 422))
                if self.tip(transport).await?.0 != snapshot.commit =>
            {
                return Err(RepositoryError::StaleObservation);
            }
            result => result?,
        };
        if published.reference != format!("refs/heads/{}", self.branch)
            || published.object.sha != commit.0
        {
            return Err(RepositoryError::Incomplete);
        }
        Ok(commit.0)
    }

    async fn write<'a, T: DeserializeOwned>(
        &self,
        transport: &impl Transport,
        method: Method,
        segments: impl IntoIterator<Item = &'a str>,
        body: Value,
        success: StatusCode,
    ) -> Result<T, RepositoryError> {
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .map_err(|()| RepositoryError::Configuration)?
            .extend(segments);
        let mut request = Request::new(method, url);
        *request.headers_mut() = self.headers.clone();
        request.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        *request.body_mut() = Some(psc_transport::Body::from(body.to_string()));
        let (status, body) = transport.send(request, self.max_response_bytes).await?;
        if status != success {
            return Err(RepositoryError::Http(status.as_u16()));
        }
        serde_json::from_slice(&body).map_err(|_| RepositoryError::Incomplete)
    }
}

fn guarded_changes<'a>(
    snapshot: &Snapshot,
    changes: &'a [Change<'a>],
) -> Result<BTreeMap<&'a str, &'a Change<'a>>, RepositoryError> {
    let mut planned = BTreeMap::new();
    for change in changes {
        let (path, expected) = change.guard();
        if !valid_path(path) || planned.insert(path, change).is_some() {
            return Err(RepositoryError::Configuration);
        }
        if snapshot.files.get(path).map(|entry| entry.sha.as_str()) != expected
            || snapshot.unavailable.contains(path)
        {
            return Err(RepositoryError::StaleObservation);
        }
        // A file mutation must not replace a directory or traverse an existing
        // regular file, symlink, or submodule.
        let prefix = format!("{path}/");
        if snapshot
            .files
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(found, _)| found.starts_with(&prefix))
            || snapshot
                .unavailable
                .range(prefix.clone()..)
                .next()
                .is_some_and(|found| found.starts_with(&prefix))
            || path.match_indices('/').any(|(index, _)| {
                snapshot.files.contains_key(&path[..index])
                    || snapshot.unavailable.contains(&path[..index])
            })
        {
            return Err(RepositoryError::StaleObservation);
        }
    }
    if planned.keys().any(|path| {
        path.match_indices('/')
            .any(|(index, _)| planned.contains_key(&path[..index]))
    }) {
        return Err(RepositoryError::Configuration);
    }
    Ok(planned)
}
