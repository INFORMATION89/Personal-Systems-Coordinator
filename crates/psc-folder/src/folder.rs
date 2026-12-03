//! User-selected folder transport, backed by guarded filesystem operations.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use psc_adapter::{
    AdapterError, Capabilities, DeletionRecord, ListedFile, Listing, MetadataSnapshot,
    StorageAdapter, StoredFile, WriteGuard,
};
use rustix::fs::FileType;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::rooted::{Rooted, component, is_dataless, regular_and_local, revision};

const STAGING_DIRECTORY: &str = "staging";
const SCRATCH_DIRECTORY: &str = "incoming";
const REMOVED_DIRECTORY: &str = "removed";
const TOMBSTONES_DIRECTORY: &str = "tombstones";

/// Platform access for the selected workspace.
///
/// A coordinator may authorize mutations only if it covers every writer capable
/// of changing the relevant workspace paths through the durable operation. A
/// mutex shared by PSC alone does not establish this for an ordinary shared folder.
pub trait FolderPlatform: Send + Sync {
    /// Whether the platform can enforce the required exclusive coordination.
    fn coordinates_all_writers(&self) -> bool;

    /// Execute the operation with enforced coordination, or reject without running it.
    fn coordinated<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError>;

    /// Check platform-specific availability without opening the content.
    fn online_only(&self, _workspace_path: &str) -> bool {
        false
    }
}

/// Access that supports reading and no-overwrite creation only.
#[derive(Debug, Default, Clone, Copy)]
pub struct Uncoordinated;

impl FolderPlatform for Uncoordinated {
    fn coordinates_all_writers(&self) -> bool {
        false
    }

    fn coordinated<T>(
        &self,
        _operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }
}

/// Host-supplied scope and size bound for a folder route.
pub struct FolderConfig<'a> {
    /// Application registry identifier.
    pub app_id: &'a str,
    /// App-owned content directory inside the selected root.
    pub app_folder: &'a str,
    /// Reserved workspace metadata directory.
    pub metadata_folder: &'a str,
    /// Maximum bytes to read or write per file.
    pub max_file_size_bytes: u64,
}

/// Storage within an already-selected workspace directory.
pub struct FolderAdapter<P = Uncoordinated> {
    root: Rooted,
    platform: P,
    app_folder: String,
    metadata_folder: String,
    scratch: String,
    removed: String,
    tombstones: String,
    max_bytes: u64,
}

impl<P: FolderPlatform> FolderAdapter<P> {
    /// Open the chosen directory and scope operations to an app and its metadata.
    pub fn open(path: &Path, config: FolderConfig<'_>, platform: P) -> Result<Self, AdapterError> {
        if ![config.app_id, config.app_folder, config.metadata_folder]
            .into_iter()
            .all(component)
            || config
                .app_folder
                .eq_ignore_ascii_case(config.metadata_folder)
            || config.max_file_size_bytes == 0
        {
            return Err(AdapterError::PermissionDenied);
        }
        let staging = format!(
            "{}/{STAGING_DIRECTORY}/{}",
            config.metadata_folder, config.app_id
        );
        Ok(Self {
            root: Rooted::open(path)?,
            platform,
            app_folder: config.app_folder.into(),
            metadata_folder: config.metadata_folder.into(),
            scratch: format!("{staging}/{SCRATCH_DIRECTORY}"),
            removed: format!("{staging}/{REMOVED_DIRECTORY}"),
            tombstones: format!(
                "{}/{TOMBSTONES_DIRECTORY}/{}",
                config.metadata_folder, config.app_id
            ),
            max_bytes: config.max_file_size_bytes,
        })
    }

    /// Read workspace metadata for connection checks without authorizing mutations.
    ///
    /// This observation must never be used as a guarded write precondition.
    pub fn inspect_metadata(&self) -> Result<MetadataSnapshot, AdapterError> {
        self.metadata_view()
    }

    fn content_path(&self, path: &str) -> Result<String, AdapterError> {
        if !path.split('/').all(component) {
            return Err(AdapterError::PermissionDenied);
        }
        Ok(format!("{}/{path}", self.app_folder))
    }

