//! Provider-neutral storage interfaces and an offline test adapter.

#![forbid(unsafe_code)]

pub mod memory;

use std::future::Future;

/// Storage capabilities used to select an engine strategy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Supports a guarded write against an observed revision or absence.
    pub conditional_write: bool,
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
    /// Whether the listing included every visible path.
    pub complete: bool,
    /// An opaque checkpoint for this observation, when the adapter supplies one.
    pub checkpoint: Option<String>,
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
    /// Capabilities of this route.
    fn capabilities(&self) -> Capabilities;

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

    /// Move the specified revision to an absent destination.
    fn move_file(
        &mut self,
        from: &str,
        to: &str,
        expected_revision: &str,
    ) -> impl Future<Output = Result<(), AdapterError>> + Send;
}
