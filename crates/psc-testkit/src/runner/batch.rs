//! Recovery and checkpoint checks for adapters that stage a complete batch.

use psc_adapter::memory::FaultRule;

use super::*;

const DEVICE: &str = "cfe12d45-9a02-430a-8b1c-92a8c167bb01";
const NOTE: &str = "notes/a.md";
const LOCAL: &[u8] = b"local edit";
const REMOTE: &[u8] = b"remote edit";

fn start(root: &std::path::Path, faults: Vec<FaultRule>) -> io::Result<(Device, MemoryAdapter)> {
    let mut remote = MemoryAdapter::new(
        BTreeMap::from([(
            NOTE.into(),
            StoredFile {
                bytes: REMOTE.to_vec(),
                revision: "remote-edit".into(),
            },
        )]),
        faults,
    );
    complete(workspace::open_workspace(
        &mut remote,
        &Settings::default(),
        WORKSPACE_ID,
        APP_ID,
        OffsetDateTime::UNIX_EPOCH,
    ))?
    .map_err(|error| io::Error::other(format!("{error:?}")))?;

    let database = root.join("state.sqlite");
    let mut store =
        StateStore::open(&database, scope(WORKSPACE_ID), DEVICE).map_err(io::Error::other)?;
    store
        .try_sync()
        .and_then(|mut session| {
            session.commit_progress(&Progress {
                index: vec![PathChange::Set {
                    path: NOTE.into(),
                    entry: index_entry(b"base"),
                }],
                bases: vec![PathChange::Set {
                    path: NOTE.into(),
                    entry: BaseEntry {
                        content_hash: content_hash(b"base"),
                        revision: "base".into(),
                    },
                }],
                checkpoint: Some("before-batch".into()),
                last_sync_at: None,
            })
        })
        .map_err(io::Error::other)?;

    let files = FixtureLocal {
        files: BTreeMap::from([(NOTE.into(), LOCAL.to_vec())]),
        faults: MemoryAdapter::new(BTreeMap::new(), Vec::new()),
        staged_removals: BTreeMap::new(),
    };
    let device = Device::new(files, store, database).named("Mac".into(), "macos".into());
    Ok((device, remote))
}

#[test]
fn rejected_batch_keeps_staged_bytes_and_successful_retry_commits_its_checkpoint() -> io::Result<()>
{
    let root = tempfile::tempdir()?;
    let (mut device, mut remote) = start(root.path(), Vec::new())?;
    let before = device.store.snapshot().map_err(io::Error::other)?;
    let metadata = remote.metadata_files().clone();
    remote
        .begin_batch(Some(AdapterError::PreconditionFailed))
        .map_err(adapter_io)?;
    let result = complete(sync_once(
        &mut device,
        &mut remote,
        &Settings::default(),
        OffsetDateTime::UNIX_EPOCH,
        false,
    ))?;
    assert!(matches!(
        result,
        Err(SyncError::Adapter(AdapterError::PreconditionFailed))
    ));
    assert_eq!(
        device.status.last_report().map(|report| report.uploaded),
        Some(0)
    );
    assert_eq!(device.store.snapshot().map_err(io::Error::other)?, before);
    assert_eq!(remote.files().len(), 1);
    assert_eq!(remote.metadata_files(), &metadata);

    let copy_path = lose_all_but_staged_copy(&mut device)?;

    remote.begin_batch(None).map_err(adapter_io)?;
    complete(sync_once(
        &mut device,
        &mut remote,
        &Settings::default(),
        OffsetDateTime::UNIX_EPOCH,
        false,
    ))?
    .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_published_copy(&mut device, &remote, &copy_path)
}

/// Simulates closing and reopening the database and losing the local copy, so
/// the only remaining bytes of the displaced edit are in durable staging.
fn lose_all_but_staged_copy(device: &mut Device) -> io::Result<String> {
    device.store = StateStore::open(&device.database, scope(WORKSPACE_ID), DEVICE)
        .map_err(io::Error::other)?;
    let copy_path = {
        let session = device.store.try_sync().map_err(io::Error::other)?;
        let copies = session.list_conflicts().map_err(io::Error::other)?;
        let [copy] = copies.as_slice() else {
            return Err(invalid("expected one staged copy"));
        };
        assert!(copy.staged);
        assert_eq!(
            session
                .staged_conflict_bytes(copy)
                .map_err(io::Error::other)?,
            LOCAL
        );
        copy.copy_path.clone()
    };
    assert_eq!(
        device.files.files.get(NOTE).map(Vec::as_slice),
        Some(REMOTE)
    );
    assert_eq!(
        device.files.files.remove(&copy_path).as_deref(),
        Some(LOCAL)
    );
    Ok(copy_path)
}

