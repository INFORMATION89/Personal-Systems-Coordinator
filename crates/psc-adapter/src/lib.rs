//! Provider-neutral storage interfaces and an offline test adapter.

#![forbid(unsafe_code)]

pub mod memory;

use std::collections::BTreeMap;
use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A storage route's supported write, removal, and publication strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capabilities {
    /// Only guarded creation of absent files is available.
    CreateOnly,
    /// Guarded replacements and recoverable staged removals take effect immediately.
    Journaled,
    /// Guarded writes, moves and removals with tombstones take effect immediately.
    Atomic,
    /// Guarded writes, moves and removals with tombstones publish in one batch.
    Batched,
}

impl Capabilities {
    /// Whether a removal with its tombstone or a rename can be applied atomically.
    #[must_use]
    pub const fn removes_atomically(self) -> bool {
        matches!(self, Self::Atomic | Self::Batched)
    }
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
///
/// This is also the wire record in a tombstone JSON Lines file. The device comes from the
/// file name, so it is not part of the wire form.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeletionRecord {
    /// App-relative file path.
    pub path: String,
    /// Hash of the removed bytes in sha256 wire format.
    pub content_hash: String,
    /// UTC deletion time in RFC 3339 format.
    pub deleted_at: String,
    /// Device that published the record.
    #[serde(skip)]
    pub device_id: String,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl DeletionRecord {
    /// This record attributed to the device whose file it was read from.
    #[must_use]
    pub fn from_device(self, device: &str) -> Self {
        Self {
            device_id: device.into(),
            ..self
        }
    }

    /// Whether both records name the same removed file version.
    #[must_use]
    pub fn same_version(&self, other: &Self) -> bool {
        self.path == other.path
            && self.content_hash == other.content_hash
            && self.deleted_at == other.deleted_at
    }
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

/// A guarded mutation of adapter content or metadata.
pub enum Change<'a> {
    /// Create or replace an application file.
    Put {
        /// App-relative name.
        path: &'a str,
        /// Exact file bytes.
        bytes: Vec<u8>,
        /// Required destination state.
        guard: WriteGuard<'a>,
    },
    /// Write metadata under a guard covering the complete metadata view.
    WriteMetadata {
        /// Workspace-relative metadata name.
        path: &'a str,
        /// Exact record bytes.
        bytes: Vec<u8>,
        /// Revision of the observed metadata view.
        expected: &'a str,
    },
    /// Apply one step in removal and tombstone publication.
    Remove(RemovalChange<'a>),
    /// Move an observed revision to an absent destination and record its source removal.
    Move {
        /// Absent app-relative destination.
        to: &'a str,
        /// Required source revision.
        expected: &'a str,
        /// Tombstone of the source.
        record: DeletionRecord,
    },
    /// Forget the exact expired deletion record.
    ForgetTombstone(&'a DeletionRecord),
}

impl<'a> Change<'a> {
    /// Create or replace a file using the required destination state.
    #[must_use]
    pub const fn put(path: &'a str, bytes: Vec<u8>, guard: WriteGuard<'a>) -> Self {
        Self::Put { path, bytes, guard }
    }

    /// Update one file using the observed revision of the complete metadata view.
    #[must_use]
    pub const fn write_metadata(path: &'a str, bytes: Vec<u8>, expected: &'a str) -> Self {
        Self::WriteMetadata {
            path,
            bytes,
            expected,
        }
    }

    /// Remove the guarded revision and publish its tombstone atomically.
    #[must_use]
    pub fn remove_atomic(expected: &'a str, record: DeletionRecord) -> Self {
        Self::Remove(RemovalChange::Atomic { expected, record })
    }

    /// Stage the guarded revision under a durably journaled key.
    #[must_use]
    pub const fn stage_removal(path: &'a str, expected: &'a str, key: &'a str) -> Self {
        Self::Remove(RemovalChange::Stage {
            path,
            expected,
            key,
        })
    }

    /// Publish the tombstone after verifying durable staging.
    #[must_use]
    pub fn publish_removal(key: &'a str, record: DeletionRecord) -> Self {
        Self::Remove(RemovalChange::Publish { key, record })
    }

    /// Move the guarded revision and publish the source tombstone.
    #[must_use]
    pub fn move_to(to: &'a str, expected: &'a str, record: DeletionRecord) -> Self {
        Self::Move {
            to,
            expected,
            record,
        }
    }
}

/// Removal phases supported by atomic and journaled routes.
pub enum RemovalChange<'a> {
    /// Remove the observed file and publish its tombstone atomically.
    Atomic {
        /// Required source revision.
        expected: &'a str,
        /// Tombstone of the removed file.
        record: DeletionRecord,
    },
    /// Stage one guarded revision after the caller durably records the plan.
    Stage {
        /// App-relative source path.
        path: &'a str,
        /// Required source revision.
        expected: &'a str,
        /// Unique backup location recorded by the caller.
        key: &'a str,
    },
    /// Publish once the caller verified staging and durably recorded that evidence.
    Publish {
        /// Location of the durable staged bytes.
        key: &'a str,
        /// Original tombstone. The adapter rechecks staging and source absence.
        record: DeletionRecord,
    },
}

/// What a successful mutation returns to the caller.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    /// New file revision, returned by a put or move.
    Revision(String),
    /// Metadata or removal completed without a new file revision.
    Done,
}

impl Applied {
    /// Extract the revision required after a put or move.
    pub fn revision(self) -> Result<String, AdapterError> {
        match self {
            Self::Revision(value) => Ok(value),
            Self::Done => Err(AdapterError::Storage),
        }
    }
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

    /// Apply one guarded change. Batch routes return a provisional result until commit.
    fn apply(
        &mut self,
        change: Change<'_>,
    ) -> impl Future<Output = Result<Applied, AdapterError>> + Send;

    /// Read a complete, consistent metadata view for reader and registration checks.
    fn metadata(&mut self) -> impl Future<Output = Result<MetadataSnapshot, AdapterError>> + Send;

    /// Read explicit deletion records for the selected app.
    fn tombstones(
        &mut self,
    ) -> impl Future<Output = Result<Vec<DeletionRecord>, AdapterError>> + Send;

    /// Read immutable recovery bytes at a previously recorded staging location.
    fn staged_removal(
        &mut self,
        _staging_key: &str,
    ) -> impl Future<Output = Result<Option<StoredFile>, AdapterError>> + Send {
        async { Err(AdapterError::GuardUnavailable) }
    }
}
