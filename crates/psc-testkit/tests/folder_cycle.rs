//! Exercise the engine and its scanner against isolated real folders.

#![cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use psc_adapter::{
    AdapterError, Applied, Capabilities, Change, DeletionRecord, Listing, MetadataSnapshot,
    StorageAdapter, StoredFile, WriteGuard,
};
use psc_core::config::Settings;
use psc_core::scanner::{ScanResult, scan_local};
use psc_core::sync::{
    CancellationToken, ConflictContext, LocalFiles, SyncError, SyncOptions, SyncReport, SyncStatus,
    content_hash,
};
use psc_core::workspace::{AppProfile, open_workspace};
use psc_folder::{FolderAdapter, FolderConfig, FolderPlatform};
use psc_state::{DeletionStage, IndexEntry, PendingFileOperation, Progress, Scope, StateStore};
use time::{OffsetDateTime, SignedDuration, format_description::well_known::Rfc3339};

const WORKSPACE: &str = "04e1d088-aa61-4f06-aa69-ff36909f2925";
const MAC: &str = "cfe12d45-9a02-430a-8b1c-92a8c167bb01";
const PHONE: &str = "cfe12d45-9a02-430a-8b1c-92a8c167bb02";
const APP_ID: &str = "commonplace";
const APP: &str = "Commonplace";
const NOTE: &str = "notes/a.md";

#[derive(Clone, Default)]
struct IsolatedWriters {
    lock: Arc<Mutex<()>>,
    offline: Option<&'static str>,
}

impl FolderPlatform for IsolatedWriters {
    fn coordinates_all_writers(&self) -> bool {
        true
    }

    fn coordinated<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| AdapterError::GuardUnavailable)?;
        operation()
    }

    fn online_only(&self, path: &str) -> bool {
        self.offline == Some(path)
    }
}

fn config(settings: &Settings) -> FolderConfig<'_> {
    FolderConfig {
        app_id: APP_ID,
        app_folder: APP,
        metadata_folder: &settings.psc_metadata_dir_name,
        max_file_size_bytes: settings.max_file_size_bytes,
    }
}

fn immediate<T>(future: impl Future<Output = T>) -> Result<T, SyncError> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Ok(value),
        Poll::Pending => Err(AdapterError::Storage.into()),
    }
}

fn checked<T, E: std::fmt::Debug>(result: Result<T, E>) -> io::Result<T> {
    result.map_err(|error| io::Error::other(format!("{error:?}")))
}

struct LocalFolder {
    /// Fail once, just after the next file is moved into recovery.
    stop_after_staging: bool,
    /// Ask the running sync to stop once this many local files have been read.
    cancel_after_reads: Option<(usize, CancellationToken)>,
    path: PathBuf,
    files: FolderAdapter<IsolatedWriters>,
    settings: Settings,
}

impl LocalFiles for LocalFolder {
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError> {
        Ok(scan_local(&self.path, previous, settings)?)
    }

    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        if let Some((remaining, token)) = &mut self.cancel_after_reads {
            *remaining = remaining.saturating_sub(1);
            if *remaining == 0 {
                token.cancel();
            }
        }
        Ok(immediate(self.files.get(path))??.map(|file| file.bytes))
    }

    fn install(
        &mut self,
        path: &str,
        expected: Option<&str>,
        bytes: &[u8],
        incoming_hash: &str,
    ) -> Result<IndexEntry, SyncError> {
        if content_hash(bytes) != incoming_hash {
            return Err(SyncError::ContentMismatch);
        }
        let prior = immediate(self.files.get(path))??;
        if prior
            .as_ref()
            .map(|file| content_hash(&file.bytes))
            .as_deref()
            != expected
        {
            return Err(SyncError::LocalChanged);
        }
        let guard = prior.as_ref().map_or(WriteGuard::Missing, |file| {
            WriteGuard::Match(&file.revision)
        });
        immediate(self.files.apply(Change::put(path, bytes.to_vec(), guard)))??;
        scan_local(&self.path, &BTreeMap::new(), &self.settings)?
            .index
            .remove(path)
            .ok_or(SyncError::LocalChanged)
    }

    fn stage_removal(&mut self, path: &str, expected: &str, key: &str) -> Result<(), SyncError> {
        let observed = immediate(self.files.get(path))??.ok_or(SyncError::LocalChanged)?;
        if content_hash(&observed.bytes) != expected {
            return Err(SyncError::LocalChanged);
        }
        immediate(
            self.files
                .apply(Change::stage_removal(path, &observed.revision, key)),
        )??;
        if std::mem::take(&mut self.stop_after_staging) {
            return Err(AdapterError::Interrupted.into());
        }
        Ok(())
    }

    fn staged_removal(&mut self, key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(immediate(self.files.staged_removal(key))??.map(|file| file.bytes))
    }
}

struct Device {
    content: LocalFolder,
    state: StateStore,
    label: &'static str,
    status: SyncStatus,
}

impl Device {
    fn new(
        root: &Path,
        device: &str,
        label: &'static str,
        settings: &Settings,
    ) -> io::Result<Self> {
        let path = root.join(APP);
        fs::create_dir_all(&path)?;
        Ok(Self {
            content: LocalFolder {
                stop_after_staging: false,
                cancel_after_reads: None,
                files: checked(FolderAdapter::open(
                    root,
                    config(settings),
                    IsolatedWriters::default(),
                ))?,
                path,
                settings: settings.clone(),
            },
            state: checked(StateStore::open(
                &root.join("device.sqlite"),
                Scope {
                    workspace_id: WORKSPACE,
                    app_id: APP_ID,
                },
                device,
            ))?,
            label,
            status: SyncStatus::default(),
        })
    }

