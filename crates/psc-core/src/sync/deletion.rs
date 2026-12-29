//! Explicit deletion evidence and approval of guarded removals.

use std::collections::BTreeSet;

use psc_adapter::{AdapterError, Change, DeletionRecord, StorageAdapter, StoredFile};
use psc_state::{
    BaseEntry, DeletionStage, IndexEntry, PathChange, PendingFileOperation, Progress, StateError,
};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, SignedDuration, UtcOffset, format_description::well_known::Rfc3339};

use super::conflict::Cycle;
use super::{LocalFiles, SyncError, content_hash};
use crate::config::Settings;
use crate::error::PscError;
use crate::scanner::ContentHash;

pub(super) struct DeletionHistory {
    active: Vec<DeletionRecord>,
    expired: Vec<DeletionRecord>,
    pub(super) stale: bool,
}

impl DeletionHistory {
    pub(super) fn read(
        records: Vec<DeletionRecord>,
        last_sync_at: Option<&str>,
        now: OffsetDateTime,
        settings: &Settings,
    ) -> Result<Self, SyncError> {
        let last_sync = last_sync_at.map(parse_timestamp).transpose()?;
        let retention = SignedDuration::days(i64::from(settings.tombstone_retention_days));
        // A cycle stamps its deletions when it starts and publishes them later, and
        // device clocks differ, so a record can look slightly older than our last sync.
        let overlap = SignedDuration::seconds(
            i64::try_from(settings.tombstone_overlap_seconds).unwrap_or(i64::MAX),
        );
        let mut history = Self {
            active: Vec::new(),
            expired: Vec::new(),
            stale: last_sync.is_some_and(|last| now - last > retention),
        };
        for record in records {
            let deleted_at = parse_timestamp(&record.deleted_at)?;
            if now - deleted_at > retention {
                history.expired.push(record);
            } else if last_sync.is_none_or(|last| last - deleted_at <= overlap) {
                history.active.push(record);
            }
        }
        Ok(history)
    }

    /// The newest active record for these bytes. A note restored unchanged and
    /// deleted again leaves the earlier record behind.
    pub(super) fn matching(&self, path: &str, base: &BaseEntry) -> Option<&DeletionRecord> {
        self.active
            .iter()
            .filter(|record| record.path == path && record.content_hash == base.content_hash)
            .max_by_key(|record| parse_timestamp(&record.deleted_at).ok())
    }

    pub(super) async fn forget_expired(
        self,
        remote: &mut impl StorageAdapter,
        check: impl Fn() -> Result<(), SyncError>,
    ) -> Result<(), SyncError> {
        for record in self.expired {
            check()?;
            remote.apply(Change::ForgetTombstone(&record)).await?;
        }
        Ok(())
    }
}

fn parse_timestamp(value: &str) -> Result<OffsetDateTime, SyncError> {
    OffsetDateTime::parse(value, &Rfc3339).map_err(|_| StateError::Storage.into())
}

pub(super) fn timestamp(now: OffsetDateTime) -> Result<String, SyncError> {
    now.to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .map_err(|_| StateError::Storage.into())
}

pub(super) enum Removal<'a> {
    Outgoing {
        path: &'a str,
        current: BaseEntry,
    },
    Incoming {
        path: &'a str,
        local: &'a IndexEntry,
        record: &'a DeletionRecord,
        /// Where the same bytes arrive in this cycle. A moved note is not a deletion.
        moved_to: Option<&'a str>,
    },
}

impl Removal<'_> {
    pub(super) fn path(&self) -> &str {
        match self {
            Self::Outgoing { path, .. } | Self::Incoming { path, .. } => path,
        }
    }

    fn moved(&self) -> bool {
        matches!(
            self,
            Self::Incoming {
                moved_to: Some(_),
                ..
            }
        )
    }

    fn add_to_fingerprint(&self, hasher: &mut Sha256) {
        let fields = match self {
            Self::Outgoing { path, current } => [
                "outgoing",
                path,
                &current.content_hash,
                &current.revision,
                "",
            ],
            Self::Incoming {
                path,
                local,
                record,
                ..
            } => [
                "incoming",
                path,
                &local.content_hash,
                &record.deleted_at,
                &record.device_id,
            ],
        };
        for field in fields {
            hasher.update((field.len() as u64).to_be_bytes());
            hasher.update(field);
        }
    }
}

