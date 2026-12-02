//! A transaction-scoped storage view backed by the Git data API.

use psc_adapter::{
    AdapterError, Capabilities, DeletionRecord, ListedFile, Listing, MetadataSnapshot,
    StorageAdapter, StoredFile, WriteGuard,
};
use serde::Serialize;
use sha1::{Digest, Sha1};

use super::*;

const TOMBSTONES: &str = "tombstones";

/// Workspace paths and commit details supplied by the host.
pub struct AdapterConfig<'a> {
    /// App identifier used in the deletion log path.
    pub app_id: &'a str,
    /// Top-level folder for synchronized app files.
    pub app_folder: &'a str,
    /// Top-level folder containing PSC workspace metadata.
    pub metadata_folder: &'a str,
    /// Commit message for changes published by this adapter.
    pub commit_message: &'a str,
}

impl GitHubRepository {
    /// Create a lazy adapter. Its first operation pins a fresh repository snapshot.
    pub fn adapter<'a>(
        &'a self,
        config: AdapterConfig<'_>,
    ) -> Result<impl StorageAdapter + use<'a>, RepositoryError> {
        Batch::new(&self.repository, &self.client, config)
    }
}

struct StagedFile {
    file: StoredFile,
    reuse: bool,
}

pub(super) struct Batch<'a, T> {
    repository: &'a Repository,
    transport: &'a T,
    content: String,
    metadata: String,
    tombstones: String,
    excluded_metadata: String,
    message: String,
    snapshot: Option<Snapshot>,
    changes: BTreeMap<String, Option<StagedFile>>,
    metadata_generation: u64,
}

impl<'a, T: Transport> Batch<'a, T> {
    pub(super) fn new(
        repository: &'a Repository,
        transport: &'a T,
        config: AdapterConfig<'_>,
    ) -> Result<Self, RepositoryError> {
        if ![config.app_id, config.app_folder, config.metadata_folder]
            .into_iter()
            .all(component)
            || config
                .app_folder
                .eq_ignore_ascii_case(config.metadata_folder)
            || config.commit_message.trim().is_empty()
        {
            return Err(RepositoryError::Configuration);
        }
        Ok(Self {
            repository,
            transport,
            content: format!("{}/", config.app_folder),
            metadata: format!("{}/", config.metadata_folder),
            tombstones: format!("{}/{TOMBSTONES}/{}/", config.metadata_folder, config.app_id),
            excluded_metadata: format!("{}/{TOMBSTONES}/", config.metadata_folder),
            message: config.commit_message.into(),
            snapshot: None,
            changes: BTreeMap::new(),
            metadata_generation: 0,
        })
    }

    async fn observe(&mut self) -> Result<(), AdapterError> {
        if self.snapshot.is_none() {
            self.snapshot = Some(
                self.repository
                    .snapshot(self.transport)
                    .await
                    .map_err(adapter_error)?,
            );
        }
        Ok(())
    }

    fn snapshot(&self) -> Result<&Snapshot, AdapterError> {
        self.snapshot.as_ref().ok_or(AdapterError::Storage)
    }

    fn content_path(&self, path: &str) -> Result<String, AdapterError> {
        if !valid_path(path) {
            return Err(AdapterError::PermissionDenied);
        }
        Ok(format!("{}{path}", self.content))
    }

    fn metadata_path(&self, path: &str) -> bool {
        valid_path(path)
            && path.starts_with(&self.metadata)
            && !path.starts_with(&self.excluded_metadata)
    }

    fn revision(&self, path: &str) -> Result<Option<&str>, AdapterError> {
        let snapshot = self.snapshot()?;
        if beneath(path, &snapshot.unavailable) {
            return Err(AdapterError::Unavailable);
        }
        Ok(match self.changes.get(path) {
            Some(file) => file.as_ref().map(|entry| entry.file.revision.as_str()),
            None => snapshot.files.get(path).map(|file| file.sha.as_str()),
        })
    }

    fn guard(&self, path: &str, expected: WriteGuard<'_>) -> Result<(), AdapterError> {
        let expected = match expected {
            WriteGuard::Missing => None,
            WriteGuard::Match(revision) => Some(revision),
        };
        if self.revision(path)? != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        // Reject directory substitutions or paths nested in a regular file.
        let prefix = format!("{path}/");
        let snapshot = self.snapshot()?;
        if snapshot
            .files
            .range(prefix.clone()..)
            .take_while(|(file, _)| file.starts_with(&prefix))
            .any(|(file, _)| !matches!(self.changes.get(file), Some(None)))
            || self
                .changes
                .range(prefix.clone()..)
                .take_while(|(file, _)| file.starts_with(&prefix))
                .any(|(_, file)| file.is_some())
            || snapshot
                .unavailable
                .range(prefix.clone()..)
                .next()
                .is_some_and(|file| file.starts_with(&prefix))
            || path.match_indices('/').any(|(index, _)| {
                self.revision(&path[..index])
                    .is_ok_and(|revision| revision.is_some())
            })
        {
            return Err(AdapterError::PreconditionFailed);
        }
        Ok(())
    }