    fn staged_path(&self, key: &str) -> String {
        format!("{}/{}", self.removed, hash_bytes(key.as_bytes()))
    }

    fn read_path(&self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        if self.online_only(path) {
            return Err(AdapterError::Unavailable);
        }
        self.root.read(path, self.max_bytes)
    }

    fn read_content(&self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        let full = self.content_path(path)?;
        self.read_path(&full).map_err(|error| match error {
            AdapterError::FileTooLarge {
                size_bytes,
                max_bytes,
                ..
            } => AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes,
                max_bytes,
            },
            other => other,
        })
    }

    fn online_only(&self, path: &str) -> bool {
        self.platform.online_only(path)
            || path
                .match_indices('/')
                .any(|(separator, _)| self.platform.online_only(&path[..separator]))
    }

    fn check_size(&self, path: &str, bytes: &[u8]) -> Result<(), AdapterError> {
        let size_bytes = bytes.len() as u64;
        if size_bytes > self.max_bytes {
            return Err(AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes,
                max_bytes: self.max_bytes,
            });
        }
        Ok(())
    }

    fn guarded<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        if !self.platform.coordinates_all_writers() {
            return Err(AdapterError::GuardUnavailable);
        }
        self.platform.coordinated(operation)
    }

    fn metadata_path_allowed(&self, path: &str) -> bool {
        path.strip_prefix(&self.metadata_folder)
            .and_then(|tail| tail.strip_prefix('/'))
            .is_some_and(|relative| {
                relative.split('/').all(component)
                    && !matches!(
                        relative.split('/').next(),
                        Some(STAGING_DIRECTORY | TOMBSTONES_DIRECTORY)
                    )
            })
    }

    fn metadata_view(&self) -> Result<MetadataSnapshot, AdapterError> {
        self.available_directory(&self.metadata_folder)?;
        let mut files = BTreeMap::new();
        let mut versions = BTreeMap::new();
        self.root.walk(&self.metadata_folder, |entry| {
            if !self.metadata_path_allowed(&entry.path) {
                return Ok(false);
            }
            if self.online_only(&entry.path) || is_dataless(&entry.stat) {
                return Err(AdapterError::Unavailable);
            }
            let kind = FileType::from_raw_mode(entry.stat.st_mode);
            if kind.is_dir() {
                return Ok(true);
            }
            if !kind.is_file() {
                return Err(AdapterError::PermissionDenied);
            }
            let file = self
                .read_path(&entry.path)?
                .ok_or(AdapterError::PreconditionFailed)?;
            versions.insert(entry.path.clone(), file.revision);
            files.insert(entry.path, file.bytes);
            Ok(false)
        })?;
        let mut digest = Sha256::new();
        for (path, bytes) in &files {
            let revision = versions.get(path).ok_or(AdapterError::Storage)?;
            for field in [path.as_bytes(), revision.as_bytes(), bytes] {
                digest.update((field.len() as u64).to_be_bytes());
                digest.update(field);
            }
        }
        Ok(MetadataSnapshot {
            files,
            revision: hex(digest),
        })
    }

    fn available_directory(&self, path: &str) -> Result<(), AdapterError> {
        if self.online_only(path)
            || self
                .root
                .lookup(path)?
                .is_some_and(|stat| is_dataless(&stat))
        {
            return Err(AdapterError::Unavailable);
        }
        Ok(())
    }

    fn tombstone_path(&self, device: &str) -> Result<String, AdapterError> {
        if !component(device) {
            return Err(AdapterError::PermissionDenied);
        }
        Ok(format!("{}/{device}.jsonl", self.tombstones))
    }

    fn read_records(&self, path: &str) -> Result<(Vec<Tombstone>, Option<String>), AdapterError> {
        let Some(file) = self.read_path(path)? else {
            return Ok((Vec::new(), None));
        };
        let records = file
            .bytes
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).map_err(|_| AdapterError::Storage))
            .collect::<Result<_, _>>()?;
        Ok((records, Some(file.revision)))
    }

    fn write_records(
        &self,
        path: &str,
        records: &[Tombstone],
        existing: bool,
    ) -> Result<(), AdapterError> {
        let mut bytes = Vec::new();
        for record in records {
            serde_json::to_writer(&mut bytes, record).map_err(|_| AdapterError::Storage)?;
            bytes.push(b'\n');
            self.check_size(path, &bytes)?;
        }
        self.root.publish(path, &self.scratch, &bytes, existing)?;
        Ok(())
    }
}

