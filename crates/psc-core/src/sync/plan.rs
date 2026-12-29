//! Per-path planning of one complete observation, and the order the plan is applied.

use std::collections::{BTreeMap, BTreeSet};

use psc_adapter::{
    Applied, Change as StorageChange, DeletionRecord, ListedFile, Listing, StorageAdapter,
};
use psc_state::{BaseEntry, ConflictCopy, IndexEntry, Progress, Snapshot};

use super::conflict::Cycle;
use super::deletion::{
    DeletionHistory, RecoveredRemovals, Removal, apply_removals, forget_path, require_approval,
};
use super::{
    Change, LocalFiles, ObservedRemote, SyncError, Upload, check_size, classify, record, upload,
};
use crate::scanner::{ContentHash, ScanPolicy, ScanResult, is_excluded};

/// Everything one cycle observed before deciding what to change.
pub(super) struct Sources<'a> {
    pub(super) policy: &'a ScanPolicy<'a>,
    pub(super) scan: &'a ScanResult,
    pub(super) listed: &'a Listing,
    pub(super) previous: &'a Snapshot,
    pub(super) history: &'a DeletionHistory,
    pub(super) conflicts: &'a [ConflictCopy],
    pub(super) removals: &'a RecoveredRemovals,
    pub(super) now: &'a str,
}

/// Plan every eligible path, then apply the plan. Nothing is written until all paths are classified.
pub(super) async fn apply(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    sources: &Sources<'_>,
    progress: Progress,
) -> Result<Progress, SyncError> {
    let revisions = remote_revisions(&sources.listed.files, sources.policy)?;
    let paths = eligible_paths(sources, &revisions);
    let moves = if cycle.remote.capabilities().removes_atomically() && !sources.history.stale {
        detect_moves(sources, &revisions, &paths)
    } else {
        Vec::new()
    };
    let moved_paths: BTreeSet<_> = moves.iter().flat_map(|mv| [mv.from, mv.to]).collect();
    let total_files = paths
        .iter()
        .filter(|path| sources.scan.index.contains_key(**path) || revisions.contains_key(**path))
        .filter(|path| !cycle.settings.in_extra_folder(path))
        .count();
    let observation = Observation {
        sources,
        revisions,
        missing: sources.scan.missing.iter().map(String::as_str).collect(),
        max_file_size_bytes: cycle.settings.max_file_size_bytes,
    };
    let mut plan = Plan {
        progress,
        uploads: Vec::new(),
        downloads: Vec::new(),
        conflicts: Vec::new(),
        removals: Vec::new(),
    };
    for path in paths {
        cycle.check()?;
        if moved_paths.contains(path) {
            continue;
        }
        plan.path(cycle, &observation, path).await?;
    }
    cycle.check()?;
    if cfg!(windows) {
        plan.hold_taken_names(&observation.revisions);
    }
    // A route without atomic removal cannot tell a move from a delete and a create.
    if cycle.remote.capabilities().removes_atomically() {
        plan.match_moved(sources);
    }
    require_approval(cycle, &plan.removals, total_files)?;
    plan.execute(cycle, moves, sources).await
}

/// One revision per accepted path. Disagreeing duplicates make the listing unusable.
fn remote_revisions<'a>(
    files: &'a [ListedFile],
    policy: &ScanPolicy,
) -> Result<BTreeMap<&'a str, &'a str>, SyncError> {
    let mut revisions = BTreeMap::new();
    for file in files {
        if policy.accepts(&file.path)
            && revisions
                .insert(file.path.as_str(), file.revision.as_str())
                .is_some_and(|prior| prior != file.revision)
        {
            return Err(SyncError::IncompleteListing);
        }
    }
    Ok(revisions)
}

/// Paths from either side or the common base that this cycle may act on.
fn eligible_paths<'a>(
    sources: &Sources<'a>,
    revisions: &BTreeMap<&'a str, &'a str>,
) -> BTreeSet<&'a str> {
    // A path with an unfinished conflict copy waits for that copy.
    let blocked: BTreeSet<_> = sources
        .conflicts
        .iter()
        .filter(|entry| !entry.outgoing || entry.staged)
        .flat_map(|entry| [entry.path.as_str(), entry.copy_path.as_str()])
        .collect();
    let deferred: BTreeSet<_> = sources.scan.deferred.iter().map(String::as_str).collect();
    let unavailable: BTreeSet<_> = sources.listed.unavailable.iter().cloned().collect();
    sources
        .scan
        .index
        .keys()
        .map(String::as_str)
        .chain(revisions.keys().copied())
        .chain(sources.previous.bases.keys().map(String::as_str))
        .filter(|path| {
            sources.policy.accepts(path)
                && !deferred.contains(path)
                && !blocked.contains(*path)
                && !sources.removals.pending.contains(*path)
                && !is_excluded(path, &unavailable)
        })
        .collect()
}

struct Move<'a> {
    from: &'a str,
    to: &'a str,
    entry: &'a IndexEntry,
    base: &'a BaseEntry,
}

