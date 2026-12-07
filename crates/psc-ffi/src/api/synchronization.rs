use std::sync::Arc;

use psc_core::error::PscError;
use psc_core::sync::{CancellationToken, SyncConflict, SyncReport};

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

// Declares the core report types for UniFFI; the compiler checks them against the core fields.
#[uniffi::remote(Record)]
pub struct SyncConflict {
    pub path: String,
    pub copy_path: String,
}

#[uniffi::remote(Record)]
pub struct SyncReport {
    pub uploaded: u64,
    pub downloaded: u64,
    pub deleted: u64,
    pub renamed: u64,
    pub conflicts: Vec<SyncConflict>,
    pub unsupported_files: Vec<String>,
    pub unavailable_files: Vec<String>,
    pub unexpected_metadata: Vec<String>,
    pub pending_deletions: Vec<String>,
    pub stale_full_reconcile: bool,
    pub incomplete_listing: bool,
    pub error: Option<PscError>,
    pub next_suggested_sync_at: Option<String>,
}

pub(super) struct CancelOnDrop(pub Option<Arc<SyncCancellation>>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}
