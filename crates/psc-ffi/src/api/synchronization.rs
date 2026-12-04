use std::sync::Arc;

use psc_core::sync::{CancellationToken, SyncReport as CoreReport};

use super::PscError;

/// A cancellation request shared with a single or successive sync calls.
#[derive(uniffi::Object, Default)]
pub struct SyncCancellation(pub(super) CancellationToken);

#[uniffi::export]
impl SyncCancellation {
    /// Create an uncancelled token.
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Stop at the engine's next safe boundary. This token stays cancelled.
    pub fn cancel(&self) {
        self.0.cancel();
    }
}

/// Original and preserved paths reported during sync.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncConflict {
    /// Path to the original.
    pub path: String,
    /// Path to the preserved copy.
    pub copy_path: String,
}

/// Counts and outcome of a completed or interrupted sync cycle.
#[derive(Debug, Default, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncReport {
    /// Number of files uploaded.
    pub uploaded: u64,
    /// Number of files downloaded.
    pub downloaded: u64,
    /// Number of confirmed removals.
    pub deleted: u64,
    /// Number of server-side moves.
    pub renamed: u64,
    /// Known conflicts and their preserved paths.
    pub conflicts: Vec<SyncConflict>,
    /// Paths excluded by the app's file type policy.
    pub unsupported_files: Vec<String>,
    /// Paths that could not be materialized.
    pub unavailable_files: Vec<String>,
    /// Unrecognized workspace metadata paths.
    pub unexpected_metadata: Vec<String>,
    /// Removals that still need recovery.
    pub pending_deletions: Vec<String>,
    /// Whether the engine had to reconcile the device from scratch.
    pub stale_full_reconcile: bool,
    /// Whether listing completeness prevented progress.
    pub incomplete_listing: bool,
    /// Structured failure when the cycle stopped early.
    pub error: Option<PscError>,
    /// Timestamp of the provider's suggested next retry.
    pub next_suggested_sync_at: Option<String>,
}

impl From<CoreReport> for SyncReport {
    fn from(report: CoreReport) -> Self {
        Self {
            uploaded: report.uploaded,
            downloaded: report.downloaded,
            deleted: report.deleted,
            renamed: report.renamed,
            conflicts: report
                .conflicts
                .into_iter()
                .map(|copy| SyncConflict {
                    path: copy.path,
                    copy_path: copy.copy_path,
                })
                .collect(),
            unsupported_files: report.unsupported_files,
            unavailable_files: report.unavailable_files,
            unexpected_metadata: report.unexpected_metadata,
            pending_deletions: report.pending_deletions,
            stale_full_reconcile: report.stale_full_reconcile,
            incomplete_listing: report.incomplete_listing,
            error: report.error.map(Into::into),
            next_suggested_sync_at: report.next_suggested_sync_at,
        }
    }
}

pub(super) struct CancelOnDrop(pub Option<Arc<SyncCancellation>>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}
