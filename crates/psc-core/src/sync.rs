//! Provider-neutral file reconciliation and conflict preservation.

mod conflict;
mod deletion;
mod plan;
mod report;

pub use conflict::ConflictContext;
pub(crate) use conflict::is_conflict_copy;
pub use report::{
    CancellationToken, SyncConflict, SyncEvent, SyncOptions, SyncReport, SyncRun, SyncStatus,
    next_suggested,
};

use conflict::Cycle;
use deletion::{DeletionHistory, recover_removals, timestamp};

use std::collections::{BTreeMap, btree_map::Entry};

use psc_adapter::{
    AdapterError, Applied, Capabilities, Change as StorageChange, DeletionRecord, Listing,
    StorageAdapter, StoredFile, WriteGuard,
};
use psc_state::{
    BaseEntry, ConflictCopy, IndexEntry, PathChange, Progress, Snapshot, StateError, SyncSession,
};

use crate::config::Settings;
use crate::error::PscError;
use crate::scanner::{ContentHash, ScanError, ScanPolicy, ScanResult};
use crate::workspace;

/// Failures before a sync cycle can publish progress.
#[derive(Debug, PartialEq, Eq)]
pub enum SyncError {
    /// Read or write failed on the selected remote route.
    Adapter(AdapterError),
    /// Device-local progress could not be read or committed.
    State(StateError),
    /// The app folder could not be observed.
    Scan(ScanError),
    /// A local file changed after the scan or a guarded install was unavailable.
    LocalChanged,
    /// An observed listing could not be used to reconcile paths safely.
    IncompleteListing,
    /// The installed content does not match the observed remote content.
    ContentMismatch,
    /// A configured transfer policy rejected the file.
    Rejected(PscError),
}

impl From<AdapterError> for SyncError {
    fn from(error: AdapterError) -> Self {
        Self::Adapter(error)
    }
}

impl From<StateError> for SyncError {
    fn from(error: StateError) -> Self {
        Self::State(error)
    }
}

impl From<ScanError> for SyncError {
    fn from(error: ScanError) -> Self {
        Self::Scan(error)
    }
}

/// Device-local content operations supplied by the host or offline runner.
pub trait LocalFiles {
    /// Observe the current eligible paths using the previous index.
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError>;

    /// Read the current bytes of an eligible path, if present.
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError>;

    /// Durably stage the expected local file under a no-overwrite guard.
    ///
    /// The original may disappear only if its bytes match and the staged bytes
    /// are recoverable. Return `LocalChanged` if that guard cannot be enforced.
    fn stage_removal(
        &mut self,
        path: &str,
        expected: &str,
        staging_key: &str,
    ) -> Result<(), SyncError>;

    /// Note what [`Self::stage_removal`] is about to remove, for a list the user can see.
    ///
    /// Called before the file moves, and not for a note that only moved. The default
    /// keeps no list.
    fn record_removal(
        &mut self,
        _staging_key: &str,
        _path: &str,
        _content_hash: &str,
        _record: &DeletionRecord,
    ) -> Result<(), SyncError> {
        Ok(())
    }

    /// Read previously staged local bytes from outside the content scan.
    fn staged_removal(&mut self, staging_key: &str) -> Result<Option<Vec<u8>>, SyncError>;

    /// Verify the staged bytes against their incoming hash before publishing them.
    ///
    /// Require the expected destination hash (or absence) through durable installation.
    /// If the guard cannot be enforced or fails, preserve the destination and return
    /// an error. The engine publishes progress only after this operation succeeds.
    fn install(
        &mut self,
        path: &str,
        expected: Option<&str>,
        bytes: &[u8],
        incoming_hash: &str,
    ) -> Result<IndexEntry, SyncError>;
}

/// Calculate the portable content hash of user bytes.
pub fn content_hash(bytes: &[u8]) -> String {
    ContentHash::of(bytes).into_string()
}