fn assert_published_copy(
    device: &mut Device,
    remote: &MemoryAdapter,
    copy_path: &str,
) -> io::Result<()> {
    let after = device.store.snapshot().map_err(io::Error::other)?;
    assert_eq!(after.checkpoint.as_deref(), Some("memory-batch:2"));
    assert_eq!(
        after
            .bases
            .get(copy_path)
            .map(|base| base.content_hash.as_str()),
        Some(content_hash(LOCAL).as_str())
    );
    assert_eq!(
        remote
            .files()
            .get(copy_path)
            .map(|file| file.bytes.as_slice()),
        Some(LOCAL)
    );
    assert_eq!(
        device.files.files.get(copy_path).map(Vec::as_slice),
        Some(LOCAL)
    );
    let copies = device
        .store
        .try_sync()
        .and_then(|session| session.list_conflicts())
        .map_err(io::Error::other)?;
    assert_eq!(copies.len(), 1);
    assert!(!copies[0].staged);
    Ok(())
}

#[test]
fn an_incomplete_listing_discards_the_batch_including_app_registration() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let (mut device, mut remote) = start(
        root.path(),
        vec![FaultRule {
            id: "partial".into(),
            action: Action::List,
            path: None,
            occurrence: std::num::NonZeroU64::MIN,
            kind: FaultKind::PartialListing {
                omitted_paths: vec![NOTE.into()],
            },
        }],
    )?;
    let before = device.store.snapshot().map_err(io::Error::other)?;
    let metadata = remote.metadata_files().clone();
    remote.begin_batch(None).map_err(adapter_io)?;
    complete(sync_once(
        &mut device,
        &mut remote,
        &Settings::default(),
        OffsetDateTime::UNIX_EPOCH,
        false,
    ))?
    .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert!(
        device
            .status
            .last_report()
            .is_some_and(|report| report.incomplete_listing)
    );
    assert_eq!(device.store.snapshot().map_err(io::Error::other)?, before);
    assert_eq!(remote.metadata_files(), &metadata);
    assert_eq!(device.files.files.get(NOTE).map(Vec::as_slice), Some(LOCAL));
    Ok(())
}

#[test]
fn interruption_after_publication_recovers_the_copy_base_without_another_upload() -> io::Result<()>
{
    let root = tempfile::tempdir()?;
    let (mut device, mut remote) = start(
        root.path(),
        vec![FaultRule {
            id: "checkpoint".into(),
            action: Action::Checkpoint,
            path: None,
            occurrence: std::num::NonZeroU64::MIN,
            kind: FaultKind::CrashProcess,
        }],
    )?;
    let before = device.store.snapshot().map_err(io::Error::other)?;
    remote.begin_batch(None).map_err(adapter_io)?;
    let failure = complete(sync_once(
        &mut device,
        &mut remote,
        &Settings::default(),
        OffsetDateTime::UNIX_EPOCH,
        true,
    ))?;
    assert!(matches!(
        failure,
        Err(SyncError::Adapter(AdapterError::Interrupted))
    ));
    assert_eq!(device.store.snapshot().map_err(io::Error::other)?, before);
    assert_eq!(remote.files().len(), 2);

    device.store = StateStore::open(&device.database, scope(WORKSPACE_ID), DEVICE)
        .map_err(io::Error::other)?;
    let put_attempts = remote.attempts(Action::Put);
    remote.begin_batch(None).map_err(adapter_io)?;
    complete(sync_once(
        &mut device,
        &mut remote,
        &Settings::default(),
        OffsetDateTime::UNIX_EPOCH,
        true,
    ))?
    .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(remote.attempts(Action::Put), put_attempts);
    let after = device.store.snapshot().map_err(io::Error::other)?;
    assert_eq!(after.bases.len(), 2);
    assert_eq!(after.checkpoint.as_deref(), Some("memory-batch:2"));
    Ok(())
}
