//! Guarded writes and deterministic fault behavior.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::num::NonZeroU64;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use psc_adapter::memory::{Action, FaultKind, FaultRule, MemoryAdapter};
use psc_adapter::{
    AdapterError, Change, DeletionRecord, RemovalChange, StorageAdapter, StoredFile, WriteGuard,
};

fn complete<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Ok(value),
        Poll::Pending => Err(io::Error::other("memory operation unexpectedly yielded")),
    }
}

fn remote_files() -> BTreeMap<String, StoredFile> {
    BTreeMap::from([
        (
            "a.md".into(),
            StoredFile {
                bytes: b"original".to_vec(),
                revision: "r1".into(),
            },
        ),
        (
            "b.md".into(),
            StoredFile {
                bytes: b"other".to_vec(),
                revision: "r2".into(),
            },
        ),
    ])
}

fn rule(
    id: &str,
    action: Action,
    path: Option<&str>,
    occurrence: NonZeroU64,
    kind: FaultKind,
) -> FaultRule {
    FaultRule {
        id: id.into(),
        action,
        path: path.map(String::from),
        occurrence,
        kind,
    }
}

fn tombstone(path: &str) -> DeletionRecord {
    DeletionRecord {
        path: path.into(),
        ..DeletionRecord::default()
    }
}

#[test]
fn guarded_operations_preserve_files_on_a_stale_or_occupied_destination() -> io::Result<()> {
    let mut store = MemoryAdapter::new(remote_files(), vec![]);
    assert_eq!(
        complete(store.apply(Change::put("a.md", b"new".to_vec(), WriteGuard::Missing)))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(
        complete(store.apply(Change::Remove(RemovalChange::Atomic {
            expected: "stale",
            record: tombstone("a.md")
        })))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(
        complete(store.apply(Change::Move {
            to: "b.md",
            expected: "r1",
            record: tombstone("a.md")
        }))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(store.files(), &remote_files());
    assert!(
        complete(store.apply(Change::Move {
            to: "c.md",
            expected: "r1",
            record: tombstone("a.md")
        }))?
        .is_ok()
    );
    assert_eq!(complete(store.tombstones())?, Ok(vec![tombstone("a.md")]));
    assert!(!store.files().contains_key("a.md"));
    assert_eq!(store.files()["c.md"].bytes, b"original");
    Ok(())
}

#[test]
fn faults_count_matching_attempts_and_preserve_concurrent_edits() -> io::Result<()> {
    let second = NonZeroU64::MIN.saturating_add(1);
    let mut store = MemoryAdapter::new(
        remote_files(),
        vec![
            rule(
                "offline",
                Action::Put,
                Some("a.md"),
                NonZeroU64::MIN,
                FaultKind::Offline,
            ),
            rule(
                "race",
                Action::Put,
                Some("a.md"),
                second,
                FaultKind::PreconditionFailed {
                    concurrent_content: Some(b"external".to_vec()),
                },
            ),
        ],
    );
    assert!(
        complete(store.apply(Change::put("c.md", b"third".to_vec(), WriteGuard::Missing)))?.is_ok()
    );
    assert_eq!(
        complete(store.apply(Change::put(
            "a.md",
            b"new".to_vec(),
            WriteGuard::Match("r1")
        )))?,
        Err(AdapterError::Offline)
    );
    assert_eq!(
        complete(store.apply(Change::put(
            "a.md",
            b"new".to_vec(),
            WriteGuard::Match("r1")
        )))?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(store.files()["a.md"].bytes, b"external");
    assert_ne!(store.files()["a.md"].revision, "r1");
    let fresh = store.files()["a.md"].revision.clone();
    assert!(
        complete(store.apply(Change::put(
            "a.md",
            b"preserved".to_vec(),
            WriteGuard::Match(&fresh)
        )))?
        .is_ok()
    );
    assert_eq!(store.attempts(Action::Put), 4);
    Ok(())
}

#[test]
fn listing_faults_leave_storage_intact() -> io::Result<()> {
    let second = NonZeroU64::MIN.saturating_add(1);
    let mut store = MemoryAdapter::new(
        remote_files(),
        vec![
            rule(
                "partial",
                Action::List,
                None,
                NonZeroU64::MIN,
                FaultKind::PartialListing {
                    omitted_paths: vec!["a.md".into()],
                },
            ),
            rule(
                "duplicate",
                Action::List,
                None,
                second,
                FaultKind::DuplicateListing,
            ),
        ],
    );
    let partial =
        complete(store.list())?.map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert!(!partial.complete);
    assert_eq!(
        partial
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        ["b.md"]
    );
    let duplicate =
        complete(store.list())?.map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert!(duplicate.complete);
    assert_eq!(
        duplicate
            .files
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        ["a.md", "b.md", "a.md", "b.md"]
    );
    assert_eq!(store.files(), &remote_files());
    Ok(())
}

#[test]
fn unsupported_changes_are_refused_without_side_effects() -> io::Result<()> {
    let record = tombstone("a.md");
    let removed = tombstone("old.md");
    let staged = || {
        [
            Change::stage_removal("a.md", "r1", "key"),
            Change::publish_removal("key", record.clone()),
        ]
    };
    let atomic = || {
        [
            Change::remove_atomic("r1", record.clone()),
            Change::move_to("c.md", "r1", record.clone()),
        ]
    };
    let immediate = MemoryAdapter::new(remote_files(), vec![]);
    let mut batched = MemoryAdapter::new(remote_files(), vec![]);
    batched
        .begin_batch(None)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    let mut journaled = MemoryAdapter::new(remote_files(), vec![]);
    journaled.use_journaled_removals();

    for (mut store, changes) in [
        (immediate, staged()),
        (batched, staged()),
        (journaled, atomic()),
    ] {
        store.seed_tombstones(vec![removed.clone()]);
        let listing = complete(store.list())?;
        for change in changes {
            assert_eq!(
                complete(store.apply(change))?,
                Err(AdapterError::GuardUnavailable)
            );
        }
        let after = complete(store.list())?.map(|listing| listing.files);
        assert_eq!(after, listing.map(|listing| listing.files));
        assert_eq!(store.files(), &remote_files());
        assert_eq!(store.deletion_records(), std::slice::from_ref(&removed));
        assert_eq!(complete(store.staged_removal("key"))?, Ok(None));
    }
    Ok(())
}