    async fn prepare_move(
        &mut self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(String, String, StagedFile), AdapterError> {
        self.observe().await?;
        let from = self.content_path(from)?;
        let to = self.content_path(to)?;
        self.guard(&from, WriteGuard::Match(expected))?;
        self.guard(&to, WriteGuard::Missing)?;
        let file = self
            .read(&from)
            .await?
            .ok_or(AdapterError::PreconditionFailed)?;
        self.check_size(&to, &file.bytes)?;
        let reuse = self
            .changes
            .get(&from)
            .and_then(Option::as_ref)
            .is_none_or(|entry| entry.reuse);
        Ok((from, to, StagedFile { file, reuse }))
    }

    fn paths(&self) -> Result<BTreeSet<String>, AdapterError> {
        let mut paths: BTreeSet<_> = self.snapshot()?.files.keys().cloned().collect();
        for (path, file) in &self.changes {
            if file.is_some() {
                paths.insert(path.clone());
            } else {
                paths.remove(path);
            }
        }
        Ok(paths)
    }

    async fn read(&self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        let Some(revision) = self.revision(path)? else {
            return Ok(None);
        };
        if let Some(Some(file)) = self.changes.get(path) {
            return Ok(Some(file.file.clone()));
        }
        let bytes = self
            .repository
            .read_blob(self.transport, revision, self.repository.max_file_bytes)
            .await
            .map_err(adapter_error)?;
        if blob_id(&bytes) != revision {
            return Err(AdapterError::Storage);
        }
        Ok(Some(StoredFile {
            bytes,
            revision: revision.into(),
        }))
    }

    fn check_size(&self, path: &str, bytes: &[u8]) -> Result<(), AdapterError> {
        let size_bytes = bytes.len() as u64;
        if size_bytes > self.repository.max_file_bytes {
            return Err(AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes,
                max_bytes: self.repository.max_file_bytes,
            });
        }
        Ok(())
    }

    fn stage(&mut self, path: String, bytes: Vec<u8>) -> String {
        let revision = blob_id(&bytes);
        self.changes.insert(
            path,
            Some(StagedFile {
                file: StoredFile {
                    bytes,
                    revision: revision.clone(),
                },
                reuse: false,
            }),
        );
        revision
    }

    fn metadata_revision(&self) -> Result<String, AdapterError> {
        Ok(format!(
            "{}:{}",
            self.snapshot()?.commit,
            self.metadata_generation
        ))
    }

    fn log_path(&self, device: &str) -> Result<String, AdapterError> {
        if !component(device) {
            return Err(AdapterError::PermissionDenied);
        }
        Ok(format!("{}{device}.jsonl", self.tombstones))
    }

    async fn read_records(&self, path: &str) -> Result<Vec<Tombstone>, AdapterError> {
        let Some(file) = self.read(path).await? else {
            return Ok(Vec::new());
        };
        file.bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).map_err(|_| AdapterError::Storage))
            .collect()
    }

    fn stage_records(&mut self, path: String, records: &[Tombstone]) -> Result<(), AdapterError> {
        if records.is_empty() {
            self.changes.insert(path, None);
        } else {
            let mut bytes = Vec::new();
            for record in records {
                serde_json::to_writer(&mut bytes, record).map_err(|_| AdapterError::Storage)?;
                bytes.push(b'\n');
                self.check_size(&path, &bytes)?;
            }
            self.stage(path, bytes);
        }
        Ok(())
    }
}

