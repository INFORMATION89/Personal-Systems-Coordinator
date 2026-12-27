//! Descriptor-relative operations for device-local app content.

use std::path::Path;

use psc_adapter::{AdapterError, StoredFile, WriteGuard};
use serde::{Deserialize, Serialize};

use crate::rooted::{Rooted, component, regular_and_local, revision};
use crate::{FolderPlatform, folder::hash_bytes};

const STAGING: &str = "local-recovery";
const SCRATCH: &str = "scratch";
const REMOVED: &str = "removed";
const RECORDS: &str = "removed-records";
/// A record holds a path, a device ID, a time and a hash.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// What was removed, saved beside the recovery copy of its bytes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RemovalRecord {
    /// App-relative path the file had.
    pub path: String,
    /// Device that removed it.
    pub device_id: String,
    /// UTC removal time in RFC 3339 format.
    pub removed_at: String,
    /// Hash of the removed bytes, as the caller formats it.
    pub content_hash: String,
}

/// Device-local files and a separate private directory for durable recovery.
pub struct DeviceFolder<P> {
    root: Rooted,
    staging: Rooted,
    platform: P,
    scratch: String,
    removed: String,
    records: String,
    limit: u64,
}

impl<P: FolderPlatform> DeviceFolder<P> {
    /// Open the two directories on the same volume so writes and removals can use atomic moves.
    pub fn open(
        content: &Path,
        staging: &Path,
        app: &str,
        limit: u64,
        platform: P,
    ) -> Result<Self, AdapterError> {
        if !component(app) || limit == 0 {
            return Err(AdapterError::PermissionDenied);
        }
        let root = Rooted::open(content)?;
        let staging = Rooted::open(staging)?;
        if !root.same_device(&staging)? {
            return Err(AdapterError::GuardUnavailable);
        }
        Ok(Self {
            root,
            staging,
            platform,
            limit,
            scratch: format!("{STAGING}/{app}/{SCRATCH}"),
            removed: format!("{STAGING}/{app}/{REMOVED}"),
            records: format!("{STAGING}/{app}/{RECORDS}"),
        })
    }

    /// Read an app-relative file without following symlinks.
    pub fn read(&self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.root.read(path, self.limit)
    }

