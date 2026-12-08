//! Verify folder guards and recovery using isolated, real directories.

#![cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
#![forbid(unsafe_code)]

use std::fs;
use std::future::Future;
use std::io;
use std::pin::pin;
use std::sync::{Arc, Barrier, Mutex};
use std::task::{Context, Poll, Waker};

use psc_adapter::{AdapterError, Applied, Change, DeletionRecord, StorageAdapter, WriteGuard};
use psc_folder::{FolderAdapter, FolderConfig, FolderPlatform, Uncoordinated};
use tempfile::tempdir;

const NOTE: &str = "notes/a.md";
const METADATA: &str = "PSC/workspace.json";
const DEVICE: &str = "cfe12d45-9a02-430a-8b1c-92a8c167bb01";
const BASE_HASH: &str = "sha256:cae662172fd450bb0cd710a769079c05bfc5d8e35efa6576edc7d0377afdd4a2";

fn config() -> FolderConfig<'static> {
    FolderConfig {
        app_id: "commonplace",
        app_folder: "Commonplace",
        metadata_folder: "PSC",
        max_file_size_bytes: 2048,
    }
}

#[derive(Clone, Default)]
struct IsolatedWriters {
    lock: Arc<Mutex<()>>,
    placeholder: Option<&'static str>,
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
        self.placeholder == Some(path)
    }
}

/// Link a directory that must never be followed: a symlink on Unix, a junction on Windows.
#[cfg(unix)]
fn link_directory(target: &std::path::Path, link: &std::path::Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn link_directory(target: &std::path::Path, link: &std::path::Path) -> io::Result<()> {
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link.to_string_lossy().replace('/', "\\"))
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("mklink /J failed"))
    }
}

fn ready<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(io::Error::other(
            "synchronous folder operation unexpectedly yielded",
        )),
    }
}

fn checked<T>(result: Result<T, AdapterError>) -> io::Result<T> {
    result.map_err(|error| io::Error::other(format!("{error:?}")))
}

fn put_revision(
    future: impl Future<Output = Result<Applied, AdapterError>>,
) -> io::Result<Result<String, AdapterError>> {
    ready(future).map(|result| result.and_then(Applied::revision))
}

#[test]
fn two_uncoordinated_creates_leave_one_winner_and_preserve_it() -> io::Result<()> {
    let directory = tempdir()?;
    let mut first = checked(FolderAdapter::open(
        directory.path(),
        config(),
        Uncoordinated,
    ))?;
    let mut second = checked(FolderAdapter::open(
        directory.path(),
        config(),
        Uncoordinated,
    ))?;
    let start = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let left = scope.spawn(|| {
            start.wait();
            put_revision(first.apply(Change::put(NOTE, b"first".to_vec(), WriteGuard::Missing)))
        });
        let right = scope.spawn(|| {
            start.wait();
            put_revision(second.apply(Change::put(NOTE, b"second".to_vec(), WriteGuard::Missing)))
        });
        Ok::<_, io::Error>((
            left.join()
                .map_err(|_| io::Error::other("first writer failed"))??,
            right
                .join()
                .map_err(|_| io::Error::other("second writer failed"))??,
        ))
    })?;
    let winner = match results {
        (Ok(revision), Err(AdapterError::PreconditionFailed)) => (b"first".as_slice(), revision),
        (Err(AdapterError::PreconditionFailed), Ok(revision)) => (b"second".as_slice(), revision),
        other => {
            return Err(io::Error::other(format!(
                "unexpected race result: {other:?}"
            )));
        }
    };
    let mut reopened = checked(FolderAdapter::open(
        directory.path(),
        config(),
        Uncoordinated,
    ))?;
    assert_eq!(
        fs::read(directory.path().join("Commonplace").join(NOTE))?,
        winner.0
    );
    assert_eq!(
        ready(reopened.apply(Change::put(
            NOTE,
            b"third".to_vec(),
            WriteGuard::Match(&winner.1)
        )))?,
        Err(AdapterError::GuardUnavailable)
    );
    assert_eq!(
        fs::read(directory.path().join("Commonplace").join(NOTE))?,
        winner.0
    );
    Ok(())
}

