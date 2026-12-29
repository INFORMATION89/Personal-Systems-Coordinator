//! Host configuration and the defaults defined in spec/CONFIG.md.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::error::PscError;

const SECONDS_PER_DAY: u64 = 86_400;

pub(crate) const CONFLICT_TIMESTAMP_FORMAT: &str = "YYYY-MM-DD HHmm";

pub(crate) const SHA256_ALGORITHM: &str = "sha256";

/// Host-supplied identity, paths, and provider registration details.
pub struct HostConfig {
    /// Stable lowercase application identifier.
    pub app_id: String,
    /// Application name recorded in the registry.
    pub app_display_name: String,
    /// Workspace folder owned by the app.
    pub app_folder_name: String,
    /// Version of the app-owned data format.
    pub app_format: u32,
    /// Version of the host application.
    pub app_version: String,
    /// Name of this device as supplied by the host.
    pub device_label: String,
    /// App content directory on this device.
    pub local_folder: PathBuf,
    /// Device-local PSC state directory.
    pub data_dir: PathBuf,
    /// Registration client IDs keyed by route. Connection checks the active route's entry.
    pub provider_client_ids: BTreeMap<String, String>,
    /// Workspace, sync, and transport settings.
    pub settings: Settings,
}

impl HostConfig {
    /// Check host-supplied field shape without accessing the filesystem or a provider.
    pub fn validate(&self) -> Result<(), PscError> {
        let folder = self.app_folder_name.as_str();
        let checks = [
            ("app_id", valid_app_id(&self.app_id)),
            ("app_display_name", !self.app_display_name.is_empty()),
            (
                "app_folder_name",
                valid_folder_component(folder) && folder != self.settings.psc_metadata_dir_name,
            ),
            ("app_format", self.app_format > 0),
            ("app_version", !self.app_version.is_empty()),
            ("device_label", !self.device_label.is_empty()),
            ("local_folder", !self.local_folder.as_os_str().is_empty()),
            ("data_dir", !self.data_dir.as_os_str().is_empty()),
            (
                "provider_client_ids",
                self.provider_client_ids
                    .iter()
                    .all(|(route, id)| !route.is_empty() && !id.is_empty()),
            ),
            (
                "mass_delete_percent_threshold",
                (1..=100).contains(&self.settings.mass_delete_percent_threshold),
            ),
            (
                "tombstone_overlap_seconds",
                self.settings.tombstone_overlap_seconds
                    <= u64::from(self.settings.tombstone_retention_days) * SECONDS_PER_DAY,
            ),
            ("max_file_size_bytes", self.settings.max_file_size_bytes > 0),
            (
                "github_max_file_size_bytes",
                self.settings.github_max_file_size_bytes > 0,
            ),
            (
                "app_folder_name",
                !folder.eq_ignore_ascii_case(&self.settings.psc_metadata_dir_name),
            ),
            (
                "extra_file_path",
                self.settings
                    .extra_file_path
                    .as_deref()
                    .is_none_or(valid_extra_file_path),
            ),
            (
                "extra_folder_path",
                self.settings
                    .extra_folder_path
                    .as_deref()
                    .is_none_or(valid_extra_folder_path),
            ),
        ];
        for (field, valid) in checks {
            if !valid {
                return Err(PscError::invalid(field));
            }
        }
        Ok(())
    }
}

pub(crate) fn valid_folder_component(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', ':', '\0'])
}

/// One plain relative path to a file with a name and an extension. The extension
/// is needed to name its conflict copies.
pub(crate) fn valid_extra_folder_path(path: &str) -> bool {
    path.split('/').all(valid_folder_component)
}

pub(crate) fn valid_extra_file_path(path: &str) -> bool {
    path.split('/').all(valid_folder_component)
        && path
            .rsplit('/')
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(stem, extension)| !stem.is_empty() && !extension.is_empty())
}

pub(crate) fn valid_app_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    let alphanumeric = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    bytes.next().is_some_and(alphanumeric)
        && bytes.all(|byte| alphanumeric(byte) || matches!(byte, b'_' | b'-'))
}