    /// Install bytes under the host's write coordination and the observed revision guard.
    pub fn install(
        &self,
        path: &str,
        bytes: &[u8],
        guard: WriteGuard<'_>,
    ) -> Result<(), AdapterError> {
        let size_bytes = bytes.len() as u64;
        if size_bytes > self.limit {
            return Err(AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes,
                max_bytes: self.limit,
            });
        }
        self.guarded(|| {
            let replacing = if let WriteGuard::Match(expected) = guard {
                let stat = self
                    .root
                    .lookup(path)?
                    .ok_or(AdapterError::PreconditionFailed)?;
                regular_and_local(&stat)?;
                if revision(&stat) != expected {
                    return Err(AdapterError::PreconditionFailed);
                }
                true
            } else {
                false
            };
            self.root
                .publish_from(&self.staging, path, &self.scratch, bytes, replacing)?;
            Ok(())
        })
    }

    /// Move the observed local file to a private recovery location without overwriting it.
    pub fn stage_removal(&self, path: &str, revision: &str, key: &str) -> Result<(), AdapterError> {
        self.guarded(|| {
            self.root
                .move_guarded_to(&self.staging, path, &self.staged_path(key), revision)
        })
    }

    /// Read a file already moved into durable recovery.
    pub fn staged_removal(&self, key: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.staging.read(&self.staged_path(key), self.limit)
    }

    /// Save what a removal under `key` is about to take away.
    ///
    /// Write this before the file moves, so a removed file is never left unlisted.
    pub fn record_removal(&self, key: &str, record: &RemovalRecord) -> Result<(), AdapterError> {
        let bytes = serde_json::to_vec(record).map_err(|_| AdapterError::Storage)?;
        let path = self.record_path(&hash_bytes(key.as_bytes()));
        self.guarded(|| {
            self.staging
                .publish(&path, &self.scratch, &bytes, true)
                .map(drop)
        })
    }

    /// Every readable removal record with its ID. A damaged record is skipped.
    ///
    /// A record can exist without its recovery copy; check [`Self::removed_copy`].
    pub fn removal_records(&self) -> Result<Vec<(String, RemovalRecord)>, AdapterError> {
        let mut ids = Vec::new();
        self.staging.walk(&self.records, |entry| {
            if let Some((_, name)) = entry.path.rsplit_once('/') {
                ids.push(name.to_owned());
            }
            Ok(false)
        })?;
        let mut records = Vec::new();
        for id in ids {
            let file = match self.staging.read(&self.record_path(&id), MAX_RECORD_BYTES) {
                Ok(file) => file,
                Err(AdapterError::FileTooLarge { .. } | AdapterError::PermissionDenied) => continue,
                Err(error) => return Err(error),
            };
            if let Some(record) = file.and_then(|file| serde_json::from_slice(&file.bytes).ok()) {
                records.push((id, record));
            }
        }
        Ok(records)
    }

    /// The kept bytes for an ID returned by [`Self::removal_records`].
    ///
    /// Any other ID finds nothing: the caller's text never becomes a path.
    pub fn removed_copy(&self, id: &str) -> Result<Option<StoredFile>, AdapterError> {
        if !self.has_record(id)? {
            return Ok(None);
        }
        self.listed_copy(id)
    }

    /// The kept bytes for an ID that [`Self::removal_records`] just returned,
    /// without reading every record again.
    pub fn listed_copy(&self, id: &str) -> Result<Option<StoredFile>, AdapterError> {
        // An ID is a hash. Anything else must not become a path.
        if !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok(None);
        }
        self.staging.read(&self.copy_path(id), u64::MAX)
    }

    /// Delete the record and the kept bytes. An unknown ID changes nothing.
    pub fn forget_removal(&self, id: &str) -> Result<(), AdapterError> {
        if !self.has_record(id)? {
            return Ok(());
        }
        self.guarded(|| {
            // The bytes go first, because bytes left without a record stay forever.
            // A stop between the two leaves a small record that is not listed, so
            // the app cannot see it to retry. It is harmless.
            self.discard(&self.copy_path(id))?;
            self.discard(&self.record_path(id))
        })
    }

    fn discard(&self, path: &str) -> Result<(), AdapterError> {
        if let Some(file) = self.staging.read(path, u64::MAX)? {
            self.staging.remove_guarded(path, &file.revision)?;
        }
        Ok(())
    }

    /// The ID a removal staged under `key` is listed as.
    pub fn removal_id(key: &str) -> String {
        hash_bytes(key.as_bytes())
    }

    fn has_record(&self, id: &str) -> Result<bool, AdapterError> {
        Ok(self.removal_records()?.iter().any(|(known, _)| known == id))
    }

    fn record_path(&self, id: &str) -> String {
        format!("{}/{id}", self.records)
    }

    fn copy_path(&self, id: &str) -> String {
        format!("{}/{id}", self.removed)
    }

    fn staged_path(&self, key: &str) -> String {
        self.copy_path(&hash_bytes(key.as_bytes()))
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
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FixtureWriters;

    impl FolderPlatform for FixtureWriters {
        fn coordinates_all_writers(&self) -> bool {
            true
        }

        fn coordinated<T>(
            &self,
            operation: impl FnOnce() -> Result<T, AdapterError>,
        ) -> Result<T, AdapterError> {
            operation()
        }
    }

    #[test]
    fn durable_recovery_uses_its_own_root_and_never_overwrites_an_existing_copy()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("content");
        let recovery = root.path().join("recovery");
        std::fs::create_dir(&source)?;
        std::fs::create_dir(&recovery)?;
        let files = DeviceFolder::open(&source, &recovery, "sample", 1024, FixtureWriters)
            .map_err(io_error)?;
        files
            .install("nested/note.md", b"original", WriteGuard::Missing)
            .map_err(io_error)?;
        let note = files
            .read("nested/note.md")
            .map_err(io_error)?
            .ok_or_else(|| std::io::Error::other("missing test note"))?;

        files
            .stage_removal("nested/note.md", &note.revision, "first")
            .map_err(io_error)?;
        assert!(files.read("nested/note.md").map_err(io_error)?.is_none());
        let old = files
            .staged_removal("first")
            .map_err(io_error)?
            .ok_or_else(|| std::io::Error::other("missing recovery copy"))?;
        assert_eq!(old.bytes, b"original");

        files
            .install("nested/note.md", b"replacement", WriteGuard::Missing)
            .map_err(io_error)?;
        let new = files
            .read("nested/note.md")
            .map_err(io_error)?
            .ok_or_else(|| std::io::Error::other("missing replacement"))?;
        assert!(
            files
                .stage_removal("nested/note.md", &new.revision, "first")
                .is_err()
        );
        assert_eq!(
            files
                .read("nested/note.md")
                .map_err(io_error)?
                .map(|file| file.bytes),
            Some(b"replacement".to_vec())
        );
        assert_eq!(
            files
                .staged_removal("first")
                .map_err(io_error)?
                .map(|file| file.bytes),
            Some(b"original".to_vec())
        );
        let pending = source.join(STAGING);
        assert!(!pending.exists());
        Ok(())
    }

    #[test]
    fn a_note_that_cannot_be_forgotten_keeps_its_record() -> Result<(), Box<dyn std::error::Error>>
    {
        let scratch = tempfile::tempdir()?;
        let (content, data) = (scratch.path().join("content"), scratch.path().join("data"));
        std::fs::create_dir(&content)?;
        std::fs::create_dir(&data)?;
        let folder =
            DeviceFolder::open(&content, &data, "app", 1_000, FixtureWriters).map_err(io_error)?;
        folder
            .record_removal(
                "key",
                &RemovalRecord {
                    path: "note.md".into(),
                    device_id: "device".into(),
                    removed_at: "2026-01-01T00:00:00Z".into(),
                    content_hash: "hash".into(),
                },
            )
            .map_err(io_error)?;
        let id = DeviceFolder::<FixtureWriters>::removal_id("key");
        // A folder where the bytes should be cannot be deleted as a file.
        std::fs::create_dir_all(data.join(folder.copy_path(&id)))?;

        assert!(folder.forget_removal(&id).is_err());

        assert_eq!(folder.removal_records().map_err(io_error)?.len(), 1);
        Ok(())
    }

    fn io_error(error: AdapterError) -> std::io::Error {
        std::io::Error::other(format!("{error:?}"))
    }
}
