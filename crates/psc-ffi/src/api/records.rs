use psc_core::metadata::{AppRegistryEntry, DeviceStatus, WorkspaceMetadata};
use psc_state::ConflictCopy;

/// The identity and format of a verified workspace.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct WorkspaceInfo {
    /// The UUID stored in the workspace.
    pub workspace_id: String,
    /// Workspace metadata format.
    pub format: u32,
    /// Minimum reader format.
    pub min_reader_format: u32,
    /// Creation timestamp in RFC 3339 format.
    pub created_at: String,
    /// App that initialized the workspace.
    pub created_by_app: String,
}

impl From<WorkspaceMetadata> for WorkspaceInfo {
    fn from(value: WorkspaceMetadata) -> Self {
        Self {
            workspace_id: value.workspace_id,
            format: value.format.get(),
            min_reader_format: value.min_reader_format.get(),
            created_at: value.created_at,
            created_by_app: value.created_by_app,
        }
    }
}

/// A registered application and its workspace folder.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct AppInfo {
    /// Stable application identifier.
    pub app_id: String,
    /// Name registered by the host.
    pub display_name: String,
    /// Directory owned by the application.
    pub folder: String,
    /// Application content format.
    pub app_format: u32,
}

impl From<AppRegistryEntry> for AppInfo {
    fn from(value: AppRegistryEntry) -> Self {
        Self {
            app_id: value.app_id,
            display_name: value.display_name,
            folder: value.folder,
            app_format: value.app_format.get(),
        }
    }
}

/// A device that has synchronized this app.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct DeviceInfo {
    /// Stable device UUID.
    pub device_id: String,
    /// User-supplied device name.
    pub label: String,
    /// Device platform identifier.
    pub platform: String,
    /// Version of the consuming application.
    pub app_version: String,
    /// Version of the PSC library on the device.
    pub psc_version: String,
    /// Last recorded completed sync time in RFC 3339 format.
    pub last_sync_at: String,
}

impl From<DeviceStatus> for DeviceInfo {
    fn from(value: DeviceStatus) -> Self {
        Self {
            device_id: value.device_id,
            label: value.label,
            platform: value.platform,
            app_version: value.app_version,
            psc_version: value.psc_version,
            last_sync_at: value.last_sync_at,
        }
    }
}

/// Current connection state and last persisted sync time.
#[derive(Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct Status {
    /// Whether this handle has completed the workspace connection handshake.
    pub connected: bool,
    /// Route kind bound to the database, when present.
    pub route: Option<String>,
    /// Last completed sync time in RFC 3339 format.
    pub last_sync_at: Option<String>,
    /// Whether a sync cycle is running in this handle.
    pub syncing: bool,
    /// Most recent sync report from this handle.
    pub last_report: Option<super::SyncReport>,
}

/// Persisted conflict paths relative to app content.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct ConflictInfo {
    /// Original file path.
    pub path: String,
    /// Location of the retained copy.
    pub copy_path: String,
    /// Whether this copy is still staged.
    pub pending: bool,
}

impl From<ConflictCopy> for ConflictInfo {
    fn from(value: ConflictCopy) -> Self {
        Self {
            path: value.path,
            copy_path: value.copy_path,
            pending: value.staged,
        }
    }
}
