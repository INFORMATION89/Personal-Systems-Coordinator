//! Sync reports, lifecycle events, and cooperative cancellation.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use psc_adapter::{AdapterError, Capabilities, StorageAdapter};
use psc_state::{PendingFileOperation, StateError, StateStore, SyncSession};
use serde::Serialize;
use time::{OffsetDateTime, SignedDuration, UtcOffset, format_description::well_known::Rfc3339};

use super::{ConflictContext, LocalFiles, SyncError, reconcile};
use crate::config::Settings;
use crate::error::PscError;
use crate::scanner::ScanError;
use crate::workspace::AppProfile;

/// A cancellation flag shared with the host that requested sync.
#[derive(Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    /// Request cancellation at the next safe boundary.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Inputs for one sync request.
pub struct SyncOptions<'a> {
    /// Local identity and calendar time.
    pub device: ConflictContext<'a>,
    /// Host app settings and platform identity.
    pub app: &'a AppProfile<'a>,
    /// Cancellation request from the host.
    pub cancel: &'a CancellationToken,
    /// Explicit monotonic time budget, or the configured default.
    pub budget: Option<Duration>,
}

/// A conflict's original and preserved version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncConflict {
    /// Original app-relative path.
    pub path: String,
    /// Copy path recorded for this conflict.
    pub copy_path: String,
}

/// Outcome of a single cycle. Counts reflect completed file operations.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    /// Files successfully uploaded.
    pub uploaded: u64,
    /// Files successfully installed from the workspace.
    pub downloaded: u64,
    /// Confirmed removals completed during this cycle.
    pub deleted: u64,
    /// Server-side moves completed during this cycle.
    pub renamed: u64,
    /// Known original and copy paths.
    pub conflicts: Vec<SyncConflict>,
    /// Files excluded because their types are unsupported.
    pub unsupported_files: Vec<String>,
    /// Paths deferred because the workspace bytes are unavailable, including unchanged
    /// local files that vanished from the workspace without a deletion record.
    pub unavailable_files: Vec<String>,
    /// Unexpected files found in the workspace metadata folder.
    pub unexpected_metadata: Vec<String>,
    /// Removals still awaiting safe recovery.
    pub pending_deletions: Vec<String>,
    /// Whether this cycle performed stale-device reconciliation.
    pub stale_full_reconcile: bool,
    /// Whether an incomplete listing prevented forward progress.
    pub incomplete_listing: bool,
    /// A structured reason the cycle stopped.
    pub error: Option<PscError>,
    /// Earliest suggested retry time when supplied by the route.
    pub next_suggested_sync_at: Option<String>,
}

/// Lifecycle changes sent to a host listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncEvent {
    /// Sync was requested.
    Started,
    /// Sync returned. Read the resulting report from the controller.
    Finished,
}

/// Status and the last report for a host's sync controller.
#[derive(Debug, Default)]
pub struct SyncStatus {
    running: bool,
    last_report: Option<SyncReport>,
}

impl SyncStatus {
    /// Whether this controller has an active request.
    pub fn is_syncing(&self) -> bool {
        self.running
    }

    /// The most recent completed or interrupted cycle.
    pub fn last_report(&self) -> Option<&SyncReport> {
        self.last_report.as_ref()
    }

    /// Run a complete cycle and report its lifecycle to the host.
    pub async fn sync_now(
        &mut self,
        state: &mut StateStore,
        local: &mut impl LocalFiles,
        remote: &mut impl StorageAdapter,
        settings: &Settings,
        options: SyncOptions<'_>,
        mut notify: impl FnMut(SyncEvent),
    ) -> Result<&SyncReport, SyncError> {
        let mut run = self.start(settings, options, &mut notify);
        let result = async {
            run.check()?;
            let mut session = state.try_sync()?;
            super::sync(&mut session, local, remote, settings, &mut run).await
        }
        .await;
        let report = self.finish(run, &result, notify);
        result.map(|()| report)
    }

