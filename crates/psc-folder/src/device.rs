//! Descriptor-relative operations for device-local app content.

use std::path::Path;

use psc_adapter::{AdapterError, StoredFile, WriteGuard};

use crate::rooted::{Rooted, component, regular_and_local, revision};
use crate::{FolderPlatform, folder::hash_bytes};

const STAGING: &str = "local-recovery";
const SCRATCH: &str = "scratch";
const REMOVED: &str = "removed";

/// Device-local files and a separate private directory for durable recovery.
pub struct DeviceFolder<P> {
    root: Rooted,
    staging: Rooted,
    platform: P,
    scratch: String,
    removed: String,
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

    fn staged_path(&self, key: &str) -> String {
        format!("{}/{}", self.removed, hash_bytes(key.as_bytes()))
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

    fn io_error(error: AdapterError) -> std::io::Error {
        std::io::Error::other(format!("{error:?}"))
    }
}