    fn sync(
        &mut self,
        remote: &mut (impl StorageAdapter + Send),
        settings: &Settings,
        now: OffsetDateTime,
    ) -> io::Result<SyncReport> {
        let profile = AppProfile {
            display_name: APP,
            folder: APP,
            app_format: NonZeroU32::MIN,
            app_version: "1.0.0",
            platform: "macos",
        };
        let cancel = self
            .content
            .cancel_after_reads
            .as_ref()
            .map_or_else(CancellationToken::default, |(_, token)| token.clone());
        let opts = SyncOptions {
            device: ConflictContext {
                device_label: self.label,
                now,
            },
            app: &profile,
            cancel: &cancel,
            budget: None,
        };
        let mut events = Vec::new();
        let run = checked(immediate(self.status.sync_now(
            &mut self.state,
            &mut self.content,
            remote,
            settings,
            opts,
            |event| events.push(event),
        )))?;
        let report = checked(run)?.clone();
        assert_eq!(events.len(), 2);
        Ok(report)
    }
}

#[test]
fn sync_refuses_a_folder_for_a_device_bound_to_github() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let local = tempfile::tempdir()?;
    let settings = Settings::default();
    let mut device = Device::new(local.path(), MAC, "Mac", &settings)?;
    checked(device.state.try_sync())?
        .bind_route("github")
        .map_err(io::Error::other)?;
    let before = checked(device.state.snapshot())?;
    fs::create_dir_all(device.content.path.join("notes"))?;
    let note = device.content.path.join(NOTE);
    fs::write(&note, b"local notes")?;
    let mut remote = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        IsolatedWriters::default(),
    ))?;

    assert!(
        device
            .sync(&mut remote, &settings, OffsetDateTime::UNIX_EPOCH)
            .is_err()
    );
    let expected = psc_core::error::PscError::RouteMismatch {
        expected_route: "github".into(),
        requested_route: "folder".into(),
    };
    assert_eq!(
        device
            .status
            .last_report()
            .and_then(|report| report.error.as_ref()),
        Some(&expected),
    );
    assert_eq!(checked(device.state.snapshot())?, before);
    assert_eq!(fs::read(note)?, b"local notes");
    assert!(fs::read_dir(workspace.path())?.next().is_none());
    Ok(())
}

/// Stops after the guarded move, before the deletion marker becomes visible.
fn interrupt_removal(
    mac: &mut Device,
    remote: &mut FolderAdapter<IsolatedWriters>,
    deleted: OffsetDateTime,
) -> io::Result<()> {
    let record = checked(checked(immediate(remote.get(NOTE)))?)?
        .ok_or_else(|| io::Error::other("expected remote note"))?;
    let stage_key = "interrupted folder removal";
    let operation = PendingFileOperation::Deletion {
        path: NOTE.into(),
        expected_revision: record.revision.clone(),
        content_hash: content_hash(&record.bytes),
        staging_path: stage_key.into(),
        deleted_at: checked(deleted.format(&Rfc3339))?,
        publish_tombstone: true,
        stage: DeletionStage::Planned,
    };
    checked(
        mac.state
            .try_sync()
            .and_then(|mut session| session.record_pending(stage_key, &operation)),
    )?;
    let removal = Change::stage_removal(NOTE, &record.revision, stage_key);
    checked(checked(immediate(remote.apply(removal)))?)?;
    Ok(())
}

#[test]
fn real_folders_create_update_and_recover_a_confirmed_deletion() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let mac_dir = tempfile::tempdir()?;
    let phone_dir = tempfile::tempdir()?;
    let settings = Settings {
        mass_delete_percent_threshold: 100,
        ..Settings::default()
    };
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut remote = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        IsolatedWriters::default(),
    ))?;
    let winner = checked(checked(immediate(open_workspace(
        &mut remote,
        &settings,
        WORKSPACE,
        APP_ID,
        now,
    )))?)?;
    assert_eq!(winner.workspace_id, WORKSPACE);

    let mut mac = Device::new(mac_dir.path(), MAC, "Mac", &settings)?;
    let mut phone = Device::new(phone_dir.path(), PHONE, "Phone", &settings)?;
    fs::create_dir_all(mac.content.path.join("notes"))?;
    fs::write(mac.content.path.join(NOTE), b"first")?;
    assert_eq!(mac.sync(&mut remote, &settings, now)?.uploaded, 1);
    assert_eq!(phone.sync(&mut remote, &settings, now)?.downloaded, 1);
    assert_eq!(fs::read(phone.content.path.join(NOTE))?, b"first");

    let edited = now + SignedDuration::seconds(1);
    fs::write(phone.content.path.join(NOTE), b"second revision")?;
    assert_eq!(phone.sync(&mut remote, &settings, edited)?.uploaded, 1);
    assert_eq!(mac.sync(&mut remote, &settings, edited)?.downloaded, 1);
    assert_eq!(fs::read(mac.content.path.join(NOTE))?, b"second revision");

    let deleted = edited + SignedDuration::seconds(1);
    fs::remove_file(mac.content.path.join(NOTE))?;
    interrupt_removal(&mut mac, &mut remote, deleted)?;
    assert!(checked(checked(immediate(remote.tombstones()))?)?.is_empty());

    mac.state = checked(StateStore::open(
        &mac_dir.path().join("device.sqlite"),
        Scope {
            workspace_id: WORKSPACE,
            app_id: APP_ID,
        },
        MAC,
    ))?;
    remote = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        IsolatedWriters::default(),
    ))?;
    assert_eq!(mac.sync(&mut remote, &settings, deleted)?.deleted, 1);
    assert_eq!(phone.sync(&mut remote, &settings, deleted)?.deleted, 1);
    assert!(!workspace.path().join(APP).join(NOTE).exists());
    assert!(!phone.content.path.join(NOTE).exists());
    let records = checked(checked(immediate(remote.tombstones()))?)?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].path, NOTE);
    Ok(())
}

