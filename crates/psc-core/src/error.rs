//! Machine-readable error codes defined in spec/ERRORS.md.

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
    },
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
}