impl<T: Transport + Sync> StorageAdapter for Batch<'_, T> {
    fn route_id(&self) -> Option<&str> {
        Some("github")
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            conditional_write: true,
            create_if_absent: true,
            complete_listing: true,
            batch_commit: true,
            atomic_removal: true,
            server_side_move: true,
            ..Capabilities::default()
        }
    }

    async fn commit_batch(&mut self) -> Result<String, AdapterError> {
        let snapshot = self.snapshot()?;
        let changes: Vec<_> = self
            .changes
            .iter()
            .filter_map(|(path, file)| {
                let expected = snapshot.files.get(path).map(|base| base.sha.as_str());
                match file {
                    Some(entry) if entry.reuse => Some(Change::Reuse {
                        path,
                        expected,
                        source_sha: &entry.file.revision,
                    }),
                    Some(entry) => Some(Change::Put {
                        path,
                        expected,
                        bytes: &entry.file.bytes,
                    }),
                    None => expected.map(|expected| Change::Remove { path, expected }),
                }
            })
            .collect();
        let checkpoint = self
            .repository
            .publish(self.transport, snapshot, &changes, &self.message)
            .await
            .map_err(adapter_error)?;
        self.discard_batch();
        Ok(checkpoint)
    }

    fn discard_batch(&mut self) {
        self.snapshot = None;
        self.changes.clear();
        self.metadata_generation = 0;
    }

    async fn list(&mut self) -> Result<Listing, AdapterError> {
        self.observe().await?;
        let mut files = Vec::new();
        for full in self.paths()? {
            if let Some(path) = full.strip_prefix(&self.content)
                && let Some(revision) = self.revision(&full)?
            {
                files.push(ListedFile {
                    path: path.into(),
                    revision: revision.into(),
                });
            }
        }
        let snapshot = self.snapshot()?;
        let root = self.content.trim_end_matches('/');
        if snapshot.unavailable.contains(root) || snapshot.files.contains_key(root) {
            return Ok(Listing {
                files: vec![],
                unavailable: vec![root.into()],
                complete: false,
                checkpoint: None,
            });
        }
        Ok(Listing {
            files,
            unavailable: snapshot
                .unavailable
                .iter()
                .filter_map(|path| path.strip_prefix(&self.content).map(str::to_owned))
                .collect(),
            complete: true,
            checkpoint: Some(snapshot.commit.clone()),
        })
    }

    async fn get(&mut self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.observe().await?;
        self.read(&self.content_path(path)?).await
    }

    async fn put(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        guard: WriteGuard<'_>,
    ) -> Result<String, AdapterError> {
        self.observe().await?;
        let full = self.content_path(path)?;
        self.check_size(path, &bytes)?;
        self.guard(&full, guard)?;
        Ok(self.stage(full, bytes))
    }

    async fn delete(&mut self, path: &str, expected: &str) -> Result<(), AdapterError> {
        self.observe().await?;
        let path = self.content_path(path)?;
        self.guard(&path, WriteGuard::Match(expected))?;
        self.changes.insert(path, None);
        Ok(())
    }

    async fn metadata(&mut self) -> Result<MetadataSnapshot, AdapterError> {
        self.observe().await?;
        let snapshot = self.snapshot()?;
        let root = self.metadata.trim_end_matches('/');
        if snapshot
            .unavailable
            .iter()
            .any(|path| path == root || self.metadata_path(path))
            || snapshot.files.contains_key(root)
        {
            return Err(AdapterError::Unavailable);
        }
        let mut files = BTreeMap::new();
        for path in self
            .paths()?
            .into_iter()
            .filter(|path| self.metadata_path(path))
        {
            let file = self.read(&path).await?.ok_or(AdapterError::Storage)?;
            files.insert(path, file.bytes);
        }
        Ok(MetadataSnapshot {
            files,
            revision: self.metadata_revision()?,
        })
    }

    async fn write_metadata(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        expected: &str,
    ) -> Result<(), AdapterError> {
        self.observe().await?;
        if !self.metadata_path(path) {
            return Err(AdapterError::PermissionDenied);
        }
        if self.metadata_revision()? != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        self.check_size(path, &bytes)?;
        let guard = self
            .revision(path)?
            .map_or(WriteGuard::Missing, WriteGuard::Match);
        self.guard(path, guard)?;
        self.metadata_generation = self
            .metadata_generation
            .checked_add(1)
            .ok_or(AdapterError::Storage)?;
        self.stage(path.into(), bytes);
        Ok(())
    }

    async fn tombstones(&mut self) -> Result<Vec<DeletionRecord>, AdapterError> {
        self.observe().await?;
        let snapshot = self.snapshot()?;
        if beneath(self.tombstones.trim_end_matches('/'), &snapshot.unavailable)
            || snapshot
                .unavailable
                .iter()
                .any(|path| path.starts_with(&self.tombstones))
        {
            return Err(AdapterError::Unavailable);
        }
        let mut records = Vec::new();
        for path in self.paths()? {
            if let Some(device) = path
                .strip_prefix(&self.tombstones)
                .and_then(|name| name.strip_suffix(".jsonl"))
                .filter(|name| component(name))
            {
                records.extend(
                    self.read_records(&path)
                        .await?
                        .into_iter()
                        .map(|entry| entry.into_record(device)),
                );
            }
        }
        Ok(records)
    }

    async fn delete_with_tombstone(
        &mut self,
        expected: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        self.observe().await?;
        let content_path = self.content_path(&record.path)?;
        self.guard(&content_path, WriteGuard::Match(expected))?;
        let log = self.log_path(&record.device_id)?;
        let mut records = self.read_records(&log).await?;
        if !records.iter().any(|entry| entry.matches(&record)) {
            let current = self
                .revision(&log)?
                .map_or(WriteGuard::Missing, WriteGuard::Match);
            self.guard(&log, current)?;
            records.push(Tombstone {
                path: record.path,
                content_hash: record.content_hash,
                deleted_at: record.deleted_at,
                extra: BTreeMap::new(),
            });
            self.stage_records(log, &records)?;
        }
        self.changes.insert(content_path, None);
        Ok(())
    }

    async fn forget_tombstone(&mut self, record: &DeletionRecord) -> Result<(), AdapterError> {
        self.observe().await?;
        let path = self.log_path(&record.device_id)?;
        let mut records = self.read_records(&path).await?;
        let previous = records.len();
        records.retain(|entry| !entry.matches(record));
        if previous != records.len() {
            self.stage_records(path, &records)?;
        }
        Ok(())
    }

    async fn stage_removal(&mut self, _: &str, _: &str, _: &str) -> Result<(), AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn staged_removal(&mut self, _: &str) -> Result<Option<StoredFile>, AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn publish_staged_removal(
        &mut self,
        _: &str,
        _: DeletionRecord,
    ) -> Result<(), AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn move_with_tombstone(
        &mut self,
        to: &str,
        expected: &str,
        record: DeletionRecord,
    ) -> Result<String, AdapterError> {
        let (_, to, file) = self.prepare_move(&record.path, to, expected).await?;
        self.delete_with_tombstone(expected, record).await?;
        let revision = file.file.revision.clone();
        self.changes.insert(to, Some(file));
        Ok(revision)
    }

    async fn move_file(
        &mut self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(), AdapterError> {
        let (from, to, file) = self.prepare_move(from, to, expected).await?;
        self.changes.insert(from, None);
        self.changes.insert(to, Some(file));
        Ok(())
    }
}

