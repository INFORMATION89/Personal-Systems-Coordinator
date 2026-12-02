//! Provider-neutral file reconciliation and conflict preservation.

mod conflict;
mod deletion;
mod report;

pub use conflict::ConflictContext;
pub use report::{
    CancellationToken, ConflictPaths, SyncEvent, SyncOptions, SyncReport, SyncRun, SyncStatus,
};

use conflict::Cycle;
use deletion::{
    DeletionHistory, Removal, apply_removals, forget_path, recover_removals, require_approval,
    timestamp,
};

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use psc_adapter::{AdapterError, DeletionRecord, StorageAdapter, StoredFile, WriteGuard};
use psc_state::{
    BaseEntry, ConflictCopy, IndexEntry, PathChange, Progress, StateError, SyncSession,
};
use sha2::{Digest, Sha256};

use crate::config::Settings;
use crate::error::PscError;
use crate::scanner::{ScanError, ScanPolicy, ScanResult, format_hash, is_excluded};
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
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format_hash(hasher)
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
    run.check()?;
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
    if batch.is_some() && !remote.capabilities().atomic_removal {
        return Err(AdapterError::GuardUnavailable.into());
    }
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
        batch,
    };
    let recovered = cycle.recover().await?;
    let recovered_removals = recover_removals(&mut cycle, &previous.device_id).await?;
    let blocked: BTreeSet<_> = recovered
        .iter()
        .filter(|entry| !entry.outgoing || entry.staged)
        .flat_map(|entry| [entry.path.as_str(), entry.copy_path.as_str()])
        .collect();
    let recovered_bases = recover_copy_bases(&recovered, &mut previous.bases);
    let observed = cycle.local.scan(&previous.index, settings)?;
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
    if !listed.complete {
        cycle.report.incomplete_listing = true;
        return Ok(Progress {
            index: Vec::new(),
            bases: Vec::new(),
            checkpoint: previous.checkpoint,
            last_sync_at: None,
        });
    }
    cycle
        .report
        .unavailable_files
        .clone_from(&listed.unavailable);
    let unavailable: BTreeSet<_> = listed.unavailable.iter().cloned().collect();
    let history = DeletionHistory::read(
        cycle.remote.tombstones().await?,
        previous.last_sync_at.as_deref(),
        context.now,
        settings,
    )?;
    cycle.check()?;
    let now = timestamp(context.now)?;

    let mut revisions = BTreeMap::new();
    for file in &listed.files {
        if policy.accepts(&file.path)
            && revisions
                .insert(file.path.as_str(), file.revision.as_str())
                .is_some_and(|prior| prior != file.revision)
        {
            return Err(SyncError::IncompleteListing);
        }
    }
    let deferred: BTreeSet<_> = observed.deferred.iter().map(String::as_str).collect();
    let paths: BTreeSet<_> = observed
        .index
        .keys()
        .map(String::as_str)
        .chain(revisions.keys().copied())
        .chain(previous.bases.keys().map(String::as_str))
        .filter(|path| {
            policy.accepts(path)
                && !deferred.contains(path)
                && !blocked.contains(*path)
                && !recovered_removals.pending.contains(*path)
                && !is_excluded(path, &unavailable)
        })
        .collect();
    let capabilities = cycle.remote.capabilities();
    let mut moved_paths = BTreeSet::new();
    let mut moves = Vec::new();
    if capabilities.server_side_move && capabilities.atomic_removal && !history.stale {
        for rename in &observed.renames {
            let (from, to) = (rename.from.as_str(), rename.to.as_str());
            if paths.contains(from)
                && paths.contains(to)
                && !revisions.contains_key(to)
                && !previous.bases.contains_key(to)
                && let (Some(base), Some(entry)) =
                    (previous.bases.get(from), observed.index.get(to))
                && base.content_hash == entry.content_hash
                && revisions
                    .get(from)
                    .is_some_and(|revision| *revision == base.revision)
            {
                moves.push((from, to, entry, base));
                moved_paths.extend([from, to]);
            }
        }
    }
    let mut progress = Progress {
        index: Vec::new(),
        bases: recovered_bases,
        checkpoint: listed.checkpoint.or_else(|| previous.checkpoint.clone()),
        last_sync_at: Some(now.clone()),
    };
    let mut uploads = Vec::new();
    let mut downloads = Vec::new();
    let mut conflicts = Vec::new();
    let mut removals = Vec::new();
    let missing: BTreeSet<_> = observed.missing.iter().map(String::as_str).collect();
    let total_files = paths
        .iter()
        .filter(|path| observed.index.contains_key(**path) || revisions.contains_key(**path))
        .count();
    for path in paths {
        cycle.check()?;
        if moved_paths.contains(path) {
            continue;
        }
        let local_entry = observed.index.get(path);
        let base = previous.bases.get(path);
        let remote_file = match (revisions.get(path), base) {
            (None, _) => None,
            (Some(&revision), Some(base))
                if revision == base.revision
                    && !recovered_removals.recreated.contains(path)
                    && (!history.stale || local_entry.is_some()) =>
            {
                Some(ObservedRemote {
                    entry: base.clone(),
                    bytes: None,
                })
            }
            (Some(_), _) => cycle.remote.get(path).await?.map(ObservedRemote::from),
        };
        if let Some(base) = base {
            let tombstone = history.matching(path, base);
            match (local_entry, &remote_file) {
                (None, Some(remote))
                    if !history.stale
                        && !recovered_removals.recreated.contains(path)
                        && remote.entry.content_hash == base.content_hash =>
                {
                    if missing.contains(path) {
                        removals.push(Removal::Outgoing {
                            path,
                            current: remote.entry.clone(),
                        });
                    }
                    continue;
                }
                (Some(local), None)
                    if history.stale
                        || tombstone.is_some()
                        || recovered_removals.recreated.contains(path) =>
                {
                    if !history.stale
                        && !recovered_removals.recreated.contains(path)
                        && local.content_hash == base.content_hash
                        && let Some(record) = tombstone
                    {
                        removals.push(Removal::Incoming {
                            path,
                            local,
                            record,
                        });
                    } else {
                        check_size(path, local.size_bytes, settings.max_file_size_bytes)?;
                        uploads.push(Upload {
                            path,
                            entry: local,
                            revision: None,
                            base: Some(base),
                        });
                    }
                    continue;
                }
                (None, None)
                    if tombstone.is_some() || recovered_removals.completed.contains(path) =>
                {
                    forget_path(&mut progress, path);
                    continue;
                }
                _ => {}
            }
        }
        match classify(local_entry, remote_file, base) {
            Change::Common(local, remote) => record(&mut progress, path, local, remote),
            Change::Download { expected, file } => downloads.push((path, expected, file)),
            Change::Upload { local, revision } => {
                check_size(path, local.size_bytes, settings.max_file_size_bytes)?;
                uploads.push(Upload {
                    path,
                    entry: local,
                    revision,
                    base,
                });
            }
            Change::Conflict(entry) => conflicts.push((path, entry)),
            Change::Deferred => {}
        }
    }

    cycle.check()?;
    require_approval(&mut cycle, &removals, total_files)?;
    for (path, expected, file) in downloads {
        if let Some((local, remote)) = cycle.download(path, expected, file).await? {
            record(&mut progress, path, &local, remote);
        }
    }
    for (path, entry) in conflicts {
        if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
            record(&mut progress, path, &local, remote);
        }
    }
    for pending in uploads {
        upload(&mut cycle, &mut progress, pending).await?;
    }
    for (from, to, entry, base) in moves {
        cycle.check()?;
        if cycle.local.read(from)?.is_some()
            || cycle
                .local
                .read(to)?
                .is_none_or(|bytes| content_hash(&bytes) != entry.content_hash)
        {
            return Err(SyncError::LocalChanged);
        }
        let revision = cycle
            .remote
            .move_with_tombstone(
                to,
                &base.revision,
                DeletionRecord {
                    path: from.into(),
                    content_hash: base.content_hash.clone(),
                    deleted_at: now.clone(),
                    device_id: previous.device_id.clone(),
                },
            )
            .await?;
        cycle.report.renamed += 1;
        forget_path(&mut progress, from);
        record(
            &mut progress,
            to,
            entry,
            BaseEntry {
                content_hash: entry.content_hash.clone(),
                revision,
            },
        );
    }
    apply_removals(
        &mut cycle,
        &mut progress,
        removals,
        &previous.device_id,
        &now,
    )
    .await?;
    cycle.check()?;
    cycle.report.stale_full_reconcile = history.stale;
    history
        .forget_expired(cycle.remote, || control.check())
        .await?;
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
    workspace::publish_device(
        cycle.remote,
        settings,
        &previous,
        app,
        context.device_label,
        &now,
        || control.check(),
    )
    .await?;
    cycle.check()?;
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
        (Some(local), None, None) => Change::Upload {
            local,
            revision: None,
        },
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
    let capabilities = cycle.remote.capabilities();
    if !capabilities.conditional_write && !capabilities.create_if_absent {
        return Err(AdapterError::GuardUnavailable.into());
    }
    let mut retries = cycle.settings.max_retries;
    loop {
        cycle.check()?;
        if revision.is_some() && !capabilities.conditional_write {
            if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
                record(progress, path, &local, remote);
            }
            return Ok(());
        }
        let bytes = cycle.local.read(path)?.ok_or(SyncError::LocalChanged)?;
        check_size(path, bytes.len() as u64, cycle.settings.max_file_size_bytes)?;
        if content_hash(&bytes) != entry.content_hash {
            return Err(SyncError::LocalChanged);
        }
        let guard = revision
            .as_deref()
            .map_or(WriteGuard::Missing, WriteGuard::Match);
        cycle.check()?;
        match cycle.remote.put(path, bytes, guard).await {
            Ok(revision) => {
                cycle.report.uploaded += 1;
                record(
                    progress,
                    path,
                    entry,
                    BaseEntry {
                        content_hash: entry.content_hash.clone(),
                        revision,
                    },
                );
                return Ok(());
            }
            Err(AdapterError::PreconditionFailed) => {}
            Err(other) => return Err(other.into()),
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
                if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
                    record(progress, path, &local, remote);
                }
                return Ok(());
            }
            Change::Upload {
                revision: fresh, ..
            } if retries > 0 => {
                retries -= 1;
                revision = fresh;
            }
            _ => return Err(AdapterError::PreconditionFailed.into()),
        }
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