/// Reconcile files with the sync lock held and commit their common progress.
///
/// The adapter is scoped to a single app folder. The cycle uses complete listings and
/// commits a checkpoint supplied by the adapter only after the file operations succeed.
pub async fn sync(
    session: &mut SyncSession<'_>,
    local: &mut impl LocalFiles,
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    run: &mut SyncRun<'_>,
) -> Result<(), SyncError> {
    let progress = run.prepare(session, local, remote, settings).await?;
    session.commit_progress(&progress)?;
    Ok(())
}

/// Apply guarded file operations and prepare the progress to commit with the same lock.
///
/// The offline runner uses this boundary to simulate interruption before the state commit.
async fn reconcile(
    session: &mut SyncSession<'_>,
    local: &mut impl LocalFiles,
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    run: &mut SyncRun<'_>,
    batch: Option<&mut report::BatchProgress>,
) -> Result<Progress, SyncError> {
    run.check()?;
    let context = run.device;
    let app = run.app;
    let control = &run.control;
    let mut previous = session.snapshot()?;
    check_route(&previous, remote)?;
    run.report.unexpected_metadata = workspace::register_app(
        remote,
        settings,
        &previous,
        app,
        context.device_label,
        || control.check(),
    )
    .await?;
    let policy = ScanPolicy::new(settings)?;
    let mut cycle = Cycle {
        session,
        local,
        remote,
        settings,
        context,
        control,
        report: &mut run.report,
        retry_later: &mut run.retry_later,
        batch,
    };
    let recovered = cycle.recover().await?;
    let recovered_removals = recover_removals(&mut cycle, &previous.device_id).await?;
    let recovered_bases = recover_copy_bases(&recovered, &mut previous.bases);
    let (scan, listed) = observe(&mut cycle, &previous).await?;
    if !listed.complete {
        cycle.report.incomplete_listing = true;
        return Ok(Progress {
            index: Vec::new(),
            bases: Vec::new(),
            checkpoint: previous.checkpoint,
            last_sync_at: None,
        });
    }
    run.observed.clone_from(&listed.checkpoint);
    let history = read_history(&mut cycle, &previous).await?;
    let now = timestamp(context.now)?;
    let progress = next_progress(recovered_bases, &listed, &previous, &now);
    let sources = plan::Sources {
        policy: &policy,
        scan: &scan,
        listed: &listed,
        previous: &previous,
        history: &history,
        conflicts: &recovered,
        removals: &recovered_removals,
        now: &now,
    };
    let progress = plan::apply(&mut cycle, &sources, progress).await?;
    settle(&mut cycle, history).await?;
    publish(&mut cycle, &mut previous, progress, app, &now).await
}

async fn read_history(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    previous: &Snapshot,
) -> Result<DeletionHistory, SyncError> {
    let history = DeletionHistory::read(
        cycle.remote.tombstones().await?,
        previous.last_sync_at.as_deref(),
        cycle.context.now,
        cycle.settings,
    )?;
    cycle.check()?;
    Ok(history)
}

/// The checkpoint to commit if every planned operation succeeds.
fn next_progress(
    bases: Vec<PathChange<BaseEntry>>,
    listed: &Listing,
    previous: &Snapshot,
    now: &str,
) -> Progress {
    Progress {
        index: Vec::new(),
        bases,
        checkpoint: listed
            .checkpoint
            .clone()
            .or_else(|| previous.checkpoint.clone()),
        last_sync_at: Some(now.into()),
    }
}

/// Report a stale reconcile and drop tombstones past their retention.
async fn settle(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    history: DeletionHistory,
) -> Result<(), SyncError> {
    cycle.check()?;
    cycle.report.stale_full_reconcile = history.stale;
    let control = cycle.control;
    history
        .forget_expired(cycle.remote, || control.check())
        .await
}

fn check_route(previous: &Snapshot, remote: &impl StorageAdapter) -> Result<(), SyncError> {
    if let (Some(expected_route), Some(requested_route)) =
        (previous.route.as_deref(), remote.route_id())
        && expected_route != requested_route
    {
        return Err(StateError::RouteMismatch {
            expected_route: expected_route.into(),
            requested_route: requested_route.into(),
        }
        .into());
    }
    Ok(())
}