/// Renames whose source is unchanged remotely and whose destination is new to both sides.
fn detect_moves<'a>(
    sources: &Sources<'a>,
    revisions: &BTreeMap<&str, &str>,
    paths: &BTreeSet<&str>,
) -> Vec<Move<'a>> {
    let bases = &sources.previous.bases;
    let mut moves = Vec::new();
    for rename in &sources.scan.renames {
        let (from, to) = (rename.from.as_str(), rename.to.as_str());
        if paths.contains(from)
            && paths.contains(to)
            && !revisions.contains_key(to)
            && !bases.contains_key(to)
            && let (Some(base), Some(entry)) = (bases.get(from), sources.scan.index.get(to))
            && base.content_hash == entry.content_hash
            && revisions
                .get(from)
                .is_some_and(|revision| *revision == base.revision)
        {
            moves.push(Move {
                from,
                to,
                entry,
                base,
            });
        }
    }
    moves
}

struct Observation<'a, 'b> {
    sources: &'b Sources<'a>,
    revisions: BTreeMap<&'a str, &'a str>,
    missing: BTreeSet<&'a str>,
    max_file_size_bytes: u64,
}

struct Plan<'a> {
    progress: Progress,
    uploads: Vec<Upload<'a>>,
    downloads: Vec<(&'a str, Option<&'a str>, ObservedRemote)>,
    conflicts: Vec<(&'a str, &'a IndexEntry)>,
    removals: Vec<Removal<'a>>,
}

impl<'a> Plan<'a> {
    async fn path(
        &mut self,
        cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
        observed: &Observation<'a, '_>,
        path: &'a str,
    ) -> Result<(), SyncError> {
        let sources = observed.sources;
        let local_entry = sources.scan.index.get(path);
        let base = sources.previous.bases.get(path);
        let remote_file = match (observed.revisions.get(path), base) {
            (None, _) => None,
            (Some(&revision), Some(base))
                if revision == base.revision
                    && !sources.removals.recreated.contains(path)
                    && (!sources.history.stale || local_entry.is_some()) =>
            {
                Some(ObservedRemote {
                    entry: base.clone(),
                    bytes: None,
                })
            }
            (Some(_), _) => cycle.remote.get(path).await?.map(ObservedRemote::from),
        };
        if let Some(base) = base
            && self.deletion(observed, path, remote_file.as_ref(), base)?
        {
            return Ok(());
        }
        match classify(local_entry, remote_file, base) {
            Change::Common(local, remote) => record(&mut self.progress, path, local, remote),
            Change::Download { expected, file } => self.downloads.push((path, expected, file)),
            Change::Upload { local, revision } => self.upload(
                observed,
                Upload {
                    path,
                    entry: local,
                    revision,
                    base,
                },
            )?,
            Change::Conflict(entry) => self.conflicts.push((path, entry)),
            // An unchanged copy whose remote vanished without a deletion record is
            // kept, and reported so the host can tell the user.
            Change::Deferred if local_entry.is_some() => {
                cycle.report.unavailable_files.push(path.into());
            }
            Change::Deferred => {}
        }
        Ok(())
    }