const BYTES: &[u8] = b"keep me";

fn at(seconds: i64) -> OffsetDateTime {
    OffsetDateTime::UNIX_EPOCH + SignedDuration::seconds(seconds)
}

/// The Mac deleted the note, restored it unchanged and deleted it again. The
/// phone received the first deletion and the restore, not yet the second.
struct SecondDelete {
    mac: Device,
    phone: Device,
    remote: FolderAdapter<IsolatedWriters>,
    settings: Settings,
    /// The name PSC 429f89fd gave the safety copy of the phone's first removal.
    first_copy: String,
    directories: [tempfile::TempDir; 3],
}

impl SecondDelete {
    fn new() -> io::Result<Self> {
        let directories = [
            tempfile::tempdir()?,
            tempfile::tempdir()?,
            tempfile::tempdir()?,
        ];
        let settings = Settings {
            mass_delete_percent_threshold: 100,
            ..Settings::default()
        };
        let mut remote = checked(FolderAdapter::open(
            directories[0].path(),
            config(&settings),
            IsolatedWriters::default(),
        ))?;
        checked(checked(immediate(open_workspace(
            &mut remote,
            &settings,
            WORKSPACE,
            APP_ID,
            at(0),
        )))?)?;
        let mut mac = Device::new(directories[1].path(), MAC, "Mac", &settings)?;
        let mut phone = Device::new(directories[2].path(), PHONE, "Phone", &settings)?;
        let note = mac.content.path.join(NOTE);
        fs::create_dir_all(mac.content.path.join("notes"))?;
        fs::write(&note, BYTES)?;
        mac.sync(&mut remote, &settings, at(0))?;
        phone.sync(&mut remote, &settings, at(0))?;

        fs::remove_file(&note)?;
        mac.sync(&mut remote, &settings, at(10))?;
        assert_eq!(phone.sync(&mut remote, &settings, at(10))?.deleted, 1);
        let first = checked(checked(immediate(remote.tombstones()))?)?.remove(0);
        let first_copy = content_hash(
            format!(
                "local\0{NOTE}\0{}\0{}\0{}",
                first.content_hash, first.device_id, first.deleted_at
            )
            .as_bytes(),
        );

        fs::write(&note, BYTES)?;
        mac.sync(&mut remote, &settings, at(20))?;
        assert_eq!(phone.sync(&mut remote, &settings, at(20))?.downloaded, 1);

        fs::remove_file(&note)?;
        mac.sync(&mut remote, &settings, at(30))?;
        Ok(Self {
            mac,
            phone,
            remote,
            settings,
            first_copy,
            directories,
        })
    }

    fn phone_sync(&mut self, seconds: i64) -> io::Result<SyncReport> {
        self.phone
            .sync(&mut self.remote, &self.settings, at(seconds))
    }

    fn phone_has_note(&self) -> bool {
        self.phone.content.path.join(NOTE).exists()
    }

    fn pending(&mut self) -> io::Result<BTreeMap<String, PendingFileOperation>> {
        checked(
            self.phone
                .state
                .try_sync()
                .and_then(|session| session.pending_operations()),
        )
    }

    fn copy(&mut self, key: &str) -> io::Result<Option<Vec<u8>>> {
        checked(self.phone.content.staged_removal(key))
    }

    /// Leave the phone as PSC 429f89fd did: the note and its base kept, nothing
    /// journaled, and the last sync later than the second deletion.
    fn stuck_since(&mut self, seconds: i64) -> io::Result<()> {
        let checkpoint = checked(self.phone.state.snapshot())?.checkpoint;
        let progress = Progress {
            index: Vec::new(),
            bases: Vec::new(),
            checkpoint,
            last_sync_at: Some(checked(at(seconds).format(&Rfc3339))?),
        };
        checked(
            self.phone
                .state
                .try_sync()
                .and_then(|mut session| session.commit_progress(&progress)),
        )
    }
}

#[test]
fn a_second_delete_keeps_each_removal_in_its_own_copy() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    let first = case.first_copy.clone();
    assert_eq!(case.copy(&first)?.as_deref(), Some(BYTES));
    assert_eq!(case.phone_sync(40)?.deleted, 1);
    assert!(!case.phone_has_note());
    assert_eq!(case.copy(&first)?.as_deref(), Some(BYTES));
    let removed = case.directories[2].path();
    assert_eq!(files_under(removed, "removed")?, 2);
    assert!(
        case.mac
            .content
            .path
            .join("notes")
            .read_dir()?
            .next()
            .is_none()
    );
    Ok(())
}

