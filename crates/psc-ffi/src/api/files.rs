use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use psc_adapter::{AdapterError, DeletionRecord, WriteGuard};
use psc_core::{
    config::Settings,
    scanner::{ScanResult, index_local_path, scan_local},
    sync::{LocalFiles, SyncError, content_hash},
};
use psc_folder::{DeviceFolder, FolderPlatform, RemovalRecord};
use psc_state::IndexEntry;

use super::PscError;

/// Host coordination spanning all writers of the chosen directories.
#[uniffi::export(callback_interface)]
pub trait FileCoordinator: Send + Sync {
    /// Acquire exclusive access covering every writer of each directory, or refuse the operation.
    ///
    /// The opaque lease must stay in force until released, including across worker thread changes.
    /// A process-local mutex is suitable only when all writers participate in that mutex.
    fn acquire(&self, directories: Vec<String>) -> Option<String>;

    /// Release an acquired lease. The host should clean up abandoned leases on process exit.
    fn release(&self, lease: String);

    /// Honor the host's explicit request to remove this app's local files.
    ///
    /// Leave the directory itself in place. Delete only files owned by the app using its usual
    /// retention policy. Return false if the request could not be completed.
    fn remove_app_files(&self, lease: String, directory: String) -> bool;
}

pub(super) struct Lease<'a> {
    coordinator: &'a dyn FileCoordinator,
    token: Option<String>,
}

impl<'a> Lease<'a> {
    pub(super) fn acquire(
        coordinator: &'a dyn FileCoordinator,
        paths: &[&Path],
    ) -> Result<Self, PscError> {
        let mut directories = paths
            .iter()
            .map(|path| {
                path.to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| PscError::invalid("folder_path"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        directories.sort_unstable();
        directories.dedup();
        let token = coordinator
            .acquire(directories)
            .ok_or(PscError::GuardUnavailable)?;
        Ok(Self {
            coordinator,
            token: Some(token),
        })
    }

    pub(super) fn remove_app_files(&self, directory: &Path) -> Result<(), PscError> {
        let path = directory
            .to_str()
            .ok_or_else(|| PscError::invalid("local_folder"))?;
        let token = self.token.clone().ok_or(PscError::GuardUnavailable)?;
        if !self.coordinator.remove_app_files(token, path.into()) {
            return Err(PscError::LocalCleanupFailed);
        }
        Ok(())
    }

    pub(super) fn platform(&self) -> impl FolderPlatform + '_ {
        Coordinated(self)
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token.take() {
            self.coordinator.release(token);
        }
    }
}

struct Coordinated<'a>(&'a Lease<'a>);

impl FolderPlatform for Coordinated<'_> {
    fn coordinates_all_writers(&self) -> bool {
        self.0.token.is_some()
    }

    fn coordinated<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        if !self.coordinates_all_writers() {
            return Err(AdapterError::GuardUnavailable);
        }
        operation()
    }
}

pub(super) struct Local<P> {
    pub root: PathBuf,
    pub disk: DeviceFolder<P>,
    pub settings: Settings,
}

impl<P: FolderPlatform> LocalFiles for Local<P> {
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError> {
        Ok(scan_local(&self.root, previous, settings)?)
    }

    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(self.disk.read(path)?.map(|file| file.bytes))
    }

    fn install(
        &mut self,
        path: &str,
        expected_hash: Option<&str>,
        bytes: &[u8],
        incoming_hash: &str,
    ) -> Result<IndexEntry, SyncError> {
        if content_hash(bytes) != incoming_hash {
            return Err(SyncError::ContentMismatch);
        }
        let prior = self.disk.read(path)?;
        if prior
            .as_ref()
            .map(|file| content_hash(&file.bytes))
            .as_deref()
            != expected_hash
        {
            return Err(SyncError::LocalChanged);
        }
        let guard = prior.as_ref().map_or(WriteGuard::Missing, |file| {
            WriteGuard::Match(&file.revision)
        });
        self.disk.install(path, bytes, guard)?;
        Ok(index_local_path(&self.root, path, &self.settings)?)
    }

    fn stage_removal(&mut self, path: &str, expected: &str, key: &str) -> Result<(), SyncError> {
        let file = self.disk.read(path)?.ok_or(SyncError::LocalChanged)?;
        if content_hash(&file.bytes) != expected {
            return Err(SyncError::LocalChanged);
        }
        Ok(self.disk.stage_removal(path, &file.revision, key)?)
    }

    fn record_removal(
        &mut self,
        key: &str,
        path: &str,
        content_hash: &str,
        record: &DeletionRecord,
    ) -> Result<(), SyncError> {
        Ok(self.disk.record_removal(
            key,
            &RemovalRecord {
                path: path.into(),
                device_id: record.device_id.clone(),
                removed_at: record.deleted_at.clone(),
                content_hash: content_hash.into(),
            },
        )?)
    }

    fn staged_removal(&mut self, key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(self.disk.staged_removal(key)?.map(|file| file.bytes))
    }
}