/// Scan the app folder, then list the remote, recording what neither side can offer.
async fn observe(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    previous: &Snapshot,
) -> Result<(ScanResult, Listing), SyncError> {
    let observed = cycle.local.scan(&previous.index, cycle.settings)?;
    cycle.check()?;
    cycle
        .report
        .unsupported_files
        .clone_from(&observed.unsupported);
    let listed = match cycle.remote.list().await {
        Err(AdapterError::LostCursor) => cycle.remote.list().await?,
        result => result?,
    };
    cycle.check()?;
    cycle
        .report
        .unavailable_files
        .clone_from(&listed.unavailable);
    Ok((observed, listed))
}

/// Record the copies shared in this cycle and this device's status.
async fn publish(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    previous: &mut Snapshot,
    mut progress: Progress,
    app: &workspace::AppProfile<'_>,
    now: &str,
) -> Result<Progress, SyncError> {
    // Copies published in this cycle were absent from the scan. Record their
    // shared versions too, with any newer per-path changes taking precedence.
    let mut new_copy_bases =
        recover_copy_bases(&cycle.session.list_conflicts()?, &mut previous.bases);
    if let Some(batch) = &cycle.batch {
        new_copy_bases.extend(recover_copy_bases(
            &batch.outgoing_conflicts,
            &mut previous.bases,
        ));
    }
    new_copy_bases.append(&mut progress.bases);
    progress.bases = new_copy_bases;
    let shared_changes = cycle.report.uploaded
        + cycle.report.downloaded
        + cycle.report.deleted
        + cycle.report.renamed
        > 0;
    let control = cycle.control;
    workspace::publish_device(
        cycle.remote,
        cycle.settings,
        previous,
        app,
        cycle.context.device_label,
        if shared_changes {
            workspace::LastSync::Shared(now)
        } else {
            workspace::LastSync::Idle(now)
        },
        || control.check(),
    )
    .await?;
    cycle.check()?;
    // Routes without a batch save this checkpoint directly.
    if *cycle.retry_later {
        progress.checkpoint.clone_from(&previous.checkpoint);
    }
    Ok(progress)
}

fn recover_copy_bases(
    conflicts: &[ConflictCopy],
    known: &mut BTreeMap<String, BaseEntry>,
) -> Vec<PathChange<BaseEntry>> {
    let mut changes = Vec::new();
    for conflict in conflicts {
        if let Some(revision) = &conflict.copy_revision
            && let Entry::Vacant(slot) = known.entry(conflict.copy_path.clone())
        {
            let entry = BaseEntry {
                content_hash: conflict.content_hash.clone(),
                revision: revision.clone(),
            };
            slot.insert(entry.clone());
            changes.push(PathChange::Set {
                path: conflict.copy_path.clone(),
                entry,
            });
        }
    }
    changes
}

struct ObservedRemote {
    entry: BaseEntry,
    bytes: Option<Vec<u8>>,
}

impl From<StoredFile> for ObservedRemote {
    fn from(file: StoredFile) -> Self {
        Self {
            entry: BaseEntry {
                content_hash: content_hash(&file.bytes),
                revision: file.revision,
            },
            bytes: Some(file.bytes),
        }
    }
}

enum Change<'a> {
    Common(&'a IndexEntry, BaseEntry),
    Download {
        expected: Option<&'a str>,
        file: ObservedRemote,
    },
    Upload {
        local: &'a IndexEntry,
        revision: Option<String>,
    },
    Conflict(&'a IndexEntry),
    Deferred,
}

fn classify<'a>(
    local: Option<&'a IndexEntry>,
    remote: Option<ObservedRemote>,
    base: Option<&BaseEntry>,
) -> Change<'a> {
    match (local, remote, base) {
        (Some(local), Some(remote), _) if local.content_hash == remote.entry.content_hash => {
            Change::Common(local, remote.entry)
        }
        (Some(local), Some(file), Some(base)) if local.content_hash == base.content_hash => {
            Change::Download {
                expected: Some(&local.content_hash),
                file,
            }
        }
        (Some(local), Some(remote), Some(base))
            if remote.entry.content_hash == base.content_hash =>
        {
            Change::Upload {
                local,
                revision: Some(remote.entry.revision),
            }
        }
        (Some(local), Some(_), _) => Change::Conflict(local),
        (None, Some(file), _) => Change::Download {
            expected: None,
            file,
        },
        // Absent remotely: new here, or edited since it was last shared. Either way
        // the local bytes exist nowhere else, so create them.
        (Some(local), None, base)
            if base.is_none_or(|base| local.content_hash != base.content_hash) =>
        {
            Change::Upload {
                local,
                revision: None,
            }
        }
        _ => Change::Deferred,
    }
}