#[test]
fn a_second_delete_interrupted_after_staging_finishes_under_its_journaled_name() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    case.phone.content.stop_after_staging = true;
    assert!(case.phone_sync(40).is_err());
    assert!(!case.phone_has_note());
    let pending = case.pending()?;
    assert_eq!(pending.len(), 1);
    assert!(!pending.contains_key(&case.first_copy));

    case.phone.state = checked(StateStore::open(
        &case.directories[2].path().join("device.sqlite"),
        Scope {
            workspace_id: WORKSPACE,
            app_id: APP_ID,
        },
        PHONE,
    ))?;
    // A much later clock must not change which copy the removal looks for.
    assert_eq!(case.phone_sync(500)?.deleted, 1);
    assert!(case.pending()?.is_empty());
    assert!(!case.phone_has_note());
    assert_eq!(files_under(case.directories[2].path(), "removed")?, 2);
    Ok(())
}

#[test]
fn a_removal_never_reuses_a_copy_that_is_already_there() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    // Occupy the name the second removal would otherwise take.
    let records = checked(checked(immediate(case.remote.tombstones()))?)?;
    let second = records
        .iter()
        .max_by(|one, other| one.deleted_at.cmp(&other.deleted_at))
        .ok_or_else(|| io::Error::other("expected a record"))?;
    let taken = content_hash(
        format!(
            "local\0{NOTE}\0{}\0{}\0{}",
            second.content_hash, second.device_id, second.deleted_at
        )
        .as_bytes(),
    );
    let note = case.phone.content.path.join(NOTE);
    checked(
        case.phone
            .content
            .stage_removal(NOTE, &content_hash(BYTES), &taken),
    )?;
    fs::write(&note, BYTES)?;
    assert_eq!(case.phone_sync(40)?.deleted, 1);
    assert!(!case.phone_has_note());
    assert_eq!(case.copy(&taken)?.as_deref(), Some(BYTES));
    Ok(())
}

#[test]
fn a_device_stuck_by_429f89fd_removes_the_note_on_its_next_sync() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    case.stuck_since(30 + 3600)?;
    assert_eq!(case.phone_sync(30 + 7200)?.deleted, 1);
    assert!(!case.phone_has_note());
    Ok(())
}

#[test]
fn a_device_stuck_for_over_a_day_keeps_the_note_and_says_so() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    case.stuck_since(30 + 2 * 86_400)?;
    let report = case.phone_sync(30 + 2 * 86_400 + 60)?;
    assert_eq!(report.deleted, 0);
    assert_eq!(report.unavailable_files, [NOTE]);
    assert!(case.phone_has_note());
    Ok(())
}

#[test]
fn a_removal_journaled_by_429f89fd_is_finished_after_the_upgrade() -> io::Result<()> {
    let mut case = SecondDelete::new()?;
    // 429f89fd stopped here: journaled and moved, under a name in its own shape.
    let key = content_hash(b"local\0old shape");
    let operation = PendingFileOperation::Deletion {
        path: NOTE.into(),
        expected_revision: "0".into(),
        content_hash: content_hash(BYTES),
        staging_path: key.clone(),
        deleted_at: checked(at(30).format(&Rfc3339))?,
        publish_tombstone: false,
        stage: DeletionStage::Planned,
    };
    checked(
        case.phone
            .state
            .try_sync()
            .and_then(|mut session| session.record_pending(&key, &operation)),
    )?;
    checked(
        case.phone
            .content
            .stage_removal(NOTE, &content_hash(BYTES), &key),
    )?;
    assert_eq!(case.phone_sync(40)?.deleted, 1);
    assert!(case.pending()?.is_empty());
    assert!(!case.phone_has_note());
    assert_eq!(case.copy(&key)?.as_deref(), Some(BYTES));
    Ok(())
}

/// Count the files in every directory with this name below `root`.
fn files_under(root: &Path, name: &str) -> io::Result<usize> {
    let mut found = 0;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        if entry.file_name() == name {
            found += fs::read_dir(entry.path())?.count();
        } else {
            found += files_under(&entry.path(), name)?;
        }
    }
    Ok(found)
}

#[test]
fn real_folder_sync_preserves_both_edits_and_the_escaped_copy_name() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let mac_dir = tempfile::tempdir()?;
    let phone_dir = tempfile::tempdir()?;
    let settings = Settings::default();
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut remote = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        IsolatedWriters::default(),
    ))?;
    checked(checked(immediate(open_workspace(
        &mut remote,
        &settings,
        WORKSPACE,
        APP_ID,
        now,
    )))?)?;

    let mut mac = Device::new(mac_dir.path(), MAC, "Home/Mac", &settings)?;
    let mut phone = Device::new(phone_dir.path(), PHONE, "Phone", &settings)?;
    fs::create_dir_all(mac.content.path.join("notes"))?;
    fs::write(mac.content.path.join(NOTE), b"base")?;
    mac.sync(&mut remote, &settings, now)?;
    phone.sync(&mut remote, &settings, now)?;

    fs::write(mac.content.path.join(NOTE), b"the local edit")?;
    fs::write(phone.content.path.join(NOTE), b"the remote edit")?;
    phone.sync(&mut remote, &settings, now)?;
    let report = mac.sync(&mut remote, &settings, now)?;
    let copy = "notes/a (conflict Home%2FMac 1970-01-01 0000).md";
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].copy_path, copy);
    phone.sync(&mut remote, &settings, now)?;
    for root in [
        mac.content.path,
        phone.content.path,
        workspace.path().join(APP),
    ] {
        assert_eq!(fs::read(root.join(NOTE))?, b"the remote edit");
        assert_eq!(fs::read(root.join(copy))?, b"the local edit");
    }
    Ok(())
}

