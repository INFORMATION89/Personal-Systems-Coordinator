//! Deterministic in-memory storage and one-shot fault scheduling for tests.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use crate::{
    AdapterError, Applied, Capabilities, Change, DeletionRecord, ListedFile, Listing,
    MetadataSnapshot, RemovalChange, StorageAdapter, StoredFile, WriteGuard,
};

/// Adapter and runner boundaries that can be faulted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
    /// Walk paths.
    List,
    /// Get a file.
    Get,
    /// Write a file.
    Put,
    /// Remove a file.
    Delete,
    /// Move a file.
    Move,
    /// Save a checkpoint.
    Checkpoint,
    /// Replace a local file.
    ReplaceLocal,
    /// Stage a folder deletion.
    StageDelete,
    /// Publish a deletion record.
    PublishTombstone,
    /// Match every action.
    Any,
}

/// Fault outcome and the arguments supplied by a scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaultKind {
    /// Simulate an unreachable provider.
    Offline,
    /// Simulate expired authorization.
    AuthExpired,
    /// Simulate throttling.
    RateLimited {
        /// Optional provider delay, in seconds.
        retry_after_seconds: Option<u64>,
    },
    /// Simulate full provider storage.
    QuotaExceeded,
    /// Simulate revoked access.
    PermissionDenied,
    /// Simulate an upstream failure.
    Provider5xx {
        /// Optional provider HTTP status.
        http_status: Option<u16>,
    },
    /// Reject a guard, with an optional external edit.
    PreconditionFailed {
        /// Bytes written by the concurrent writer before the rejection.
        concurrent_content: Option<Vec<u8>>,
    },
    /// Omit selected paths from an incomplete listing.
    PartialListing {
        /// Paths absent from the result.
        omitted_paths: Vec<String>,
    },
    /// Simulate an unusable provider cursor.
    LostCursor,
    /// Deliver visible paths twice.
    DuplicateListing,
    /// Simulate interruption before a boundary completes.
    CrashProcess,
    /// Simulate normal cancellation.
    CancelToken,
}

/// One fault at a specified matching attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultRule {
    /// Scenario label for diagnostics.
    pub id: String,
    /// Boundary that triggers this fault.
    pub action: Action,
    /// Optional workspace-relative path filter.
    pub path: Option<String>,
    /// One-based matching attempt.
    pub occurrence: NonZeroU64,
    /// Behavior to inject.
    pub kind: FaultKind,
}

struct PendingFault {
    rule: FaultRule,
    matching_attempts: u64,
}

struct WorkingBatch {
    files: BTreeMap<String, StoredFile>,
    tombstones: Vec<DeletionRecord>,
    metadata: BTreeMap<String, Vec<u8>>,
    metadata_revision: u64,
    staged_removals: BTreeMap<String, StoredFile>,
    commit_error: Option<AdapterError>,
}

/// A fresh, independent in-memory store for a scenario.
pub struct MemoryAdapter {
    files: BTreeMap<String, StoredFile>,
    tombstones: Vec<DeletionRecord>,
    metadata: BTreeMap<String, Vec<u8>>,
    metadata_revision: u64,
    metadata_race: Option<(String, Vec<u8>)>,
    staged_removals: BTreeMap<String, StoredFile>,
    journaled_removals: bool,
    revisions: BTreeSet<String>,
    next_revision: u64,
    faults: Vec<PendingFault>,
    attempts: BTreeMap<Action, u64>,
    batch: Option<WorkingBatch>,
}

impl MemoryAdapter {
    /// Seed remote files and a scenario's ordered fault rules.
    pub fn new(files: BTreeMap<String, StoredFile>, faults: Vec<FaultRule>) -> Self {
        let revisions = files.values().map(|file| file.revision.clone()).collect();
        Self {
            files,
            tombstones: Vec::new(),
            metadata: BTreeMap::new(),
            metadata_revision: 0,
            metadata_race: None,
            staged_removals: BTreeMap::new(),
            journaled_removals: false,
            revisions,
            next_revision: 0,
            faults: faults
                .into_iter()
                .map(|rule| PendingFault {
                    rule,
                    matching_attempts: 0,
                })
                .collect(),
            attempts: BTreeMap::new(),
            batch: None,
        }
    }

