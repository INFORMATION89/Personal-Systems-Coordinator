use std::fmt;

use psc_core::error::PscError as CoreError;
use psc_state::StateError;

/// Structured failures reported to a host without provider payloads or absolute paths.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum PscError {
    /// The provider is unreachable.
    Offline,
    /// The user must sign in again.
    AuthExpired,
    /// The provider has paused requests.
    RateLimited {
        /// Delay until the next attempt, when known.
        retry_after_seconds: Option<u64>,
    },
    /// The provider has no space for the operation.
    QuotaExceeded,
    /// The platform or provider refused the request.
    PermissionDenied,
    /// Unclassified provider failure.
    ProviderError {
        /// Optional HTTP status.
        http_status: Option<u16>,
    },
    /// A deletion batch requires approval.
    ConfirmationRequired {
        /// Proposed deletion count.
        pending_deletions: u64,
        /// Eligible file count.
        total_files: u64,
    },
    /// The workspace needs a newer reader.
    UpdateRequired {
        /// Minimum reader format advertised by the workspace.
        found_format: u32,
        /// Maximum version this reader understands.
        supported_format: u32,
    },
    /// The device already selected a different route.
    RouteMismatch {
        /// Previously bound route.
        expected_route: String,
        /// Route requested by the host.
        requested_route: String,
    },
    /// A workspace folder is already owned by another application.
    FolderNameConflict {
        /// Name of the conflicting workspace folder.
        folder: String,
        /// App ID of its registered owner.
        owner_app_id: String,
    },
    /// GitHub requires a private repository.
    PublicRepoRejected,
    /// A file exceeded the applicable size ceiling.
    FileTooLarge {
        /// App-relative file path.
        path: String,
        /// Observed length in bytes.
        size_bytes: u64,
        /// Maximum file length in bytes.
        max_bytes: u64,
    },
    /// The operation reached its cancellation or time limit.
    Cancelled,
    /// Another sync holds the device-local lock.
    SyncInProgress,
    /// A host-supplied configuration field is invalid.
    InvalidConfig {
        /// Name of the invalid field.
        field: String,
    },
    /// Workspace metadata is invalid.
    CorruptMetadata {
        /// Workspace-relative metadata path.
        path: String,
    },
    /// The storage operation failed.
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
    pub(super) fn invalid(field: &str) -> Self {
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

impl From<CoreError> for PscError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Offline => Self::Offline,
            CoreError::AuthExpired => Self::AuthExpired,
            CoreError::RateLimited {
                retry_after_seconds,
            } => Self::RateLimited {
                retry_after_seconds,
            },
            CoreError::QuotaExceeded => Self::QuotaExceeded,
            CoreError::PermissionDenied => Self::PermissionDenied,
            CoreError::ProviderError { http_status } => Self::ProviderError { http_status },
            CoreError::ConfirmationRequired {
                pending_deletions,
                total_files,
            } => Self::ConfirmationRequired {
                pending_deletions,
                total_files,
            },
            CoreError::UpdateRequired {
                found_format,
                supported_format,
            } => Self::UpdateRequired {
                found_format,
                supported_format,
            },
            CoreError::RouteMismatch {
                expected_route,
                requested_route,
            } => Self::RouteMismatch {
                expected_route,
                requested_route,
            },
            CoreError::FolderNameConflict {
                folder,
                owner_app_id,
            } => Self::FolderNameConflict {
                folder,
                owner_app_id,
            },
            CoreError::PublicRepoRejected => Self::PublicRepoRejected,
            CoreError::FileTooLarge {
                path,
                size_bytes,
                max_bytes,
            } => Self::FileTooLarge {
                path,
                size_bytes,
                max_bytes,
            },
            CoreError::Cancelled => Self::Cancelled,
            CoreError::SyncInProgress => Self::SyncInProgress,
            CoreError::InvalidConfig { field } => Self::InvalidConfig { field },
            CoreError::CorruptMetadata { path } => Self::CorruptMetadata { path },
            CoreError::StorageError => Self::StorageError,
        }
    }
}

impl From<StateError> for PscError {
    fn from(error: StateError) -> Self {
        match error {
            StateError::Storage | StateError::PendingOperationChanged => Self::StorageError,
            StateError::SyncInProgress => Self::SyncInProgress,
            StateError::WrongScope => Self::WrongScope,
            StateError::PendingRecovery => Self::PendingRecovery,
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