#[test]
fn the_engine_defers_an_online_only_subtree_and_syncs_other_paths() -> io::Result<()> {
    let workspace = tempfile::tempdir()?;
    let mac_dir = tempfile::tempdir()?;
    let settings = Settings::default();
    let now = OffsetDateTime::UNIX_EPOCH;
    let mut access = IsolatedWriters::default();
    let mut remote = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        access.clone(),
    ))?;
    checked(checked(immediate(open_workspace(
        &mut remote,
        &settings,
        WORKSPACE,
        APP_ID,
        now,
    )))?)?;
    checked(checked(immediate(remote.apply(Change::put(
        NOTE,
        b"base".to_vec(),
        WriteGuard::Missing,
    ))))?)?;

    let mut mac = Device::new(mac_dir.path(), MAC, "Mac", &settings)?;
    mac.sync(&mut remote, &settings, now)?;
    checked(checked(immediate(remote.apply(Change::put(
        "visible.md",
        b"available".to_vec(),
        WriteGuard::Missing,
    ))))?)?;
    access.offline = Some("Commonplace/notes");
    let mut placeholder_view = checked(FolderAdapter::open(
        workspace.path(),
        config(&settings),
        access,
    ))?;
    let report = mac.sync(&mut placeholder_view, &settings, now)?;
    assert_eq!(report.unavailable_files, ["notes"]);
    assert_eq!(report.downloaded, 1);
    assert_eq!(fs::read(mac.content.path.join(NOTE))?, b"base");
    assert_eq!(fs::read(mac.content.path.join("visible.md"))?, b"available");
    Ok(())
}

/// Two Windows devices sharing one folder, with enough other files that one rename
/// is not a mass deletion.
#[cfg(target_os = "windows")]
struct Pair {
    workspace: tempfile::TempDir,
    laptop: Device,
    desktop: Device,
    remote: FolderAdapter<IsolatedWriters>,
    settings: Settings,
    _local: [tempfile::TempDir; 2],
}

#[cfg(target_os = "windows")]
impl Pair {
    fn new() -> io::Result<Self> {
        let workspace = tempfile::tempdir()?;
        let local = [tempfile::tempdir()?, tempfile::tempdir()?];
        let settings = Settings::default();
        let mut remote = checked(FolderAdapter::open(
            workspace.path(),
            config(&settings),
            IsolatedWriters::default(),
        ))?;
        checked(checked(immediate(open_workspace(
            &mut remote,
            &settings,
            WORKSPACE,
            APP_ID,
            OffsetDateTime::UNIX_EPOCH,
        )))?)?;
        let mut laptop = Device::new(local[0].path(), MAC, "Laptop", &settings)?;
        let mut desktop = Device::new(local[1].path(), PHONE, "Desktop", &settings)?;
        let notes = laptop.content.path.join("notes");
        fs::create_dir_all(&notes)?;
        for index in 0..30 {
            fs::write(notes.join(format!("{index}.md")), index.to_string())?;
        }
        fs::write(notes.join("a.md"), b"first")?;
        laptop.sync(&mut remote, &settings, OffsetDateTime::UNIX_EPOCH)?;
        desktop.sync(&mut remote, &settings, OffsetDateTime::UNIX_EPOCH)?;
        Ok(Self {
            workspace,
            laptop,
            desktop,
            remote,
            settings,
            _local: local,
        })
    }

    fn sync(&mut self, laptop: bool, seconds: i64) -> io::Result<SyncReport> {
        let device = if laptop {
            &mut self.laptop
        } else {
            &mut self.desktop
        };
        let now = OffsetDateTime::UNIX_EPOCH + SignedDuration::seconds(seconds);
        device.sync(&mut self.remote, &self.settings, now)
    }

    /// The spellings and contents of the `a` notes in one copy of the app folder.
    fn notes(directory: &Path) -> io::Result<Vec<(String, String)>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(directory.join("notes"))? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(['a', 'A']) {
                found.push((name, fs::read_to_string(entry.path())?));
            }
        }
        found.sort_unstable();
        Ok(found)
    }

    fn everywhere(&self, name: &str, content: &str) -> io::Result<()> {
        let expected = vec![(name.to_owned(), content.to_owned())];
        for directory in [
            &self.laptop.content.path,
            &self.desktop.content.path,
            &self.workspace.path().join(APP),
        ] {
            assert_eq!(Self::notes(directory)?, expected, "{}", directory.display());
        }
        Ok(())
    }

    fn rename(directory: &Path, from: &str, to: &str) -> io::Result<()> {
        let notes = directory.join("notes");
        fs::rename(notes.join(from), notes.join(to))
    }

    fn quiet(&mut self, seconds: i64) -> io::Result<()> {
        for laptop in [true, false] {
            let report = self.sync(laptop, seconds)?;
            assert_eq!(
                (report.uploaded, report.downloaded, report.deleted),
                (0, 0, 0),
                "{report:?}"
            );
        }
        Ok(())
    }
}