#[test]
fn a_replaced_revision_and_linked_folder_are_never_overwritten() -> io::Result<()> {
    let workspace = tempdir()?;
    let outside = tempdir()?;
    let access = IsolatedWriters::default();
    let mut folder = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        access.clone(),
    ))?;
    let initial = checked(put_revision(folder.apply(Change::put(
        NOTE,
        b"base".to_vec(),
        WriteGuard::Missing,
    )))?)?;
    let current = checked(put_revision(folder.apply(Change::put(
        NOTE,
        b"winner".to_vec(),
        WriteGuard::Match(&initial),
    )))?)?;
    assert_ne!(initial, current);
    assert_eq!(
        ready(folder.apply(Change::put(
            NOTE,
            b"stale".to_vec(),
            WriteGuard::Match(&initial)
        )))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(
        fs::read(workspace.path().join("Commonplace").join(NOTE))?,
        b"winner"
    );

    fs::write(outside.path().join("keep.md"), b"outside")?;
    checked(access.coordinated(|| {
        link_directory(outside.path(), &workspace.path().join("Commonplace/link"))
            .map_err(|_| AdapterError::Storage)
    }))?;
    let listed = checked(ready(folder.list())?)?;
    assert_eq!(listed.unavailable, ["link"]);
    assert_eq!(
        ready(folder.get("link/keep.md"))?,
        Err(AdapterError::PermissionDenied)
    );
    assert_eq!(
        ready(folder.apply(Change::put(
            "link/new.md",
            b"test".to_vec(),
            WriteGuard::Missing
        )))?,
        Err(AdapterError::PermissionDenied)
    );
    assert!(!outside.path().join("new.md").exists());
    assert_eq!(fs::read(outside.path().join("keep.md"))?, b"outside");
    Ok(())
}

#[test]
fn a_placeholder_subtree_stays_present_without_being_read() -> io::Result<()> {
    let workspace = tempdir()?;
    let access = IsolatedWriters {
        placeholder: Some("Commonplace/notes"),
        ..IsolatedWriters::default()
    };
    fs::create_dir_all(workspace.path().join("Commonplace/notes"))?;
    fs::write(
        workspace.path().join("Commonplace").join(NOTE),
        b"placeholder fixture",
    )?;
    fs::write(workspace.path().join("Commonplace/ready.md"), b"local")?;
    let mut folder = checked(FolderAdapter::open(workspace.path(), config(), access))?;
    let listed = checked(ready(folder.list())?)?;
    assert!(listed.complete);
    assert_eq!(listed.unavailable, ["notes"]);
    assert_eq!(listed.files[0].path, "ready.md");
    assert_eq!(ready(folder.get(NOTE))?, Err(AdapterError::Unavailable));
    assert_eq!(
        ready(folder.apply(Change::put(NOTE, b"new".to_vec(), WriteGuard::Missing)))?,
        Err(AdapterError::Unavailable)
    );
    Ok(())
}

#[test]
fn catalog_writes_recheck_the_guard_and_preserve_the_winner() -> io::Result<()> {
    let workspace = tempdir()?;
    let access = IsolatedWriters::default();
    let mut first = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        access.clone(),
    ))?;
    let mut second = checked(FolderAdapter::open(workspace.path(), config(), access))?;
    let baseline = checked(ready(first.metadata())?)?;
    checked(ready(second.apply(Change::write_metadata(
        METADATA,
        b"winner".to_vec(),
        &baseline.revision,
    )))?)?;
    assert_eq!(
        ready(first.apply(Change::write_metadata(
            METADATA,
            b"loser".to_vec(),
            &baseline.revision
        )))?,
        Err(AdapterError::PreconditionFailed)
    );
    let view = checked(ready(first.metadata())?)?;
    assert_eq!(view.files[METADATA], b"winner");
    let mut uncoordinated = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        Uncoordinated,
    ))?;
    assert_eq!(
        ready(uncoordinated.apply(Change::write_metadata(
            METADATA,
            b"external".to_vec(),
            &view.revision
        )))?,
        Err(AdapterError::GuardUnavailable)
    );
    Ok(())
}

