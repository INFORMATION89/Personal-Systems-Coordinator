//! JSON data models for the workspace formats in spec/schemas.
//!
//! String tokens retain their wire spelling. File readers must validate the
//! schema constraints and check reader compatibility before using the data.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PscError;

/// The shared compatibility field, readable before parsing a complete record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ReaderRequirement {
    /// Minimum PSC format version required by the file.
    pub min_reader_format: NonZeroU32,
}

impl ReaderRequirement {
    /// Reject a file that needs a newer PSC reader before it can be changed.
    pub fn check(&self, supported_format: u32) -> Result<(), PscError> {
        let found_format = self.min_reader_format.get();
        if found_format > supported_format {
            return Err(PscError::UpdateRequired {
                found_format,
                supported_format,
            });
        }
        Ok(())
    }
}

/// Workspace identity written once at creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMetadata {
    /// PSC format version used to write the file.
    pub format: NonZeroU32,
    /// Minimum PSC format version required to read the file.
    pub min_reader_format: NonZeroU32,
    /// Workspace UUID in wire format.
    pub workspace_id: String,
    /// Creation time in RFC 3339 wire format.
    pub created_at: String,
    /// App ID of the workspace creator.
    pub created_by_app: String,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// An application's registry entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRegistryEntry {
    /// PSC format version used to write the file.
    pub format: NonZeroU32,
    /// Minimum PSC format version required to read the file.
    pub min_reader_format: NonZeroU32,
    /// Stable application ID.
    pub app_id: String,
    /// Host-supplied application name.
    pub display_name: String,
    /// Workspace folder owned by this app.
    pub folder: String,
    /// Version of the app's own file format.
    pub app_format: NonZeroU32,
    /// File declarations reserved for future app sharing.
    pub published: Vec<PublishedFile>,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// A declared file and its permitted readers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedFile {
    /// Path relative to the owner's workspace folder.
    pub path: String,
    /// Application IDs allowed to read the file.
    pub readers: Vec<String>,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One device's status for an app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceStatus {
    /// PSC format version used to write the file.
    pub format: NonZeroU32,
    /// Minimum PSC format version required to read the file.
    pub min_reader_format: NonZeroU32,
    /// Device UUID in wire format.
    pub device_id: String,
    /// Label supplied by the host.
    pub label: String,
    /// Host operating system identifier.
    pub platform: String,
    /// Host application version.
    pub app_version: String,
    /// Version of the embedded PSC library.
    pub psc_version: String,
    /// Last completed sync time in RFC 3339 wire format.
    pub last_sync_at: String,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One deletion record in a tombstone JSON Lines file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    /// POSIX path relative to the app's workspace folder.
    pub path: String,
    /// Content hash in sha256 wire format.
    pub content_hash: String,
    /// Deletion time in RFC 3339 wire format.
    pub deleted_at: String,
    /// Future schema fields. Known field names belong in the typed fields above.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}