#[cfg(target_os = "windows")]
#[test]
fn a_case_only_rename_reaches_the_other_device_and_back() -> io::Result<()> {
    let mut pair = Pair::new()?;
    Pair::rename(&pair.laptop.content.path, "a.md", "A.md")?;
    pair.sync(true, 1)?;
    pair.sync(false, 2)?;
    pair.everywhere("A.md", "first")?;
    pair.quiet(3)?;

    Pair::rename(&pair.desktop.content.path, "A.md", "a.md")?;
    pair.sync(false, 4)?;
    pair.sync(true, 5)?;
    pair.everywhere("a.md", "first")?;
    pair.quiet(6)
}

#[cfg(target_os = "windows")]
#[test]
fn a_case_only_rename_with_an_edit_reaches_the_other_device() -> io::Result<()> {
    let mut pair = Pair::new()?;
    Pair::rename(&pair.laptop.content.path, "a.md", "A.md")?;
    fs::write(pair.laptop.content.path.join("notes/A.md"), b"second")?;
    pair.sync(true, 1)?;
    pair.sync(false, 2)?;
    pair.everywhere("A.md", "second")?;
    pair.quiet(3)
}

/// One device changes the capitals while the other edits the note: both versions survive.
#[cfg(target_os = "windows")]
#[test]
fn a_case_only_rename_against_an_edit_keeps_both_versions() -> io::Result<()> {
    let mut pair = Pair::new()?;
    Pair::rename(&pair.laptop.content.path, "a.md", "A.md")?;
    fs::write(
        pair.desktop.content.path.join("notes/a.md"),
        b"desktop edit",
    )?;
    pair.sync(true, 1)?;
    for seconds in 2..6 {
        pair.sync(false, seconds)?;
        pair.sync(true, seconds)?;
    }
    let desktop = Pair::notes(&pair.desktop.content.path)?;
    let laptop = Pair::notes(&pair.laptop.content.path)?;
    assert!(desktop.iter().any(|(_, content)| content == "desktop edit"));
    assert!(desktop.iter().any(|(_, content)| content == "first"));
    assert!(laptop.iter().any(|(_, content)| content == "first"));
    // The other version is kept once, not copied again on every sync.
    assert!(desktop.len() <= 2, "{desktop:?}");
    assert!(laptop.len() <= 2, "{laptop:?}");

    // The unresolved conflict does not hold up other notes in either direction.
    fs::write(
        pair.desktop.content.path.join("notes/0.md"),
        b"from desktop",
    )?;
    fs::write(pair.laptop.content.path.join("notes/1.md"), b"from laptop")?;
    pair.sync(false, 6)?;
    pair.sync(true, 7)?;
    pair.sync(false, 8)?;
    for device in [&pair.laptop, &pair.desktop] {
        let notes = device.content.path.join("notes");
        assert_eq!(fs::read(notes.join("0.md"))?, b"from desktop");
        assert_eq!(fs::read(notes.join("1.md"))?, b"from laptop");
    }
    Ok(())
}

/// A phone and a Mac share two notes. Used for the disconnect-and-reconnect cases.
struct Reconnect {
    mac: Device,
    phone: Device,
    remote: FolderAdapter<IsolatedWriters>,
    settings: Settings,
    directories: [tempfile::TempDir; 3],
}

const KEPT: &str = "notes/b.md";

impl Reconnect {
    fn new() -> io::Result<Self> {
        let directories = [
            tempfile::tempdir()?,
            tempfile::tempdir()?,
            tempfile::tempdir()?,
        ];
        let settings = Settings {
            mass_delete_percent_threshold: 100,
            ..Settings::default()
        };
        let mut remote = checked(FolderAdapter::open(
            directories[0].path(),
            config(&settings),
            IsolatedWriters::default(),
        ))?;
        checked(checked(immediate(open_workspace(
            &mut remote,
            &settings,
            WORKSPACE,
            APP_ID,
            at(0),
        )))?)?;
        let mut mac = Device::new(directories[1].path(), MAC, "Mac", &settings)?;
        let mut phone = Device::new(directories[2].path(), PHONE, "Phone", &settings)?;
        Self::connect(&mut mac)?;
        Self::connect(&mut phone)?;
        fs::create_dir_all(mac.content.path.join("notes"))?;
        fs::write(mac.content.path.join(NOTE), BYTES)?;
        fs::write(mac.content.path.join(KEPT), b"kept")?;
        mac.sync(&mut remote, &settings, at(0))?;
        phone.sync(&mut remote, &settings, at(0))?;
        Ok(Self {
            mac,
            phone,
            remote,
            settings,
            directories,
        })
    }

    /// Bind the device to the folder route, as the apps do when the user connects.
    fn connect(device: &mut Device) -> io::Result<()> {
        checked(
            device
                .state
                .try_sync()
                .and_then(|mut session| session.bind_route_at("folder", Some("here"))),
        )
    }

    fn phone_syncs(&mut self, seconds: i64) -> io::Result<SyncReport> {
        self.phone
            .sync(&mut self.remote, &self.settings, at(seconds))
    }

    fn mac_syncs(&mut self, seconds: i64) -> io::Result<SyncReport> {
        self.mac.sync(&mut self.remote, &self.settings, at(seconds))
    }