    /// Start a cycle. Separated for runners that interrupt the checkpoint boundary.
    pub fn start<'a>(
        &mut self,
        settings: &Settings,
        options: SyncOptions<'a>,
        mut notify: impl FnMut(SyncEvent),
    ) -> SyncRun<'a> {
        let start = Instant::now();
        self.running = true;
        notify(SyncEvent::Started);
        SyncRun {
            device: options.device,
            app: options.app,
            control: Control {
                cancel: options.cancel,
                start,
                budget: options
                    .budget
                    .or_else(|| settings.default_sync_budget_ms.map(Duration::from_millis)),
            },
            report: SyncReport::default(),
            retry_later: false,
            observed: None,
        }
    }

    /// Finalize a cycle regardless of outcome and send its completion event.
    pub fn finish(
        &mut self,
        mut run: SyncRun<'_>,
        result: &Result<(), SyncError>,
        mut notify: impl FnMut(SyncEvent),
    ) -> &SyncReport {
        if let Err(error) = result {
            let error = PscError::from(error);
            if let PscError::RateLimited {
                retry_after_seconds: Some(delay),
            } = error
            {
                run.report.next_suggested_sync_at = next_suggested(run.device.now, delay);
            }
            run.report.error = Some(error);
        }
        let report = self.last_report.insert(run.report);
        self.running = false;
        notify(SyncEvent::Finished);
        report
    }
}

/// In-progress report and cancellation boundaries for one cycle.
pub struct SyncRun<'a> {
    pub(super) device: ConflictContext<'a>,
    pub(super) app: &'a AppProfile<'a>,
    pub(super) control: Control<'a>,
    pub(super) report: SyncReport,
    /// Something this cycle left out can succeed in a later one.
    pub(super) retry_later: bool,
    /// The remote checkpoint this cycle listed.
    pub(super) observed: Option<String>,
}

#[derive(Default)]
pub(super) struct BatchProgress {
    pub(super) outgoing_conflicts: Vec<psc_state::ConflictCopy>,
    pub(super) outgoing_deletions: u64,
}

impl SyncRun<'_> {
    /// The remote checkpoint this cycle listed, if it got that far.
    #[must_use]
    pub fn observed_checkpoint(&self) -> Option<&str> {
        self.observed.as_deref()
    }

    /// Stop if the cancellation token or time budget requires it.
    pub fn check(&self) -> Result<(), SyncError> {
        self.control.check()
    }

    /// Collect recoverable operations and return progress ready for the checkpoint.
    pub async fn prepare(
        &mut self,
        session: &mut SyncSession<'_>,
        local: &mut impl LocalFiles,
        remote: &mut impl StorageAdapter,
        settings: &Settings,
    ) -> Result<psc_state::Progress, SyncError> {
        let mut batch =
            (remote.capabilities() == Capabilities::Batched).then(BatchProgress::default);
        if batch.is_some() {
            remote.start_batch();
        }
        self.retry_later = false;
        let mut result = reconcile(session, local, remote, settings, self, batch.as_mut()).await;
        let mut published = false;
        if let Some(batch) = batch {
            result = async {
                let mut progress = result?;
                if self.report.incomplete_listing {
                    return Ok(progress);
                }
                self.check()?;
                let committed = remote.commit_batch().await?;
                // An old checkpoint makes the next change check ask for another sync.
                progress.checkpoint = (!self.retry_later)
                    .then_some(committed)
                    .or(progress.checkpoint);
                published = true;
                // The provider now has the copy. If SQLite progress fails, the
                // recorded copy revision can reconstruct its base on retry.
                for conflict in batch.outgoing_conflicts {
                    session.finish_conflict_copy(&conflict, conflict.copy_revision.as_deref())?;
                }
                Ok(progress)
            }
            .await;
            if !published {
                remote.discard_batch();
                self.report.uploaded = 0;
                self.report.renamed = 0;
                self.report.deleted -= batch.outgoing_deletions;
            }
        }
        let pending = self.read_pending(session);
        let progress = result?;
        pending?;
        // A successful remote commit must reach the local checkpoint even if
        // cancellation or the time budget elapsed during publication.
        if !published {
            self.check()?;
        }
        Ok(progress)
    }

    fn read_pending(&mut self, session: &SyncSession<'_>) -> Result<(), SyncError> {
        self.report.conflicts = session
            .list_conflicts()?
            .into_iter()
            .map(|copy| SyncConflict {
                path: copy.path,
                copy_path: copy.copy_path,
            })
            .collect();
        let mut removals: Vec<_> = session
            .pending_operations()?
            .into_values()
            .filter_map(|entry| {
                if let PendingFileOperation::Deletion { path, .. } = entry {
                    Some(path)
                } else {
                    None
                }
            })
            .collect();
        removals.sort_unstable();
        removals.dedup();
        self.report.pending_deletions = removals;
        Ok(())
    }
}

