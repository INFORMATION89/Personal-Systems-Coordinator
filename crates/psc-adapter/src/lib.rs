//! Provider-neutral storage interfaces and an offline test adapter.

#![forbid(unsafe_code)]

pub mod memory;

use std::collections::BTreeMap;
use std::future::Future;

/// Storage capabilities used to select an engine strategy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Supports a guarded write against an observed revision or absence.
    pub conditional_write: bool,
    /// Supports an atomic create when there is no guarded replacement.
    pub create_if_absent: bool,
    /// Supports reading changes since a prior cursor.
    pub change_feed: bool,
    /// Can return a complete listing when the walk succeeds.
    pub complete_listing: bool,
    /// Supports an atomic move inside the store.
    pub server_side_move: bool,
    /// Provides a usable content hash with file metadata.
    pub content_hash: bool,
    /// Supports committing a batch of changes together.
    pub batch_commit: bool,
    /// Atomically removes one observed revision and publishes its tombstone.
    pub atomic_removal: bool,
}

/// One revision of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    /// Exact user-content bytes.
    pub bytes: Vec<u8>,
    /// Opaque adapter revision token.
    pub revision: String,
}

/// One listed path and revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFile {
    /// Workspace-relative path.
    pub path: String,
    /// Opaque revision token that can guard a subsequent write.
    pub revision: String,
}

/// Result of walking storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    /// Visible records. An adapter may deliver duplicate entries.
    pub files: Vec<ListedFile>,
    /// Paths or subtrees present but unavailable for this cycle.
    pub unavailable: Vec<String>,
    /// Whether the listing included every visible path.
    pub complete: bool,
    /// An opaque checkpoint for this observation, when the adapter supplies one.
    pub checkpoint: Option<String>,
}

/// Provider-neutral evidence that a particular file version was removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletionRecord {
    /// App-relative file path.
    pub path: String,
    /// Hash of the removed bytes.
    pub content_hash: String,
    /// UTC deletion time in RFC 3339 format.
    pub deleted_at: String,
    /// Device that published the record.
    pub device_id: String,
}

/// A complete view of workspace metadata under one adapter guard.
pub struct MetadataSnapshot {
    /// Workspace-relative metadata paths and their bytes.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Opaque revision that changes when any metadata file changes.
    pub revision: String,
}

/// Required destination state for a guarded write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteGuard<'a> {
    /// Only create a missing path.
    Missing,
    /// Only modify the observed revision.
    Match(&'a str),
}

/// Storage outcomes used to plan safe retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// The guarded state no longer matches the observed state.
    PreconditionFailed,
    /// The route cannot enforce the required write guard.
    GuardUnavailable,
    /// A file is visible but its bytes are unavailable without materialization.
    Unavailable,
    /// A file exceeds the configured read limit.
    FileTooLarge {
        /// App-relative path.
        path: String,
        /// Observed size in bytes.
        size_bytes: u64,
        /// Configured limit in bytes.
        max_bytes: u64,
    },
    /// The provider is unreachable.
    Offline,
    /// The provider rejected its authorization.
    AuthExpired,
    /// The provider is rate limiting requests.
    RateLimited {
        /// Optional provider delay, in seconds.
        retry_after_seconds: Option<u64>,
    },
    /// The provider has no remaining storage.
    QuotaExceeded,
    /// Access to the requested resource is denied.
    PermissionDenied,
    /// The provider rejected the operation.
    ProviderError {
        /// HTTP status, when available.
        http_status: Option<u16>,
    },
    /// The previous listing cursor cannot be used.
    LostCursor,
    /// The operation was interrupted.
    Interrupted,
    /// The operation was cancelled.
    Cancelled,
    /// The adapter could not complete a storage operation.
    Storage,
}

/// Minimal asynchronous file operations shared by the in-memory and later adapters.
pub trait StorageAdapter {
    /// Route identifier used in device-local bindings. Synthetic adapters may return None.
    fn route_id(&self) -> Option<&str>;

    /// Capabilities of this route.
    fn capabilities(&self) -> Capabilities;

    /// Start a fresh batch, discarding unpublished changes left by an abandoned sync.
    fn start_batch(&mut self) {
        self.discard_batch();
    }

    /// Publish the staged operations for a batch-capable route and return its durable checkpoint.
    ///
    /// A failed publication may require re-observing the remote. Never replay an uncertain
    /// mutation without a fresh observation. Immediate-write adapters do not use this method.
    fn commit_batch(&mut self) -> impl Future<Output = Result<String, AdapterError>> + Send {
        async { Err(AdapterError::GuardUnavailable) }
    }

    /// Discard locally staged operations after an incomplete or failed batch.
    fn discard_batch(&mut self) {}

    /// Walk visible user-content paths.
    fn list(&mut self) -> impl Future<Output = Result<Listing, AdapterError>> + Send;

    /// Read an optional file at its current revision.
    fn get(
        &mut self,
        path: &str,
    ) -> impl Future<Output = Result<Option<StoredFile>, AdapterError>> + Send;

    /// Create or replace a file under the supplied guard and return its new revision.
    fn put(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        guard: WriteGuard<'_>,
    ) -> impl Future<Output = Result<String, AdapterError>> + Send;

    /// Remove the specified revision of a file.
    fn delete(
        &mut self,
        path: &str,
        expected_revision: &str,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Read a complete, consistent metadata view for reader and registration checks.
    fn metadata(&mut self) -> impl Future<Output = Result<MetadataSnapshot, AdapterError>> + Send;

    /// Write one metadata file under a guard covering the complete metadata view.
    ///
    /// An adapter must reject a stale or unavailable guard without writing.
    fn write_metadata(
        &mut self,
        path: &str,
        bytes: Vec<u8>,
        expected_revision: &str,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Read explicit deletion records for the selected app.
    fn tombstones(
        &mut self,
    ) -> impl Future<Output = Result<Vec<DeletionRecord>, AdapterError>> + Send;

    /// Remove an observed revision and durably publish its tombstone as one operation.
    fn delete_with_tombstone(
        &mut self,
        expected_revision: &str,
        record: DeletionRecord,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Move the observed remote revision to a new recoverable staging location.
    fn stage_removal(
        &mut self,
        path: &str,
        expected_revision: &str,
        staging_key: &str,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Read durable bytes that remain immutable at the exact staging location.
    fn staged_removal(
        &mut self,
        staging_key: &str,
    ) -> impl Future<Output = Result<Option<StoredFile>, AdapterError>> + Send;

    /// Publish a tombstone only while the verified staging exists and the original is absent.
    fn publish_staged_removal(
        &mut self,
        staging_key: &str,
        record: DeletionRecord,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Remove this exact tombstone after its retention window expires.
    fn forget_tombstone(
        &mut self,
        record: &DeletionRecord,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;

    /// Atomically move an observed revision and publish the source's tombstone.
    fn move_with_tombstone(
        &mut self,
        to: &str,
        expected_revision: &str,
        record: DeletionRecord,
    ) -> impl Future<Output = Result<String, AdapterError>> + Send;

    /// Move the specified revision to an absent destination.
    fn move_file(
        &mut self,
        from: &str,
        to: &str,
        expected_revision: &str,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;
}