    /// Disconnect the phone without syncing first, then connect it to the same folder again.
    fn phone_disconnects(&mut self) -> io::Result<()> {
        checked(
            self.phone
                .state
                .try_sync()
                .and_then(|mut session| session.disconnect_route()),
        )?;
        Self::connect(&mut self.phone)
    }

    /// Disconnect the phone as the host does when it also removes the local files, then
    /// connect it to the folder at `site`.
    fn phone_disconnects_and_removes_files(&mut self, site: &str) -> io::Result<()> {
        checked(self.phone.state.try_sync().and_then(|mut session| {
            session.disconnect_route()?;
            session.discard_base()
        }))?;
        fs::remove_file(self.phone.content.path.join(NOTE))?;
        fs::remove_file(self.phone.content.path.join(KEPT))?;
        checked(
            self.phone
                .state
                .try_sync()
                .and_then(|mut session| session.bind_route_at("folder", Some(site))),
        )
    }

    fn exists(device: &Device, name: &str) -> bool {
        device.content.path.join(name).exists()
    }
}

/// The reappearing-note scenario: delete on the phone, disconnect without syncing,
/// reconnect, sync. The deletion must not be undone.
#[test]
fn an_unsent_delete_survives_disconnecting_and_reconnecting() -> io::Result<()> {
    let mut case = Reconnect::new()?;
    fs::remove_file(case.phone.content.path.join(NOTE))?;
    case.phone_disconnects()?;
    case.phone_syncs(10)?;
    assert!(
        !Reconnect::exists(&case.phone, NOTE),
        "the deleted note came back on the phone"
    );
    case.mac_syncs(11)?;
    assert!(
        !Reconnect::exists(&case.mac, NOTE),
        "the deletion did not reach the Mac"
    );
    assert!(Reconnect::exists(&case.mac, KEPT));
    assert!(Reconnect::exists(&case.phone, KEPT));
    Ok(())
}

/// Disconnecting with the local files removed must forget what was shared. Otherwise the
/// missing files read as the user's deletions and the whole shared copy would be proposed
/// for removal.
#[test]
fn disconnecting_with_the_files_removed_does_not_turn_them_into_deletions() -> io::Result<()> {
    let mut case = Reconnect::new()?;
    case.phone_disconnects_and_removes_files("here")?;
    let report = case.phone_syncs(10)?;
    assert!(
        report.pending_deletions.is_empty(),
        "removals were proposed"
    );
    assert_eq!(report.deleted, 0);
    assert_eq!(report.downloaded, 2);
    assert!(
        Reconnect::exists(&case.phone, NOTE),
        "the note was not downloaded again"
    );
    assert!(Reconnect::exists(&case.phone, KEPT));
    case.mac_syncs(11)?;
    assert!(
        Reconnect::exists(&case.mac, NOTE),
        "the shared copy lost a note"
    );
    assert!(Reconnect::exists(&case.mac, KEPT));
    Ok(())
}

/// A base kept at disconnect is only for the place it was made. Another place (a fork or a
/// copy carrying the same workspace marker) must not read missing files as deletions.
#[test]
fn a_kept_base_is_not_applied_to_a_different_place() -> io::Result<()> {
    let mut case = Reconnect::new()?;
    checked(
        case.phone
            .state
            .try_sync()
            .and_then(|mut session| session.disconnect_route()),
    )?;
    fs::remove_file(case.phone.content.path.join(NOTE))?;
    // The folder is now a different place: the note is simply missing here, not deleted.
    checked(
        case.phone
            .state
            .try_sync()
            .and_then(|mut session| session.bind_route_at("folder", Some("elsewhere"))),
    )?;
    case.phone_syncs(10)?;
    assert!(
        Reconnect::exists(&case.phone, NOTE),
        "the base was applied to another place"
    );
    case.mac_syncs(11)?;
    assert!(Reconnect::exists(&case.mac, NOTE));
    Ok(())
}

/// The Mac edits the other note while the phone is disconnected. Neither side loses work.
#[test]
fn another_devices_edit_made_while_disconnected_is_not_lost() -> io::Result<()> {
    let mut case = Reconnect::new()?;
    fs::remove_file(case.phone.content.path.join(NOTE))?;
    case.phone_disconnects()?;
    fs::write(case.mac.content.path.join(KEPT), b"edited on the Mac")?;
    case.mac_syncs(10)?;
    case.phone_syncs(11)?;
    assert!(!Reconnect::exists(&case.phone, NOTE));
    assert_eq!(
        fs::read(case.phone.content.path.join(KEPT))?,
        b"edited on the Mac"
    );
    case.mac_syncs(12)?;
    assert!(!Reconnect::exists(&case.mac, NOTE));
    assert_eq!(
        fs::read(case.mac.content.path.join(KEPT))?,
        b"edited on the Mac"
    );
    Ok(())
}

/// The shared device-status files, as raw bytes keyed by path.
fn device_status_files(root: &std::path::Path) -> io::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.to_string_lossy().contains("devices") {
                found.insert(path.clone(), fs::read(&path)?);
            }
        }
    }
    Ok(found)
}