struct Upload<'a> {
    path: &'a str,
    entry: &'a IndexEntry,
    revision: Option<String>,
    base: Option<&'a BaseEntry>,
}

async fn upload(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    pending: Upload<'_>,
) -> Result<(), SyncError> {
    let Upload {
        path,
        entry,
        mut revision,
        base,
    } = pending;
    let guards_replacement = cycle.remote.capabilities() != Capabilities::CreateOnly;
    let mut retries = cycle.settings.max_retries;
    loop {
        cycle.check()?;
        if revision.is_some() && !guards_replacement {
            return preserve(cycle, progress, path, entry).await;
        }
        if let Some(revision) = put(cycle, path, entry, revision.as_deref()).await? {
            cycle.report.uploaded += 1;
            let remote = BaseEntry {
                content_hash: entry.content_hash.clone(),
                revision,
            };
            record(progress, path, entry, remote);
            return Ok(());
        }
        let fresh = cycle.remote.get(path).await?.map(ObservedRemote::from);
        match classify(Some(entry), fresh, base) {
            Change::Common(local, remote) => {
                record(progress, path, local, remote);
                return Ok(());
            }
            Change::Download { expected, file } => {
                if let Some((local, remote)) = cycle.download(path, expected, file).await? {
                    record(progress, path, &local, remote);
                }
                return Ok(());
            }
            Change::Conflict(entry) => {
                return preserve(cycle, progress, path, entry).await;
            }
            Change::Upload {
                revision: fresh, ..
            } if retries > 0 => {
                retries -= 1;
                revision = fresh;
            }
            Change::Upload { .. } | Change::Deferred => {
                return Err(AdapterError::PreconditionFailed.into());
            }
        }
    }
}

/// Keep the local version as a conflict copy and record whatever replaced the original.
async fn preserve(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    path: &str,
    entry: &IndexEntry,
) -> Result<(), SyncError> {
    if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
        record(progress, path, &local, remote);
    }
    Ok(())
}

/// Write the unchanged local bytes once. `None` means the remote guard refused them.
async fn put(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    path: &str,
    entry: &IndexEntry,
    revision: Option<&str>,
) -> Result<Option<String>, SyncError> {
    let bytes = cycle.local.read(path)?.ok_or(SyncError::LocalChanged)?;
    check_size(path, bytes.len() as u64, cycle.settings.max_file_size_bytes)?;
    if !ContentHash::of(&bytes).matches(&entry.content_hash) {
        return Err(SyncError::LocalChanged);
    }
    let guard = revision.map_or(WriteGuard::Missing, WriteGuard::Match);
    cycle.check()?;
    let change = StorageChange::put(path, bytes, guard);
    match cycle.remote.apply(change).await.and_then(Applied::revision) {
        Ok(revision) => Ok(Some(revision)),
        Err(AdapterError::PreconditionFailed) => Ok(None),
        Err(other) => Err(other.into()),
    }
}

fn check_size(path: &str, size_bytes: u64, max_bytes: u64) -> Result<(), SyncError> {
    if size_bytes > max_bytes {
        return Err(SyncError::Rejected(PscError::FileTooLarge {
            path: path.into(),
            size_bytes,
            max_bytes,
        }));
    }
    Ok(())
}

fn record(progress: &mut Progress, path: &str, local: &IndexEntry, remote: BaseEntry) {
    progress.index.push(PathChange::Set {
        path: path.into(),
        entry: local.clone(),
    });
    progress.bases.push(PathChange::Set {
        path: path.into(),
        entry: remote,
    });
}
