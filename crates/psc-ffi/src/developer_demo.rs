//! Standalone sync sample that owns all access to disposable folders.

use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use psc_adapter::{AdapterError, Change, RemovalChange, StorageAdapter, WriteGuard};
use psc_core::config::Settings;
use psc_core::scanner::{ScanResult, scan_local};
use psc_core::sync::{
    CancellationToken, ConflictContext, LocalFiles, SyncError, SyncOptions, SyncReport, SyncStatus,
    content_hash,
};
use psc_core::workspace::{AppProfile, open_workspace};
use psc_folder::{FolderAdapter, FolderConfig, FolderPlatform};
use psc_state::{IndexEntry, Scope, StateInspection, StateStore};
use time::{OffsetDateTime, SignedDuration};

const APP_ID: &str = "psc-demo";
const APP_NAME: &str = "Demo";
const WORKSPACE_ID: &str = "e0d2578f-66e2-41a3-8684-397db07164b6";
const NOTE: &str = "note.md";
const STATE_FILE: &str = "state.sqlite";
const FIRST_ID: &str = "92c39f48-c7ba-44f6-b2a6-bfdb7f37b6c7";
const SECOND_ID: &str = "156897ff-661c-45de-a3a8-8e68fc590c2e";

/// Counts of confirmed transfers in both directions.
pub struct DemoResult {
    /// Original upload from the first device.
    pub initial_uploads: u64,
    /// Original download to the second device.
    pub initial_downloads: u64,
    /// Download of the second device's edit to the first.
    pub returned_edits: u64,
    /// Divergent edits that were preserved on both devices.
    pub preserved_conflicts: usize,
}

// Private to the sample. All edits and synchronizations run serially in one
// process against fresh roots that are never accepted from the command line.
struct SampleWriters;

impl FolderPlatform for SampleWriters {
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

fn folder(path: &Path, settings: &Settings) -> Result<FolderAdapter<SampleWriters>, SyncError> {
    Ok(FolderAdapter::open(
        path,
        FolderConfig {
            app_id: APP_ID,
            app_folder: APP_NAME,
            metadata_folder: &settings.psc_metadata_dir_name,
            max_file_size_bytes: settings.max_file_size_bytes,
        },
        SampleWriters,
    )?)
}

struct SampleFiles {
    content: PathBuf,
    disk: FolderAdapter<SampleWriters>,
    settings: Settings,
}

impl LocalFiles for SampleFiles {
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError> {
        Ok(scan_local(&self.content, previous, settings)?)
    }

    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(ready(self.disk.get(path))??.map(|file| file.bytes))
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
        let prior = ready(self.disk.get(path))??;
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
        ready(self.disk.apply(Change::put(path, bytes.to_vec(), guard)))??;
        scan_local(&self.content, &BTreeMap::new(), &self.settings)?
            .index
            .remove(path)
            .ok_or(SyncError::LocalChanged)
    }

    fn stage_removal(&mut self, path: &str, hash: &str, key: &str) -> Result<(), SyncError> {
        let file = ready(self.disk.get(path))??.ok_or(SyncError::LocalChanged)?;
        if content_hash(&file.bytes) != hash {
            return Err(SyncError::LocalChanged);
        }
        ready(self.disk.apply(Change::Remove(RemovalChange::Stage {
            path,
            expected: &file.revision,
            key,
        })))??;
        Ok(())
    }

    fn staged_removal(&mut self, key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(ready(self.disk.staged_removal(key))??.map(|file| file.bytes))
    }
}

struct Device {
    files: SampleFiles,
    state: StateStore,
    status: SyncStatus,
    label: &'static str,
}

impl Device {
    fn open(
        root: &Path,
        workspace_id: &str,
        device_id: &str,
        label: &'static str,
        settings: &Settings,
    ) -> io::Result<Self> {
        let content = root.join(APP_NAME);
        fs::create_dir_all(&content)?;
        let mut state = StateStore::open(
            &root.join(STATE_FILE),
            Scope {
                workspace_id,
                app_id: APP_ID,
            },
            device_id,
        )
        .map_err(checked_error)?;
        state
            .try_sync()
            .and_then(|mut session| session.bind_route("folder"))
            .map_err(checked_error)?;
        Ok(Self {
            files: SampleFiles {
                content,
                disk: folder(root, settings).map_err(sync_error)?,
                settings: settings.clone(),
            },
            state,
            status: SyncStatus::default(),
            label,
        })
    }