pub(super) struct Control<'a> {
    cancel: &'a CancellationToken,
    start: Instant,
    budget: Option<Duration>,
}

impl Control<'_> {
    pub(super) fn check(&self) -> Result<(), SyncError> {
        if self.cancel.0.load(Ordering::Acquire)
            || self
                .budget
                .is_some_and(|limit| self.start.elapsed() >= limit)
        {
            return Err(SyncError::Rejected(PscError::Cancelled));
        }
        Ok(())
    }
}

impl From<StateError> for PscError {
    fn from(error: StateError) -> Self {
        match error {
            StateError::Storage | StateError::PendingOperationChanged => Self::StorageError,
            StateError::SyncInProgress => Self::SyncInProgress,
            StateError::WrongScope => Self::WrongScope,
            StateError::PendingRecovery => Self::PendingRecovery,
            StateError::StaleDeletionBatch => Self::StaleDeletionBatch,
            StateError::RouteMismatch {
                expected_route,
                requested_route,
            } => Self::RouteMismatch {
                expected_route,
                requested_route,
            },
        }
    }
}

impl From<AdapterError> for PscError {
    fn from(error: AdapterError) -> Self {
        match error {
            AdapterError::Offline => Self::Offline,
            AdapterError::AuthExpired => Self::AuthExpired,
            AdapterError::RateLimited {
                retry_after_seconds,
            } => Self::RateLimited {
                retry_after_seconds,
            },
            AdapterError::QuotaExceeded => Self::QuotaExceeded,
            AdapterError::PermissionDenied => Self::PermissionDenied,
            AdapterError::ProviderError { http_status } => Self::ProviderError { http_status },
            AdapterError::FileTooLarge {
                path,
                size_bytes,
                max_bytes,
            } => Self::FileTooLarge {
                path,
                size_bytes,
                max_bytes,
            },
            AdapterError::Cancelled => Self::Cancelled,
            AdapterError::GuardUnavailable => Self::GuardUnavailable,
            AdapterError::PreconditionFailed
            | AdapterError::Unavailable
            | AdapterError::LostCursor
            | AdapterError::Interrupted
            | AdapterError::Storage => Self::StorageError,
        }
    }
}

/// Convert an internal outcome to the user-facing machine-readable error.
impl From<&SyncError> for PscError {
    fn from(error: &SyncError) -> Self {
        match error {
            SyncError::Rejected(error) => error.clone(),
            SyncError::Adapter(error) => error.clone().into(),
            SyncError::State(error) => error.clone().into(),
            SyncError::Scan(ScanError::InvalidConfig(field)) => Self::invalid(field),
            SyncError::Scan(ScanError::Storage | ScanError::SourceChanged)
            | SyncError::LocalChanged
            | SyncError::IncompleteListing
            | SyncError::ContentMismatch => Self::StorageError,
        }
    }
}

/// When a provider's requested wait of `delay` seconds after `now` ends.
#[must_use]
pub fn next_suggested(now: OffsetDateTime, delay: u64) -> Option<String> {
    let delay = SignedDuration::seconds(i64::try_from(delay).ok()?);
    now.checked_add(delay)?
        .to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .ok()
}