    /// Settle a previously shared path that one side no longer has.
    /// `false` leaves the path to content classification.
    fn deletion(
        &mut self,
        observed: &Observation<'a, '_>,
        path: &'a str,
        remote: Option<&ObservedRemote>,
        base: &'a BaseEntry,
    ) -> Result<bool, SyncError> {
        let sources = observed.sources;
        let stale = sources.history.stale;
        let recreated = sources.removals.recreated.contains(path);
        let tombstone = sources.history.matching(path, base);
        match (sources.scan.index.get(path), remote) {
            (None, Some(remote))
                if !stale && !recreated && remote.entry.content_hash == base.content_hash =>
            {
                if observed.missing.contains(path) {
                    self.removals.push(Removal::Outgoing {
                        path,
                        current: remote.entry.clone(),
                    });
                }
            }
            (Some(local), None) if stale || tombstone.is_some() || recreated => {
                let unchanged = !stale && !recreated && local.content_hash == base.content_hash;
                if let Some(record) = tombstone.filter(|_| unchanged) {
                    self.removals.push(Removal::Incoming {
                        path,
                        local,
                        record,
                        moved_to: None,
                    });
                } else {
                    self.upload(
                        observed,
                        Upload {
                            path,
                            entry: local,
                            revision: None,
                            base: Some(base),
                        },
                    )?;
                }
            }
            (None, None) if tombstone.is_some() || sources.removals.completed.contains(path) => {
                forget_path(&mut self.progress, path);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn upload(
        &mut self,
        observed: &Observation<'a, '_>,
        pending: Upload<'a>,
    ) -> Result<(), SyncError> {
        check_size(
            pending.path,
            pending.entry.size_bytes,
            observed.max_file_size_bytes,
        )?;
        self.uploads.push(pending);
        Ok(())
    }

    /// Do not upload a second capitalisation of a name the workspace keeps: a Windows
    /// device could not hold both. The file stays local until the names agree.
    fn hold_taken_names(&mut self, revisions: &BTreeMap<&str, &str>) {
        let removed: BTreeSet<_> = self.removals.iter().map(Removal::path).collect();
        let kept: BTreeSet<_> = revisions
            .keys()
            .filter(|path| !removed.contains(**path))
            .map(|path| folded(path))
            .collect();
        self.uploads.retain(|pending| {
            revisions.contains_key(pending.path) || !kept.contains(&folded(pending.path))
        });
    }

    /// Pair each incoming removal with at most one plain new download of the same
    /// bytes. Empty files never match.
    fn match_moved(&mut self, sources: &Sources<'_>) {
        let mut arrivals: BTreeMap<(&str, &str), Vec<&'a str>> = BTreeMap::new();
        for (path, expected, file) in self.downloads.iter().rev() {
            if expected.is_none()
                && !sources.scan.index.contains_key(*path)
                && !sources.previous.bases.contains_key(*path)
            {
                arrivals
                    .entry((&file.entry.revision, &file.entry.content_hash))
                    .or_default()
                    .push(path);
            }
        }
        // A change of capitalisation on Windows removes the old name before the new
        // one is written, so the new one cannot be checked first.
        let written: BTreeSet<_> = if cfg!(windows) {
            self.downloads
                .iter()
                .map(|(path, ..)| folded(path))
                .chain(self.uploads.iter().map(|pending| folded(pending.path)))
                .collect()
        } else {
            BTreeSet::new()
        };
        for removal in &mut self.removals {
            if let Removal::Incoming {
                path,
                local,
                moved_to,
                ..
            } = removal
                && local.size_bytes > 0
                && !written.contains(&folded(path))
                && let Some(base) = sources.previous.bases.get(*path)
            {
                *moved_to = arrivals
                    .get_mut(&(base.revision.as_str(), base.content_hash.as_str()))
                    .and_then(Vec::pop);
            }
        }
    }

    /// On Windows, split off the removals that free a name this cycle writes under
    /// another capitalisation. Elsewhere nothing is split off.
    fn removals_freeing_names(&mut self) -> Vec<Removal<'a>> {
        if !cfg!(windows) {
            return Vec::new();
        }
        let written: BTreeSet<_> = self
            .downloads
            .iter()
            .map(|(path, ..)| folded(path))
            .chain(self.uploads.iter().map(|pending| folded(pending.path)))
            .collect();
        let (first, last) = std::mem::take(&mut self.removals)
            .into_iter()
            .partition(|removal| written.contains(&folded(removal.path())));
        self.removals = last;
        first
    }

    /// Apply in a fixed order: downloads, conflicts, uploads, moves, then removals.
    /// A change of capitalisation first removes the old spelling.
    async fn execute(
        mut self,
        cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
        moves: Vec<Move<'a>>,
        sources: &Sources<'_>,
    ) -> Result<Progress, SyncError> {
        let first = self.removals_freeing_names();
        apply_removals(
            cycle,
            &mut self.progress,
            first,
            &sources.previous.device_id,
            sources.now,
        )
        .await?;
        for (path, expected, file) in self.downloads {
            if let Some((local, remote)) = cycle.download(path, expected, file).await? {
                record(&mut self.progress, path, &local, remote);
            }
        }
        for (path, entry) in self.conflicts {
            if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
                record(&mut self.progress, path, &local, remote);
            }
        }
        for pending in self.uploads {
            upload(cycle, &mut self.progress, pending).await?;
        }
        for pending in moves {
            apply_move(cycle, &mut self.progress, pending, sources).await?;
        }
        apply_removals(
            cycle,
            &mut self.progress,
            self.removals,
            &sources.previous.device_id,
            sources.now,
        )
        .await?;
        Ok(self.progress)
    }
}

/// The name as Windows compares it.
fn folded(path: &str) -> String {
    path.to_lowercase()
}

async fn apply_move(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    pending: Move<'_>,
    sources: &Sources<'_>,
) -> Result<(), SyncError> {
    let Move {
        from,
        to,
        entry,
        base,
    } = pending;
    cycle.check()?;
    if cycle.local.read(from)?.is_some()
        || cycle
            .local
            .read(to)?
            .is_none_or(|bytes| !ContentHash::of(&bytes).matches(&entry.content_hash))
    {
        return Err(SyncError::LocalChanged);
    }
    let tombstone = DeletionRecord {
        path: from.into(),
        content_hash: base.content_hash.clone(),
        deleted_at: sources.now.into(),
        device_id: sources.previous.device_id.clone(),
        ..Default::default()
    };
    let change = StorageChange::move_to(to, &base.revision, tombstone);
    let revision = cycle
        .remote
        .apply(change)
        .await
        .and_then(Applied::revision)?;
    cycle.report.renamed += 1;
    forget_path(progress, from);
    let remote = BaseEntry {
        content_hash: entry.content_hash.clone(),
        revision,
    };
    record(progress, to, entry, remote);
    Ok(())
}