/// Hold a large batch of deletions until the host approves it. Moves and the extra
/// folder's files are left out of both counts and of the approved fingerprint.
pub(super) fn require_approval(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    removals: &[Removal<'_>],
    total: usize,
) -> Result<(), SyncError> {
    let counted = removals
        .iter()
        .filter(|removal| !cycle.settings.in_extra_folder(removal.path()));
    let (moved, deleted): (Vec<_>, Vec<_>) = counted.partition(|removal| removal.moved());
    let total = total - moved.len();
    let pending = deleted.len();
    if pending as u64 <= cycle.settings.mass_delete_count_threshold
        && (pending as u128) * 100
            <= (total as u128) * u128::from(cycle.settings.mass_delete_percent_threshold)
    {
        return Ok(());
    }
    let mut fingerprint = Sha256::new();
    for removal in deleted {
        removal.add_to_fingerprint(&mut fingerprint);
    }
    let batch_id = ContentHash::from_hasher(fingerprint).into_string();
    if cycle.session.deletion_batch_approved(&batch_id)? {
        return Ok(());
    }
    Err(SyncError::Rejected(PscError::ConfirmationRequired {
        pending_deletions: pending as u64,
        total_files: total as u64,
        batch_id,
    }))
}

pub(super) async fn apply_removals(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    removals: Vec<Removal<'_>>,
    device_id: &str,
    now: &str,
) -> Result<(), SyncError> {
    for removal in removals {
        cycle.check()?;
        match removal {
            Removal::Outgoing { path, current } => {
                let record = DeletionRecord {
                    path: path.into(),
                    device_id: device_id.into(),
                    deleted_at: now.into(),
                    content_hash: current.content_hash,
                    ..Default::default()
                };
                remove_outgoing(cycle, progress, path, &current.revision, record).await?;
            }
            Removal::Incoming {
                local, moved_to, ..
            } => {
                // Not counted as a deletion only while the moved note is really here.
                if let Some(to) = moved_to
                    && !arrived(cycle, progress, to, &local.content_hash)?
                {
                    return Err(SyncError::LocalChanged);
                }
                remove_incoming(cycle, progress, &removal).await?;
            }
        }
    }
    Ok(())
}

/// Whether this cycle wrote the moved note at `to` and it is still there. A file
/// found there is not enough: a disk that ignores capitals or accent encoding
/// answers for the old name too.
fn arrived(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &Progress,
    to: &str,
    expected: &str,
) -> Result<bool, SyncError> {
    let written = progress
        .bases
        .iter()
        .any(|change| matches!(change, PathChange::Set { path, .. } if path == to));
    Ok(written
        && cycle
            .local
            .read(to)?
            .is_some_and(|bytes| ContentHash::of(&bytes).matches(expected)))
}

async fn remove_outgoing(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    path: &str,
    revision: &str,
    record: DeletionRecord,
) -> Result<(), SyncError> {
    // Recheck the source absence before publishing a removal. The adapter
    // guards the remote revision and commits its tombstone.
    if cycle.local.read(path)?.is_some() {
        *cycle.retry_later = true;
        return Ok(());
    }
    let result = if cycle.remote.capabilities().removes_atomically() {
        cycle
            .remote
            .apply(Change::remove_atomic(revision, record))
            .await
            .map(|_| JournalOutcome::Complete)
            .map_err(SyncError::from)
    } else {
        journal_outgoing(cycle, revision, record).await
    };
    match result {
        Ok(JournalOutcome::Complete) => {
            cycle.report.deleted += 1;
            if let Some(batch) = &mut cycle.batch {
                batch.outgoing_deletions += 1;
            }
            forget_path(progress, path);
        }
        Ok(JournalOutcome::Pending) => *cycle.retry_later = true,
        Ok(JournalOutcome::Recreated)
        | Err(SyncError::Adapter(AdapterError::PreconditionFailed)) => {
            if let Some(file) = cycle.remote.get(path).await?
                && let Some((local, remote)) = cycle.download(path, None, file.into()).await?
            {
                super::record(progress, path, &local, remote);
            }
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

async fn remove_incoming(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    removal: &Removal<'_>,
) -> Result<(), SyncError> {
    let &Removal::Incoming {
        path,
        local,
        record,
        moved_to,
    } = removal
    else {
        return Ok(());
    };
    let mut id = content_hash(
        format!(
            "local\0{}\0{}\0{}\0{}",
            path, local.content_hash, record.device_id, record.deleted_at
        )
        .as_bytes(),
    );
    // Each removal needs its own copy: one already here belongs to an earlier
    // removal and would make this one look recreated. The name is journaled
    // before the file moves, so recovery never derives it again.
    while cycle.local.staged_removal(&id)?.is_some() {
        id = content_hash(id.as_bytes());
    }
    // A moved note is still here, so it is not offered back. The extra folder holds
    // no notes, so nothing in it is offered either.
    if moved_to.is_none() && !cycle.settings.in_extra_folder(path) {
        cycle
            .local
            .record_removal(&id, path, &local.content_hash, record)?;
    }
    let operation = PendingFileOperation::Deletion {
        path: path.into(),
        expected_revision: local.modified_at_ns.to_string(),
        content_hash: local.content_hash.clone(),
        staging_path: id.clone(),
        deleted_at: record.deleted_at.clone(),
        publish_tombstone: false,
        stage: DeletionStage::Planned,
    };
    cycle.session.record_pending(&id, &operation)?;
    if let JournalOutcome::Complete = finish_local(cycle, &id, &operation).await? {
        cycle.report.deleted += 1;
        forget_path(progress, path);
    } else {
        *cycle.retry_later = true;
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct RecoveredRemovals {
    pub(super) pending: BTreeSet<String>,
    pub(super) recreated: BTreeSet<String>,
    pub(super) completed: BTreeSet<String>,
}

enum JournalOutcome {
    Complete,
    Pending,
    Recreated,
}

pub(super) async fn recover_removals(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    device_id: &str,
) -> Result<RecoveredRemovals, SyncError> {
    let mut recovery = RecoveredRemovals::default();
    for (id, operation) in cycle.session.pending_operations()? {
        cycle.check()?;
        if let PendingFileOperation::Deletion {
            path,
            publish_tombstone,
            ..
        } = &operation
        {
            if not_started(cycle, &operation).await? {
                cycle.session.retire_pending(&id, &operation)?;
                continue;
            }
            let result = if *publish_tombstone {
                finish_journaled(cycle, &id, &operation, device_id).await?
            } else {
                finish_local(cycle, &id, &operation).await?
            };
            match result {
                JournalOutcome::Complete => {
                    cycle.report.deleted += 1;
                    recovery.completed.insert(path.clone());
                }
                JournalOutcome::Pending => {
                    recovery.pending.insert(path.clone());
                    *cycle.retry_later = true;
                }
                JournalOutcome::Recreated => {
                    recovery.recreated.insert(path.clone());
                }
            }
        }
    }
    Ok(recovery)
}

/// A removal of a local file that stopped before the file moved. What it was based
/// on may no longer hold (the moved note may be gone), so the next plan decides.
async fn not_started(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    operation: &PendingFileOperation,
) -> Result<bool, SyncError> {
    let PendingFileOperation::Deletion {
        path,
        content_hash: expected,
        staging_path,
        publish_tombstone: false,
        ..
    } = operation
    else {
        return Ok(false);
    };
    Ok(cycle.local.staged_removal(staging_path)?.is_none()
        && cycle
            .local
            .read(path)?
            .is_some_and(|bytes| ContentHash::of(&bytes).matches(expected))
        && cycle.remote.get(path).await?.is_none())
}

async fn journal_outgoing(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    revision: &str,
    record: DeletionRecord,
) -> Result<JournalOutcome, SyncError> {
    let id = content_hash(
        format!(
            "{}\0{}\0{}\0{}",
            record.device_id, record.path, revision, record.deleted_at
        )
        .as_bytes(),
    );
    let operation = PendingFileOperation::Deletion {
        path: record.path,
        expected_revision: revision.into(),
        content_hash: record.content_hash,
        staging_path: id.clone(),
        deleted_at: record.deleted_at,
        publish_tombstone: true,
        stage: DeletionStage::Planned,
    };
    cycle.session.record_pending(&id, &operation)?;
    finish_journaled(cycle, &id, &operation, &record.device_id).await
}

async fn finish_local(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    id: &str,
    operation: &PendingFileOperation,
) -> Result<JournalOutcome, SyncError> {
    let PendingFileOperation::Deletion {
        path,
        content_hash: expected,
        staging_path,
        deleted_at,
        ..
    } = operation
    else {
        return Err(StateError::PendingOperationChanged.into());
    };
    let current = cycle.local.read(path)?;
    let mut staged = cycle.local.staged_removal(staging_path)?;
    let retention = SignedDuration::days(i64::from(cycle.settings.tombstone_retention_days));
    if cycle.remote.get(path).await?.is_some()
        || current
            .as_ref()
            .is_some_and(|bytes| staged.is_some() || !ContentHash::of(bytes).matches(expected))
        || (staged.is_none() && cycle.context.now - parse_timestamp(deleted_at)? > retention)
    {
        cycle.session.retire_pending(id, operation)?;
        return Ok(JournalOutcome::Recreated);
    }
    if staged.is_none() && current.is_some() {
        cycle.check()?;
        match cycle.local.stage_removal(path, expected, staging_path) {
            Ok(()) => staged = cycle.local.staged_removal(staging_path)?,
            Err(SyncError::LocalChanged) => return Ok(JournalOutcome::Pending),
            Err(error) => return Err(error),
        }
    }
    if staged.is_some_and(|bytes| ContentHash::of(&bytes).matches(expected)) {
        if cycle.local.read(path)?.is_some() {
            cycle.session.retire_pending(id, operation)?;
            return Ok(JournalOutcome::Recreated);
        }
        cycle.session.retire_pending(id, operation)?;
        return Ok(JournalOutcome::Complete);
    }
    Ok(JournalOutcome::Pending)
}

async fn finish_journaled(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    id: &str,
    operation: &PendingFileOperation,
    device_id: &str,
) -> Result<JournalOutcome, SyncError> {
    let PendingFileOperation::Deletion {
        path,
        expected_revision,
        content_hash: expected_hash,
        staging_path,
        stage,
        ..
    } = operation
    else {
        return Err(StateError::PendingOperationChanged.into());
    };
    let mut staged = cycle.remote.staged_removal(staging_path).await?;
    let current = cycle.remote.get(path).await?;
    if cycle.local.read(path)?.is_some()
        || current
            .as_ref()
            .is_some_and(|file| staged.is_some() || file.revision != *expected_revision)
    {
        cycle.session.retire_pending(id, operation)?;
        return Ok(JournalOutcome::Recreated);
    }

    if staged.is_none()
        && *stage == DeletionStage::Planned
        && let Some(current) = current
    {
        match stage_remote(cycle, id, operation, &current).await? {
            Staging::Staged(file) => staged = file,
            Staging::Settled(outcome) => return Ok(outcome),
        }
    }
    if !staged.is_some_and(|file| ContentHash::of(&file.bytes).matches(expected_hash)) {
        return Ok(JournalOutcome::Pending);
    }
    if cycle.local.read(path)?.is_some() {
        cycle.session.retire_pending(id, operation)?;
        return Ok(JournalOutcome::Recreated);
    }
    publish_staged(cycle, id, operation, device_id).await
}

enum Staging {
    /// The provider's staged copy, if it now has one.
    Staged(Option<StoredFile>),
    Settled(JournalOutcome),
}

async fn stage_remote(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    id: &str,
    operation: &PendingFileOperation,
    current: &StoredFile,
) -> Result<Staging, SyncError> {
    let PendingFileOperation::Deletion {
        path,
        expected_revision,
        content_hash: expected_hash,
        staging_path,
        ..
    } = operation
    else {
        return Err(StateError::PendingOperationChanged.into());
    };
    if !ContentHash::of(&current.bytes).matches(expected_hash) {
        cycle.session.retire_pending(id, operation)?;
        return Ok(Staging::Settled(JournalOutcome::Recreated));
    }
    cycle.check()?;
    match cycle
        .remote
        .apply(Change::stage_removal(path, expected_revision, staging_path))
        .await
    {
        Ok(_) => Ok(Staging::Staged(
            cycle.remote.staged_removal(staging_path).await?,
        )),
        Err(AdapterError::PreconditionFailed) => {
            if cycle.remote.get(path).await?.is_some() {
                cycle.session.retire_pending(id, operation)?;
                return Ok(Staging::Settled(JournalOutcome::Recreated));
            }
            Ok(Staging::Staged(None))
        }
        Err(AdapterError::GuardUnavailable | AdapterError::Unavailable) => {
            Ok(Staging::Settled(JournalOutcome::Pending))
        }
        Err(error) => Err(error.into()),
    }
}

/// Record that the staged bytes are verified, then publish the tombstone.
async fn publish_staged(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    id: &str,
    operation: &PendingFileOperation,
    device_id: &str,
) -> Result<JournalOutcome, SyncError> {
    let PendingFileOperation::Deletion {
        path,
        content_hash: expected_hash,
        staging_path,
        deleted_at,
        stage,
        ..
    } = operation
    else {
        return Err(StateError::PendingOperationChanged.into());
    };
    let mut verified = operation.clone();
    if let PendingFileOperation::Deletion { stage, .. } = &mut verified {
        *stage = DeletionStage::Staged;
    }
    if *stage == DeletionStage::Planned {
        cycle.session.replace_pending(id, operation, &verified)?;
    }
    let record = DeletionRecord {
        path: path.clone(),
        content_hash: expected_hash.clone(),
        deleted_at: deleted_at.clone(),
        device_id: device_id.into(),
        ..Default::default()
    };
    cycle.check()?;
    match cycle
        .remote
        .apply(Change::publish_removal(staging_path, record))
        .await
    {
        Ok(_) => {
            cycle.session.retire_pending(id, &verified)?;
            Ok(JournalOutcome::Complete)
        }
        Err(AdapterError::PreconditionFailed) if cycle.remote.get(path).await?.is_some() => {
            cycle.session.retire_pending(id, &verified)?;
            Ok(JournalOutcome::Recreated)
        }
        Err(
            AdapterError::PreconditionFailed
            | AdapterError::GuardUnavailable
            | AdapterError::Unavailable,
        ) => Ok(JournalOutcome::Pending),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn forget_path(progress: &mut Progress, path: &str) {
    progress.index.push(PathChange::Remove(path.into()));
    progress.bases.push(PathChange::Remove(path.into()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_matching_record_is_used_whatever_the_order() -> Result<(), SyncError> {
        let base = BaseEntry {
            content_hash: "sha256:base".into(),
            revision: "r1".into(),
        };
        let record = |deleted_at: &str| DeletionRecord {
            path: "a.md".into(),
            content_hash: base.content_hash.clone(),
            deleted_at: deleted_at.into(),
            ..Default::default()
        };
        // The last one is earlier than it looks: its offset is ahead of UTC.
        let records = [
            record("2026-01-01T12:00:00Z"),
            record("2026-01-01T12:30:00.5Z"),
            record("2026-01-01T13:00:00+01:00"),
        ];
        let now = parse_timestamp("2026-01-01T13:00:00Z")?;
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            let history = DeletionHistory::read(
                order.map(|index| records[index].clone()).to_vec(),
                None,
                now,
                &Settings::default(),
            )?;
            assert_eq!(
                history
                    .matching("a.md", &base)
                    .map(|found| &*found.deleted_at),
                Some("2026-01-01T12:30:00.5Z")
            );
        }
        Ok(())
    }

    #[test]
    fn a_record_stays_active_within_the_overlap_before_the_last_sync() -> Result<(), SyncError> {
        let settings = Settings {
            tombstone_overlap_seconds: 60,
            ..Settings::default()
        };
        let base = BaseEntry {
            content_hash: "sha256:base".into(),
            revision: "r1".into(),
        };
        let now = parse_timestamp("2026-01-01T13:00:00Z")?;
        for (deleted_at, active) in [
            ("2026-01-01T11:59:00Z", true),
            ("2026-01-01T11:58:59Z", false),
        ] {
            let record = DeletionRecord {
                path: "a.md".into(),
                content_hash: base.content_hash.clone(),
                deleted_at: deleted_at.into(),
                ..Default::default()
            };
            let history =
                DeletionHistory::read(vec![record], Some("2026-01-01T12:00:00Z"), now, &settings)?;
            assert_eq!(
                history.matching("a.md", &base).is_some(),
                active,
                "{deleted_at}"
            );
        }
        Ok(())
    }
}