fn beneath(path: &str, blocked: &BTreeSet<String>) -> bool {
    blocked.contains(path)
        || path
            .match_indices('/')
            .any(|(index, _)| blocked.contains(&path[..index]))
}

pub(super) fn blob_id(bytes: &[u8]) -> String {
    let mut digest = Sha1::new();
    digest.update(format!("blob {}\0", bytes.len()).as_bytes());
    digest.update(bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut id = String::with_capacity(40);
    for byte in digest.finalize() {
        id.push(char::from(HEX[usize::from(byte >> 4)]));
        id.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    id
}

fn adapter_error(error: RepositoryError) -> AdapterError {
    match error {
        RepositoryError::StaleObservation => AdapterError::PreconditionFailed,
        RepositoryError::RepositoryNotWritablePrivate | RepositoryError::Http(403 | 404) => {
            AdapterError::PermissionDenied
        }
        RepositoryError::Http(401) => AdapterError::AuthExpired,
        RepositoryError::RateLimited {
            retry_after_seconds,
        } => AdapterError::RateLimited {
            retry_after_seconds,
        },
        RepositoryError::Http(429) => AdapterError::RateLimited {
            retry_after_seconds: None,
        },
        RepositoryError::Http(507) => AdapterError::QuotaExceeded,
        RepositoryError::Http(status) => AdapterError::ProviderError {
            http_status: Some(status),
        },
        RepositoryError::Transport(HttpError::Offline | HttpError::Connection) => {
            AdapterError::Offline
        }
        RepositoryError::Transport(HttpError::Timeout) => {
            AdapterError::ProviderError { http_status: None }
        }
        _ => AdapterError::Storage,
    }
}

#[derive(Deserialize, Serialize)]
struct Tombstone {
    path: String,
    content_hash: String,
    deleted_at: String,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}

impl Tombstone {
    fn matches(&self, record: &DeletionRecord) -> bool {
        self.path == record.path
            && self.content_hash == record.content_hash
            && self.deleted_at == record.deleted_at
    }

    fn into_record(self, device: &str) -> DeletionRecord {
        DeletionRecord {
            path: self.path,
            content_hash: self.content_hash,
            deleted_at: self.deleted_at,
            device_id: device.into(),
        }
    }
}