    /// Stage the next sync cycle against an isolated working view.
    pub fn begin_batch(&mut self, commit_error: Option<AdapterError>) -> Result<(), AdapterError> {
        if self.batch.is_some() || self.journaled_removals {
            return Err(AdapterError::Storage);
        }
        self.batch = Some(WorkingBatch {
            files: self.files.clone(),
            tombstones: self.tombstones.clone(),
            metadata: self.metadata.clone(),
            metadata_revision: self.metadata_revision,
            staged_removals: self.staged_removals.clone(),
            commit_error,
        });
        Ok(())
    }

    /// Current files for assertions, without taking an adapter action.
    pub fn files(&self) -> &BTreeMap<String, StoredFile> {
        &self.files
    }

    /// Add fixture metadata to a fresh store.
    pub fn seed_metadata(mut self, files: BTreeMap<String, Vec<u8>>) -> Self {
        self.metadata = files;
        self
    }

    /// Simulate one competing metadata write just before a guarded write.
    pub fn race_metadata_write(&mut self, path: String, bytes: Vec<u8>) {
        self.metadata_race = Some((path, bytes));
    }

    /// Inspect metadata outside the engine without a content transfer.
    pub fn metadata_files(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.metadata
    }

    /// Seed deletion records from a fixture.
    pub fn seed_tombstones(&mut self, records: Vec<DeletionRecord>) {
        self.tombstones = records;
    }

    /// Exercise staged folder removal semantics instead of the atomic removal operation.
    pub fn use_journaled_removals(&mut self) {
        self.journaled_removals = true;
    }

    /// Return published deletion records for assertions.
    pub fn deletion_records(&self) -> &[DeletionRecord] {
        &self.tombstones
    }

    /// Count attempts, including those rejected by faults or guards.
    pub fn attempts(&self, action: Action) -> u64 {
        self.attempts.get(&action).copied().unwrap_or_default()
    }

    /// Count a boundary attempt and deliver the fault scheduled for it.
    ///
    /// If two rules target the same attempt, the first rule in fixture order wins.
    pub fn before_action(&mut self, action: Action, path: Option<&str>) -> Option<FaultKind> {
        *self.attempts.entry(action).or_default() += 1;
        let mut fault = None;
        for pending in &mut self.faults {
            if (pending.rule.action == Action::Any || pending.rule.action == action)
                && pending
                    .rule
                    .path
                    .as_deref()
                    .is_none_or(|filter| Some(filter) == path)
                && pending.matching_attempts < pending.rule.occurrence.get()
            {
                pending.matching_attempts += 1;
                if pending.matching_attempts == pending.rule.occurrence.get() && fault.is_none() {
                    fault = Some(pending.rule.kind.clone());
                }
            }
        }
        fault
    }

    /// Simulate an external write without applying action faults or incrementing counters.
    pub fn external_write(&mut self, path: &str, bytes: Vec<u8>) -> Result<String, AdapterError> {
        let revision = self.new_revision()?;
        self.files.insert(
            path.into(),
            StoredFile {
                bytes,
                revision: revision.clone(),
            },
        );
        Ok(revision)
    }

    /// Simulate an external removal.
    pub fn external_delete(&mut self, path: &str) {
        self.files.remove(path);
    }

    fn new_revision(&mut self) -> Result<String, AdapterError> {
        loop {
            self.next_revision = self
                .next_revision
                .checked_add(1)
                .ok_or(AdapterError::Storage)?;
            let revision = format!("memory:{}", self.next_revision);
            if self.revisions.insert(revision.clone()) {
                return Ok(revision);
            }
        }
    }

    fn check_guard(&self, path: &str, guard: WriteGuard<'_>) -> Result<(), AdapterError> {
        let current = self.files.get(path).map(|file| file.revision.as_str());
        let expected = match guard {
            WriteGuard::Missing => None,
            WriteGuard::Match(revision) => Some(revision),
        };
        if current == expected {
            Ok(())
        } else {
            Err(AdapterError::PreconditionFailed)
        }
    }

    fn check_fault(&mut self, action: Action, path: &str) -> Result<(), AdapterError> {
        match self.before_action(action, Some(path)) {
            Some(FaultKind::PreconditionFailed { concurrent_content }) => {
                if matches!(action, Action::Put | Action::Delete | Action::StageDelete)
                    && let Some(bytes) = concurrent_content
                {
                    self.external_write(path, bytes)?;
                }
                Err(AdapterError::PreconditionFailed)
            }
            Some(fault) => Err(adapter_error(fault)),
            None => Ok(()),
        }
    }
}

