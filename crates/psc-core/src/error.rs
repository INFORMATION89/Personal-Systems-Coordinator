//! Machine-readable error codes defined in spec/ERRORS.md.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Structured failure data. The consuming app supplies localized text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum PscError {
    /// The network or provider cannot be reached.
    Offline,
    /// User authorization must be renewed.
    AuthExpired,
    /// The provider rejected further requests for now.
    RateLimited {
        /// Provider-supplied delay in seconds.
        #[serde(skip_serializing_if = "Option::is_none")]
        retry_after_seconds: Option<u64>,
    },
    /// The provider has no remaining storage quota.
    QuotaExceeded,
    /// The route lacks permission for the operation.
    PermissionDenied,
    /// The provider returned an otherwise unclassified error.
    ProviderError {
        /// HTTP status code, if available.
        #[serde(skip_serializing_if = "Option::is_none")]
        http_status: Option<u16>,
    },
    /// The deletion guard requires user confirmation.
    ConfirmationRequired {
        /// Number of proposed deletions.
        pending_deletions: u64,
        /// Number of files in the app.
        total_files: u64,
        /// Identifier of this exact batch; pass it back to confirm the batch.
        batch_id: String,
    },
    /// The deletion batch being confirmed is no longer the one awaiting approval.
    StaleDeletionBatch,
    /// The metadata requires a newer PSC reader.
    UpdateRequired {
        /// Minimum reader version required by the metadata.
        found_format: u32,
        /// Highest reader version supported locally.
        supported_format: u32,
    },
    /// The requested route differs from the bound route.
    RouteMismatch {
        /// Identifier of the bound route.
        expected_route: String,
        /// Identifier of the requested route.
        requested_route: String,
    },
    /// Another app has registered the folder.
    FolderNameConflict {
        /// Workspace folder name.
        folder: String,
        /// App ID that owns the folder.
        owner_app_id: String,
    },
    /// A GitHub repository must be private.
    PublicRepoRejected,
    /// A file exceeds the effective route ceiling.
    FileTooLarge {
        /// App-relative file path.
        path: String,
        /// Observed file size in bytes.
        size_bytes: u64,
        /// Effective limit in bytes.
        max_bytes: u64,
    },
    /// The caller cancelled sync or its time budget expired.
    Cancelled,
    /// Another sync operation holds the device-local lock.
    SyncInProgress,
    /// A host-supplied configuration field is invalid.
    InvalidConfig {
        /// Configuration field name.
        field: String,
    },
    /// A workspace metadata file is malformed.
    CorruptMetadata {
        /// Workspace-relative metadata path.
        path: String,
    },
    /// A local storage operation failed.
    StorageError,
    /// This handle has no active connection.
    NotConnected,
    /// The host secure store could not complete the credential operation.
    CredentialStorage,
    /// The host cannot guarantee coordinated writes for the requested files.
    GuardUnavailable,
    /// The connection was removed, but the host could not finish local cleanup.
    LocalCleanupFailed,
    /// This database belongs to a different workspace or app.
    WrongScope,
    /// Interrupted operations still need recovery through the connected route.
    PendingRecovery,
}

impl PscError {
    /// An invalid host-supplied configuration field.
    #[must_use]
    pub fn invalid(field: &str) -> Self {
        Self::InvalidConfig {
            field: field.into(),
        }
    }
}

impl fmt::Display for PscError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Rich variants cross UniFFI as structured data. Display emits only a stable code.
        output.write_str(match self {
            Self::Offline => "offline",
            Self::AuthExpired => "auth_expired",
            Self::RateLimited { .. } => "rate_limited",
            Self::QuotaExceeded => "quota_exceeded",
            Self::PermissionDenied => "permission_denied",
            Self::ProviderError { .. } => "provider_error",
            Self::ConfirmationRequired { .. } => "confirmation_required",
            Self::StaleDeletionBatch => "stale_deletion_batch",
            Self::UpdateRequired { .. } => "update_required",
            Self::RouteMismatch { .. } => "route_mismatch",
            Self::FolderNameConflict { .. } => "folder_name_conflict",
            Self::PublicRepoRejected => "public_repo_rejected",
            Self::FileTooLarge { .. } => "file_too_large",
            Self::Cancelled => "cancelled",
            Self::SyncInProgress => "sync_in_progress",
            Self::InvalidConfig { .. } => "invalid_config",
            Self::CorruptMetadata { .. } => "corrupt_metadata",
            Self::StorageError => "storage_error",
            Self::NotConnected => "not_connected",
            Self::CredentialStorage => "credential_storage",
            Self::GuardUnavailable => "guard_unavailable",
            Self::LocalCleanupFailed => "local_cleanup_failed",
            Self::WrongScope => "wrong_scope",
            Self::PendingRecovery => "pending_recovery",
        })
    }
}

impl std::error::Error for PscError {}