    fn sync(
        &mut self,
        remote: &mut FolderAdapter<SampleWriters>,
        settings: &Settings,
        now: OffsetDateTime,
    ) -> io::Result<&SyncReport> {
        let profile = AppProfile {
            display_name: APP_NAME,
            folder: APP_NAME,
            app_format: NonZeroU32::MIN,
            app_version: env!("CARGO_PKG_VERSION"),
            platform: std::env::consts::OS,
        };
        let cancel = CancellationToken::default();
        ready(self.status.sync_now(
            &mut self.state,
            &mut self.files,
            remote,
            settings,
            SyncOptions {
                device: ConflictContext {
                    device_label: self.label,
                    now,
                },
                app: &profile,
                cancel: &cancel,
                budget: None,
            },
            |_| {},
        ))
        .and_then(|result| result)
        .map_err(sync_error)
    }
}

fn ready<T>(future: impl Future<Output = T>) -> Result<T, SyncError> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(AdapterError::Storage.into()),
    }
}

fn checked_error(error: impl std::fmt::Debug) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

fn sync_error(error: SyncError) -> io::Error {
    checked_error(psc_core::error::PscError::from(&error))
}

/// Sync a sample Markdown note in both directions and verify conflict preservation.
pub fn run() -> io::Result<DemoResult> {
    let workspace_root = tempfile::tempdir()?;
    let first_root = tempfile::tempdir()?;
    let second_root = tempfile::tempdir()?;
    let settings = Settings::default();
    let start = OffsetDateTime::now_utc();
    let mut remote = folder(workspace_root.path(), &settings).map_err(sync_error)?;
    let workspace = ready(open_workspace(
        &mut remote,
        &settings,
        WORKSPACE_ID,
        APP_ID,
        start,
    ))
    .and_then(|result| result)
    .map_err(sync_error)?;
    let mut first = Device::open(
        first_root.path(),
        &workspace.workspace_id,
        FIRST_ID,
        "First",
        &settings,
    )?;
    let mut second = Device::open(
        second_root.path(),
        &workspace.workspace_id,
        SECOND_ID,
        "Second",
        &settings,
    )?;
    let initial = b"# Standalone PSC sample\n";
    let edited = b"# Standalone PSC sample\nEdited on the second device.\n";
    let first_note = first.files.content.join(NOTE);
    let second_note = second.files.content.join(NOTE);
    fs::write(&first_note, initial)?;
    let initial_uploads = first.sync(&mut remote, &settings, start)?.uploaded;
    let initial_downloads = second.sync(&mut remote, &settings, start)?.downloaded;
    if fs::read(&second_note)? != initial {
        return Err(io::Error::other("initial files did not converge"));
    }

    let next = start + SignedDuration::seconds(1);
    fs::write(&second_note, edited)?;
    second.sync(&mut remote, &settings, next)?;
    let returned_edits = first.sync(&mut remote, &settings, next)?.downloaded;
    if fs::read(&first_note)? != edited {
        return Err(io::Error::other("the return edit did not converge"));
    }
    let latest = next + SignedDuration::seconds(1);
    let first_edit = b"# Edited independently on the first device\n";
    let second_edit = b"# Edited independently on the second device\n";
    fs::write(&first_note, first_edit)?;
    fs::write(&second_note, second_edit)?;
    second.sync(&mut remote, &settings, latest)?;
    first.sync(&mut remote, &settings, latest)?;
    second.sync(&mut remote, &settings, latest)?;

    // Confirm the conflict survives closing and reopening the device's state.
    drop(first);
    let conflicts = StateInspection::open(&first_root.path().join(STATE_FILE))
        .and_then(|mut database| database.conflicts())
        .map_err(checked_error)?;
    let [conflict] = conflicts.as_slice() else {
        return Err(io::Error::other("expected one persisted conflict"));
    };
    for root in [first_root.path().join(APP_NAME), second.files.content] {
        if fs::read(root.join(NOTE))? != second_edit
            || fs::read(root.join(&conflict.copy_path))? != first_edit
        {
            return Err(io::Error::other("the conflict did not preserve both edits"));
        }
    }
    Ok(DemoResult {
        initial_uploads,
        initial_downloads,
        returned_edits,
        preserved_conflicts: conflicts.len(),
    })
}