fn adapter_error(fault: FaultKind) -> AdapterError {
    match fault {
        FaultKind::Offline => AdapterError::Offline,
        FaultKind::AuthExpired => AdapterError::AuthExpired,
        FaultKind::RateLimited {
            retry_after_seconds,
        } => AdapterError::RateLimited {
            retry_after_seconds,
        },
        FaultKind::QuotaExceeded => AdapterError::QuotaExceeded,
        FaultKind::PermissionDenied => AdapterError::PermissionDenied,
        FaultKind::Provider5xx { http_status } => AdapterError::ProviderError { http_status },
        FaultKind::PreconditionFailed { .. } => AdapterError::PreconditionFailed,
        FaultKind::LostCursor => AdapterError::LostCursor,
        FaultKind::CrashProcess => AdapterError::Interrupted,
        FaultKind::CancelToken => AdapterError::Cancelled,
        FaultKind::PartialListing { .. } | FaultKind::DuplicateListing => AdapterError::Storage,
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "this synchronous adapter still defers storage operations until the shared future is polled"
)]
impl StorageAdapter for MemoryAdapter {
    fn route_id(&self) -> Option<&str> {
        None
    }

    fn capabilities(&self) -> Capabilities {
        if self.batch.is_some() {
            Capabilities::Batched
        } else if self.journaled_removals {
            Capabilities::Journaled
        } else {
            Capabilities::Atomic
        }
    }

    fn start_batch(&mut self) {
        // The test runner explicitly opens a fresh batch with its requested fault.
    }

    async fn commit_batch(&mut self) -> Result<String, AdapterError> {
        let batch = self.batch.as_ref().ok_or(AdapterError::Storage)?;
        if let Some(error) = &batch.commit_error {
            return Err(error.clone());
        }
        self.batch = None;
        Ok(format!("memory-batch:{}", self.attempts(Action::List)))
    }

    fn discard_batch(&mut self) {
        if let Some(batch) = self.batch.take() {
            self.files = batch.files;
            self.tombstones = batch.tombstones;
            self.metadata = batch.metadata;
            self.metadata_revision = batch.metadata_revision;
            self.staged_removals = batch.staged_removals;
        }
    }

    async fn list(&mut self) -> Result<Listing, AdapterError> {
        let fault = self.before_action(Action::List, None);
        let mut files: Vec<_> = self
            .files
            .iter()
            .map(|(path, file)| ListedFile {
                path: path.clone(),
                revision: file.revision.clone(),
            })
            .collect();
        let mut complete = true;
        match fault {
            Some(FaultKind::PartialListing { omitted_paths }) => {
                complete = false;
                files.retain(|file| !omitted_paths.contains(&file.path));
            }
            Some(FaultKind::DuplicateListing) => files.extend_from_within(..),
            Some(fault) => return Err(adapter_error(fault)),
            None => {}
        }
        let checkpoint = complete.then(|| format!("memory-list:{}", self.attempts(Action::List)));
        Ok(Listing {
            files,
            unavailable: Vec::new(),
            complete,
            checkpoint,
        })
    }

    async fn get(&mut self, path: &str) -> Result<Option<StoredFile>, AdapterError> {
        self.check_fault(Action::Get, path)?;
        Ok(self.files.get(path).cloned())
    }

    async fn metadata(&mut self) -> Result<MetadataSnapshot, AdapterError> {
        Ok(MetadataSnapshot {
            files: self.metadata.clone(),
            revision: self.metadata_revision.to_string(),
        })
    }

    async fn tombstones(&mut self) -> Result<Vec<DeletionRecord>, AdapterError> {
        Ok(self.tombstones.clone())
    }

    async fn staged_removal(
        &mut self,
        staging_key: &str,
    ) -> Result<Option<StoredFile>, AdapterError> {
        Ok(self.staged_removals.get(staging_key).cloned())
    }

    // Prepare the operation when the caller polls it, like the other adapters.
    async fn apply(&mut self, change: Change<'_>) -> Result<Applied, AdapterError> {
        self.apply_now(change)
    }
}

impl MemoryAdapter {
    fn put(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        guard: WriteGuard<'_>,
    ) -> Result<String, AdapterError> {
        self.check_fault(Action::Put, path)?;
        self.check_guard(path, guard)?;
        self.external_write(path, bytes)
    }

