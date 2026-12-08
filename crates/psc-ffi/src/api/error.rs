use psc_core::error::PscError;

// Declares the shape of the core error for UniFFI. The compiler rejects any
// mismatch with the core enum, so the two cannot drift apart.
#[uniffi::remote(Error)]
pub enum PscError {
    Offline,
    AuthExpired,
    RateLimited {
        retry_after_seconds: Option<u64>,
    },
    QuotaExceeded,
    PermissionDenied,
    ProviderError {
        http_status: Option<u16>,
    },
    ConfirmationRequired {
        pending_deletions: u64,
        total_files: u64,
        batch_id: String,
    },
    StaleDeletionBatch,
    UpdateRequired {
        found_format: u32,
        supported_format: u32,
    },
    RouteMismatch {
        expected_route: String,
        requested_route: String,
    },
    FolderNameConflict {
        folder: String,
        owner_app_id: String,
    },
    PublicRepoRejected,
    FileTooLarge {
        path: String,
        size_bytes: u64,
        max_bytes: u64,
    },
    Cancelled,
    SyncInProgress,
    InvalidConfig {
        field: String,
    },
    CorruptMetadata {
        path: String,
    },
    StorageError,
    NotConnected,
    CredentialStorage,
    GuardUnavailable,
    LocalCleanupFailed,
    WrongScope,
    PendingRecovery,
}