/// A sync that finds nothing to share must not touch the shared device status, so
/// idle syncs create no new workspace history.
#[test]
fn a_sync_that_changes_nothing_leaves_the_shared_device_status_alone() -> io::Result<()> {
    let mut case = Reconnect::new()?;
    case.mac_syncs(5)?;
    let root = case.directories[0].path().to_path_buf();
    let before = device_status_files(&root)?;
    assert!(!before.is_empty(), "no device status was written");
    case.mac_syncs(100)?;
    case.phone_syncs(200)?;
    assert_eq!(device_status_files(&root)?, before);
    // A sync that does share something refreshes the status again.
    fs::write(case.mac.content.path.join(KEPT), b"changed")?;
    case.mac_syncs(300)?;
    assert_ne!(device_status_files(&root)?, before);
    Ok(())
}

/// Stopping a sync at any point while two new notes are being sent never leaves a partial
/// file: each note is either absent or whole, and the next sync finishes the job. For
/// some stop points exactly one note has been sent, which shows the stop landed between
/// the two uploads.
#[test]
fn stopping_between_uploads_never_leaves_a_partial_file() -> io::Result<()> {
    let (first, second) = ("notes/c.md", "notes/d.md");
    let contents: [(&str, &[u8]); 2] = [(first, b"first note"), (second, b"second note")];
    let mut stopped_between = false;
    for reads in 1..=6 {
        let mut case = Reconnect::new()?;
        for (name, bytes) in contents {
            fs::write(case.phone.content.path.join(name), bytes)?;
        }
        case.phone.content.cancel_after_reads = Some((reads, CancellationToken::default()));
        let _ = case.phone_syncs(10);
        case.phone.content.cancel_after_reads = None;
        let root = case.directories[0].path().join(APP);
        let mut sent = 0;
        for (name, bytes) in contents {
            if let Ok(found) = fs::read(root.join(name)) {
                assert_eq!(found, bytes, "partial upload at stop point {reads}");
                sent += 1;
            }
        }
        stopped_between |= sent == 1;
        case.phone_syncs(11)?;
        case.mac_syncs(12)?;
        for (name, bytes) in contents {
            assert_eq!(fs::read(case.mac.content.path.join(name))?, bytes);
        }
    }
    assert!(stopped_between, "no stop point landed between the uploads");
    Ok(())
}

/// A route whose sign-in was revoked: the listed calls answer 401, the rest pass through.
struct SignedOut<'a> {
    inner: &'a mut FolderAdapter<IsolatedWriters>,
    refuse: Refused,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refused {
    Listing,
    Writing,
}

impl StorageAdapter for SignedOut<'_> {
    fn route_id(&self) -> Option<&str> {
        self.inner.route_id()
    }

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn list(&mut self) -> impl Future<Output = Result<Listing, AdapterError>> + Send {
        let refused = self.refuse == Refused::Listing;
        let inner = &mut *self.inner;
        async move {
            if refused {
                Err(AdapterError::AuthExpired)
            } else {
                inner.list().await
            }
        }
    }

    fn get(
        &mut self,
        path: &str,
    ) -> impl Future<Output = Result<Option<StoredFile>, AdapterError>> + Send {
        self.inner.get(path)
    }

    fn apply(
        &mut self,
        change: Change<'_>,
    ) -> impl Future<Output = Result<Applied, AdapterError>> + Send {
        let refused = self.refuse == Refused::Writing;
        let inner = &mut *self.inner;
        async move {
            if refused {
                Err(AdapterError::AuthExpired)
            } else {
                inner.apply(change).await
            }
        }
    }

    fn metadata(&mut self) -> impl Future<Output = Result<MetadataSnapshot, AdapterError>> + Send {
        self.inner.metadata()
    }

    fn tombstones(
        &mut self,
    ) -> impl Future<Output = Result<Vec<DeletionRecord>, AdapterError>> + Send {
        self.inner.tombstones()
    }
}

/// Every local file under the device's folder, as raw bytes.
fn local_files(device: &Device) -> io::Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![device.content.path.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.insert(path.clone(), fs::read(&path)?);
            }
        }
    }
    Ok(found)
}

/// A sign-in revoked or expired during sync reports the sign-in error, changes no local
/// file by a single byte and records no progress. Signing in again completes the sync.
#[test]
fn a_revoked_sign_in_leaves_every_local_file_untouched() -> io::Result<()> {
    for refuse in [Refused::Listing, Refused::Writing] {
        let mut case = Reconnect::new()?;
        fs::write(case.phone.content.path.join(KEPT), b"edited offline")?;
        fs::write(case.phone.content.path.join("notes/new.md"), b"brand new")?;
        let files = local_files(&case.phone)?;
        let state = checked(case.phone.state.snapshot())?;
        let error = {
            let mut refused = SignedOut {
                inner: &mut case.remote,
                refuse,
            };
            match case.phone.sync(&mut refused, &case.settings, at(10)) {
                Err(error) => error,
                Ok(report) => return Err(io::Error::other(format!("sync succeeded: {report:?}"))),
            }
        };
        assert!(
            error.to_string().contains("AuthExpired"),
            "reported {error} instead of the sign-in error"
        );
        assert_eq!(local_files(&case.phone)?, files, "a local file changed");
        assert_eq!(checked(case.phone.state.snapshot())?, state);
        case.phone_syncs(11)?;
        case.mac_syncs(12)?;
        assert_eq!(
            fs::read(case.mac.content.path.join(KEPT))?,
            b"edited offline"
        );
    }
    Ok(())
}