#[test]
fn staged_removal_survives_reopen_and_a_recreated_original() -> io::Result<()> {
    let workspace = tempdir()?;
    let access = IsolatedWriters::default();
    let stage = "recovery fixture";
    let record = DeletionRecord {
        path: NOTE.into(),
        content_hash: BASE_HASH.into(),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        device_id: DEVICE.into(),
        ..Default::default()
    };
    {
        let mut folder = checked(FolderAdapter::open(
            workspace.path(),
            config(),
            access.clone(),
        ))?;
        let put = Change::put(NOTE, b"base".to_vec(), WriteGuard::Missing);
        let revision = checked(put_revision(folder.apply(put))?)?;
        let removal = Change::stage_removal(NOTE, &revision, stage);
        checked(ready(folder.apply(removal))?)?;
    }
    let mut reopened = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        access.clone(),
    ))?;
    assert!(checked(ready(reopened.get(NOTE))?)?.is_none());
    let put = Change::put(NOTE, b"base".to_vec(), WriteGuard::Missing);
    checked(ready(reopened.apply(put))?)?;
    let publish = || Change::publish_removal(stage, record.clone());
    assert_eq!(
        ready(reopened.apply(publish()))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert!(checked(ready(reopened.tombstones())?)?.is_empty());
    let staged = checked(ready(reopened.staged_removal(stage))?)?
        .ok_or_else(|| io::Error::other("missing recovery copy"))?;
    assert_eq!(staged.bytes, b"base");

    checked(access.coordinated(|| {
        fs::remove_file(workspace.path().join("Commonplace").join(NOTE))
            .map_err(|_| AdapterError::Storage)
    }))?;
    checked(ready(reopened.apply(publish()))?)?;
    checked(ready(reopened.apply(publish()))?)?;
    assert_eq!(
        checked(ready(reopened.tombstones())?)?.as_slice(),
        std::slice::from_ref(&record)
    );
    checked(ready(reopened.apply(Change::ForgetTombstone(&record)))?)?;
    assert!(checked(ready(reopened.tombstones())?)?.is_empty());
    assert!(checked(ready(reopened.staged_removal(stage))?)?.is_some());
    Ok(())
}

fn removal_of(path: &str) -> DeletionRecord {
    DeletionRecord {
        path: path.into(),
        content_hash: BASE_HASH.into(),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        device_id: DEVICE.into(),
        ..Default::default()
    }
}

fn assert_refused<'a, P: FolderPlatform>(
    folder: &mut FolderAdapter<P>,
    changes: impl IntoIterator<Item = Change<'a>>,
) -> io::Result<()> {
    let listing = checked(ready(folder.list())?)?;
    let tombstones = checked(ready(folder.tombstones())?)?;
    for change in changes {
        assert_eq!(
            ready(folder.apply(change))?,
            Err(AdapterError::GuardUnavailable)
        );
    }
    assert_eq!(checked(ready(folder.list())?)?, listing);
    assert_eq!(checked(ready(folder.tombstones())?)?, tombstones);
    Ok(())
}