    fn write_metadata(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        expected_revision: &str,
    ) -> Result<(), AdapterError> {
        if let Some((path, bytes)) = self.metadata_race.take() {
            self.metadata_revision = self
                .metadata_revision
                .checked_add(1)
                .ok_or(AdapterError::Storage)?;
            self.metadata.insert(path, bytes);
        }
        if self.metadata_revision.to_string() != expected_revision {
            return Err(AdapterError::PreconditionFailed);
        }
        self.metadata_revision = self
            .metadata_revision
            .checked_add(1)
            .ok_or(AdapterError::Storage)?;
        self.metadata.insert(path.into(), bytes);
        Ok(())
    }

    fn delete_with_tombstone(
        &mut self,
        expected_revision: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::Delete, &record.path)?;
        self.check_guard(&record.path, WriteGuard::Match(expected_revision))?;
        self.files.remove(&record.path);
        if !self.tombstones.contains(&record) {
            self.tombstones.push(record);
        }
        Ok(())
    }

    fn stage_removal(
        &mut self,
        path: &str,
        expected_revision: &str,
        staging_key: &str,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::StageDelete, path)?;
        self.check_guard(path, WriteGuard::Match(expected_revision))?;
        if self.staged_removals.contains_key(staging_key) {
            return Err(AdapterError::PreconditionFailed);
        }
        let file = self
            .files
            .remove(path)
            .ok_or(AdapterError::PreconditionFailed)?;
        self.staged_removals.insert(staging_key.into(), file);
        Ok(())
    }

    fn publish_staged_removal(
        &mut self,
        staging_key: &str,
        record: DeletionRecord,
    ) -> Result<(), AdapterError> {
        self.check_fault(Action::PublishTombstone, &record.path)?;
        if self.files.contains_key(&record.path) || !self.staged_removals.contains_key(staging_key)
        {
            return Err(AdapterError::PreconditionFailed);
        }
        if !self.tombstones.contains(&record) {
            self.tombstones.push(record);
        }
        Ok(())
    }

    fn move_with_tombstone(
        &mut self,
        to: &str,
        expected_revision: &str,
        record: DeletionRecord,
    ) -> Result<String, AdapterError> {
        let from = &record.path;
        self.check_fault(Action::Move, from)?;
        self.check_guard(from, WriteGuard::Match(expected_revision))?;
        self.check_guard(to, WriteGuard::Missing)?;
        let revision = self.new_revision()?;
        let mut file = self
            .files
            .remove(from)
            .ok_or(AdapterError::PreconditionFailed)?;
        file.revision.clone_from(&revision);
        self.files.insert(to.into(), file);
        if !self.tombstones.contains(&record) {
            self.tombstones.push(record);
        }
        Ok(revision)
    }

    fn apply_now(&mut self, change: Change<'_>) -> Result<Applied, AdapterError> {
        match change {
            Change::Put { path, bytes, guard } => {
                self.put(path, bytes, guard).map(Applied::Revision)
            }
            Change::WriteMetadata {
                path,
                bytes,
                expected,
            } => self
                .write_metadata(path, bytes, expected)
                .map(|()| Applied::Done),
            Change::Remove(removal) => self.remove(removal).map(|()| Applied::Done),
            Change::Move {
                to,
                expected,
                record,
            } if self.capabilities().removes_atomically() => self
                .move_with_tombstone(to, expected, record)
                .map(Applied::Revision),
            Change::Move { .. } => Err(AdapterError::GuardUnavailable),
            Change::ForgetTombstone(record) => {
                self.tombstones.retain(|entry| entry != record);
                Ok(Applied::Done)
            }
        }
    }

    fn remove(&mut self, removal: RemovalChange<'_>) -> Result<(), AdapterError> {
        match (self.capabilities(), removal) {
            (
                Capabilities::Atomic | Capabilities::Batched,
                RemovalChange::Atomic { expected, record },
            ) => self.delete_with_tombstone(expected, record),
            (
                Capabilities::Journaled,
                RemovalChange::Stage {
                    path,
                    expected,
                    key,
                },
            ) => self.stage_removal(path, expected, key),
            (Capabilities::Journaled, RemovalChange::Publish { key, record }) => {
                self.publish_staged_removal(key, record)
            }
            (
                Capabilities::CreateOnly,
                RemovalChange::Atomic { .. }
                | RemovalChange::Stage { .. }
                | RemovalChange::Publish { .. },
            )
            | (
                Capabilities::Atomic | Capabilities::Batched,
                RemovalChange::Stage { .. } | RemovalChange::Publish { .. },
            )
            | (Capabilities::Journaled, RemovalChange::Atomic { .. }) => {
                Err(AdapterError::GuardUnavailable)
            }
        }
    }
}