impl<P: FolderPlatform> StorageAdapter for FolderAdapter<P> {
    fn route_id(&self) -> Option<&str> {
        Some("folder")
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            conditional_write: self.platform.coordinates_all_writers(),
            create_if_absent: true,
            complete_listing: true,
            server_side_move: self.platform.coordinates_all_writers(),
            ..Capabilities::default()
        }
    }

    async fn list(&mut self) -> Result<Listing, AdapterError> {
        if let Err(error) = self.available_directory(&self.app_folder) {
            if error == AdapterError::Unavailable {
                return Ok(Listing {
                    files: Vec::new(),
                    unavailable: vec![self.app_folder.clone()],
                    complete: false,
                    checkpoint: None,
                });
            }
            return Err(error);
        }
        let mut files = Vec::new();
        let mut unavailable = Vec::new();
        let prefix = format!("{}/", self.app_folder);
        self.root.walk(&self.app_folder, |entry| {
            let path = entry
                .path
                .strip_prefix(&prefix)
                .ok_or(AdapterError::Storage)?;
            let kind = FileType::from_raw_mode(entry.stat.st_mode);
            if self.online_only(&entry.path) || is_dataless(&entry.stat) {
                unavailable.push(path.into());
                return Ok(false);
            }
            if kind.is_dir() {
                return Ok(true);
            }
            if kind.is_file() {
                files.push(ListedFile {
                    path: path.into(),
                    revision: revision(&entry.stat),
                });
            } else {
                unavailable.push(path.into());
            }
            Ok(false)
        })?;
        files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        unavailable.sort_unstable();
        Ok(Listing {
            files,
            unavailable,
            complete: true,
            checkpoint: None,
        })
    }

    async fn get(&mut self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.read_content(path)
    }

    async fn put(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        guard: WriteGuard<'_>,
    ) -> Result<String, AdapterError> {
        let full = self.content_path(path)?;
        self.check_size(path, &bytes)?;
        if self.online_only(&full) {
            return Err(AdapterError::Unavailable);
        }
        match guard {
            WriteGuard::Missing if self.platform.coordinates_all_writers() => {
                self.guarded(|| self.root.publish(&full, &self.scratch, &bytes, false))
            }
            WriteGuard::Missing => self.root.publish(&full, &self.scratch, &bytes, false),
            WriteGuard::Match(expected) => self.guarded(|| {
                if self.online_only(&full) {
                    return Err(AdapterError::Unavailable);
                }
                let observed = self
                    .root
                    .lookup(&full)?
                    .ok_or(AdapterError::PreconditionFailed)?;
                regular_and_local(&observed)?;
                if revision(&observed) != expected {
                    return Err(AdapterError::PreconditionFailed);
                }
                self.root.publish(&full, &self.scratch, &bytes, true)
            }),
        }
    }

    async fn delete(&mut self, _path: &str, _expected: &str) -> Result<(), AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn metadata(&mut self) -> Result<MetadataSnapshot, AdapterError> {
        self.guarded(|| self.metadata_view())
    }

    async fn write_metadata(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        expected_revision: &str,
    ) -> Result<(), AdapterError> {
        if !self.metadata_path_allowed(path) {
            return Err(AdapterError::PermissionDenied);
        }
        self.check_size(path, &bytes)?;
        self.guarded(|| {
            let snapshot = self.metadata_view()?;
            if snapshot.revision != expected_revision {
                return Err(AdapterError::PreconditionFailed);
            }
            self.root.publish(
                path,
                &self.scratch,
                &bytes,
                snapshot.files.contains_key(path),
            )?;
            Ok(())
        })
    }

    async fn tombstones(&mut self) -> Result<Vec<DeletionRecord>, AdapterError> {
        let mut tombstones = Vec::new();
        self.available_directory(&self.tombstones)?;
        self.root.walk(&self.tombstones, |entry| {
            let Some(name) = entry
                .path
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".jsonl"))
            else {
                return Ok(false);
            };
            let (entries, _) = self.read_records(&entry.path)?;
            tombstones.extend(entries.into_iter().map(|entry| entry.record(name)));
            Ok(false)
        })?;
        Ok(tombstones)
    }

    async fn delete_with_tombstone(
        &mut self,
        _: &str,
        _: DeletionRecord,
    ) -> Result<(), AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn stage_removal(
        &mut self,
        path: &str,
        expected_revision: &str,
        staging_key: &str,
    ) -> Result<(), AdapterError> {
        let full = self.content_path(path)?;
        self.guarded(|| {
            if self.online_only(&full) {
                return Err(AdapterError::Unavailable);
            }
            self.root
                .move_guarded(&full, &self.staged_path(staging_key), expected_revision)
        })
    }

    async fn staged_removal(
        &mut self,
        staging_key: &str,
    ) -> Result<Option<StoredFile>, AdapterError> {
        self.read_path(&self.staged_path(staging_key))
    }

    async fn publish_staged_removal(
        &mut self,
        staging_key: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        let full = self.content_path(&record.path)?;
        let path = self.tombstone_path(&record.device_id)?;
        self.guarded(|| {
            if self.root.lookup(&full)?.is_some()
                || self
                    .read_path(&self.staged_path(staging_key))?
                    .is_none_or(|file| {
                        format!("sha256:{}", hash_bytes(&file.bytes)) != record.content_hash
                    })
            {
                return Err(AdapterError::PreconditionFailed);
            }
            let (mut entries, revision) = self.read_records(&path)?;
            if entries.iter().any(|entry| entry.matches(&record)) {
                return Ok(());
            }
            entries.push(Tombstone {
                path: record.path,
                content_hash: record.content_hash,
                deleted_at: record.deleted_at,
                extra: BTreeMap::new(),
            });
            self.write_records(&path, &entries, revision.is_some())
        })
    }

    async fn forget_tombstone(&mut self, record: &DeletionRecord) -> Result<(), AdapterError> {
        let path = self.tombstone_path(&record.device_id)?;
        self.guarded(|| {
            let (mut entries, revision) = self.read_records(&path)?;
            let before = entries.len();
            entries.retain(|entry| !entry.matches(record));
            if entries.len() == before {
                return Ok(());
            }
            if entries.is_empty() {
                self.root
                    .remove_guarded(&path, &revision.ok_or(AdapterError::Storage)?)
            } else {
                self.write_records(&path, &entries, true)
            }
        })
    }

    async fn move_with_tombstone(
        &mut self,
        _: &str,
        _: &str,
        _: DeletionRecord,
    ) -> Result<String, AdapterError> {
        Err(AdapterError::GuardUnavailable)
    }

    async fn move_file(
        &mut self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(), AdapterError> {
        let from = self.content_path(from)?;
        let to = self.content_path(to)?;
        self.guarded(|| {
            if self.online_only(&from) {
                return Err(AdapterError::Unavailable);
            }
            self.root.move_guarded(&from, &to, expected)
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Tombstone {
    path: String,
    content_hash: String,
    deleted_at: String,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Tombstone {
    fn matches(&self, record: &DeletionRecord) -> bool {
        self.path == record.path
            && self.content_hash == record.content_hash
            && self.deleted_at == record.deleted_at
    }

    fn record(self, device: &str) -> DeletionRecord {
        DeletionRecord {
            path: self.path,
            content_hash: self.content_hash,
            deleted_at: self.deleted_at,
            device_id: device.into(),
        }
    }
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    hex(digest)
}

fn hex(digest: Sha256) -> String {
    let mut value = String::new();
    for byte in digest.finalize().as_slice() {
        let _ = write!(value, "{byte:02x}");
    }
    value
}