#[test]
fn unsupported_changes_are_refused_without_side_effects() -> io::Result<()> {
    let workspace = tempdir()?;
    let mut folder = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        IsolatedWriters::default(),
    ))?;
    let removed = removal_of("gone.md");
    let put = Change::put("gone.md", b"base".to_vec(), WriteGuard::Missing);
    let revision = checked(put_revision(folder.apply(put))?)?;
    let stage = Change::stage_removal("gone.md", &revision, "earlier");
    checked(ready(folder.apply(stage))?)?;
    let publish = Change::publish_removal("earlier", removed.clone());
    checked(ready(folder.apply(publish))?)?;
    let put = Change::put(NOTE, b"base".to_vec(), WriteGuard::Missing);
    let revision = checked(put_revision(folder.apply(put))?)?;

    assert_refused(
        &mut folder,
        [
            Change::move_to("moved.md", &revision, removal_of(NOTE)),
            Change::remove_atomic(&revision, removal_of(NOTE)),
        ],
    )?;

    // Without coordination only creating an absent file is allowed.
    let mut uncoordinated = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        Uncoordinated,
    ))?;
    assert_refused(
        &mut uncoordinated,
        [
            Change::put(NOTE, b"next".to_vec(), WriteGuard::Match(&revision)),
            Change::write_metadata(METADATA, b"{}".to_vec(), "any"),
            Change::stage_removal(NOTE, &revision, "key"),
            Change::publish_removal("earlier", removed.clone()),
            Change::ForgetTombstone(&removed),
            Change::move_to("moved.md", &revision, removal_of(NOTE)),
            Change::remove_atomic(&revision, removal_of(NOTE)),
        ],
    )?;
    let kept = checked(ready(uncoordinated.get(NOTE))?)?
        .ok_or_else(|| io::Error::other("refused change removed the note"))?;
    assert_eq!(kept.bytes, b"base");
    assert!(checked(ready(uncoordinated.staged_removal("key"))?)?.is_none());
    Ok(())
}

#[test]
fn the_read_limit_is_checked_before_loading_bytes() -> io::Result<()> {
    let workspace = tempdir()?;
    let access = IsolatedWriters::default();
    let mut writer = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        access.clone(),
    ))?;
    checked(ready(writer.apply(Change::put(
        NOTE,
        b"four".to_vec(),
        WriteGuard::Missing,
    )))?)?;
    let mut reader = checked(FolderAdapter::open(
        workspace.path(),
        FolderConfig {
            max_file_size_bytes: 3,
            ..config()
        },
        access,
    ))?;
    assert_eq!(
        ready(reader.get(NOTE))?,
        Err(AdapterError::FileTooLarge {
            path: NOTE.into(),
            size_bytes: 4,
            max_bytes: 3,
        })
    );
    Ok(())
}

#[test]
fn expiring_one_tombstone_preserves_unknown_fields_in_the_next() -> io::Result<()> {
    let workspace = tempdir()?;
    let directory = workspace.path().join("PSC/tombstones/commonplace");
    fs::create_dir_all(&directory)?;
    let path = directory.join(format!("{DEVICE}.jsonl"));
    let expired = DeletionRecord {
        path: "notes/expired.md".into(),
        content_hash: BASE_HASH.into(),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        device_id: DEVICE.into(),
        ..Default::default()
    };
    let first = serde_json::json!({
        "path": expired.path,
        "content_hash": expired.content_hash,
        "deleted_at": expired.deleted_at,
    });
    let survivor = serde_json::json!({
        "path": NOTE,
        "content_hash": BASE_HASH,
        "deleted_at": "2026-01-02T12:00:00Z",
        "future_metadata": {"priority": 9007199254740993_u64, "flags": ["kept"]},
    });
    fs::write(&path, format!("{first}\n{survivor}\n"))?;
    let mut folder = checked(FolderAdapter::open(
        workspace.path(),
        config(),
        IsolatedWriters::default(),
    ))?;
    assert_eq!(checked(ready(folder.tombstones())?)?.len(), 2);
    checked(ready(folder.apply(Change::ForgetTombstone(&expired)))?)?;
    let retained: serde_json::Value = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(retained, survivor);
    Ok(())
}