/// Named PSC defaults. Durations and sizes use the units in their field names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Visible workspace root name on folder-like routes.
    pub workspace_root_name: String,
    /// Visible directory reserved for PSC metadata.
    pub psc_metadata_dir_name: String,
    /// Highest PSC metadata version understood by this build.
    pub supported_format_version: u32,
    /// UTC timestamp pattern used in conflict copy names.
    pub conflict_timestamp_format: String,
    /// Content hash algorithm used for sync comparisons.
    pub hash_algorithm: String,
    /// Portable file extensions allowed for app content.
    pub allowed_extensions: Vec<String>,
    /// One app-relative file to sync by its exact path, with its conflict copies,
    /// whatever its extension. Ignore rules still apply. The match is case-sensitive.
    pub extra_file_path: Option<String>,
    /// One app-relative folder whose own `.json` files also sync.
    pub extra_folder_path: Option<String>,
    /// Globs for names that the scanner should ignore.
    pub ignored_names: Vec<String>,
    /// Days to keep deletion records.
    pub tombstone_retention_days: u32,
    /// Seconds before this device's last sync within which a deletion record still applies.
    pub tombstone_overlap_seconds: u64,
    /// Maximum percentage before a deletion batch requires confirmation.
    pub mass_delete_percent_threshold: u8,
    /// Maximum file count before a deletion batch requires confirmation.
    pub mass_delete_count_threshold: u64,
    /// Default maximum file size in bytes across routes.
    pub max_file_size_bytes: u64,
    /// Additional maximum file size in bytes on GitHub.
    pub github_max_file_size_bytes: u64,
    /// Maximum subtree requests used to read one GitHub snapshot after a truncated listing.
    pub github_max_tree_requests: u32,
    /// Total bytes of small UTF-8 files a GitHub publication sends inside its tree request.
    /// Zero sends every file as a separate blob.
    pub github_inline_content_max_bytes: u64,
    /// Default sync budget in milliseconds, if the host has set one.
    pub default_sync_budget_ms: Option<u64>,
    /// Seconds before a GitHub access token expires at which a sync renews it.
    pub github_token_refresh_margin_seconds: u64,
    /// Milliseconds device-local state waits for another connection's lock.
    pub state_busy_timeout_ms: u64,
    /// Timeout in milliseconds for a request.
    pub request_timeout_ms: u64,
    /// Maximum retries for transient failures.
    pub max_retries: u32,
    /// Initial retry backoff in milliseconds.
    pub initial_backoff_ms: u64,
    /// Maximum retry backoff in milliseconds.
    pub max_backoff_ms: u64,
    /// Maximum number of simultaneous transfers.
    pub max_concurrent_transfers: u32,
    /// Default branch for the GitHub route.
    pub github_default_branch: String,
}

impl Settings {
    /// Whether the app-relative path is a `.json` file directly in the extra folder,
    /// which includes the conflict copy of one.
    pub(crate) fn in_extra_folder(&self, path: &str) -> bool {
        let Some(folder) = self.extra_folder_path.as_deref() else {
            return false;
        };
        path.rsplit_once('/').is_some_and(|(parent, name)| {
            parent == folder
                && std::path::Path::new(name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        })
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workspace_root_name: "Personal Systems Coordinator".into(),
            psc_metadata_dir_name: "PSC".into(),
            supported_format_version: 1,
            conflict_timestamp_format: CONFLICT_TIMESTAMP_FORMAT.into(),
            hash_algorithm: SHA256_ALGORITHM.into(),
            allowed_extensions: [
                ".md", ".json", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".heic", ".svg",
            ]
            .map(String::from)
            .to_vec(),
            extra_file_path: None,
            extra_folder_path: None,
            ignored_names: [
                ".DS_Store",
                "Thumbs.db",
                "desktop.ini",
                "~$*",
                "*.tmp",
                ".~lock.*",
            ]
            .map(String::from)
            .to_vec(),
            tombstone_retention_days: 90,
            tombstone_overlap_seconds: 86_400,
            mass_delete_percent_threshold: 25,
            mass_delete_count_threshold: 50,
            max_file_size_bytes: 50 * 1024 * 1024,
            github_max_file_size_bytes: 30_000_000,
            github_max_tree_requests: 100,
            github_inline_content_max_bytes: 500_000,
            default_sync_budget_ms: None,
            github_token_refresh_margin_seconds: 300,
            state_busy_timeout_ms: 5_000,
            request_timeout_ms: 30_000,
            max_retries: 3,
            initial_backoff_ms: 1_000,
            max_backoff_ms: 30_000,
            max_concurrent_transfers: 4,
            github_default_branch: "main".into(),
        }
    }
}

impl Settings {
    /// Effective file size ceiling in bytes on the GitHub route.
    pub fn github_file_size_limit_bytes(&self) -> u64 {
        self.max_file_size_bytes
            .min(self.github_max_file_size_bytes)
    }
}
