use std::{collections::HashMap, path::PathBuf, time::Duration};

use psc_core::config::{HostConfig, Settings};
use psc_github::RepositoryConfig;
use psc_transport::HttpSettings;

use super::PscError;

/// App and device configuration supplied by the consuming application.
#[derive(uniffi::Record)]
pub struct Config {
    /// Stable lowercase application identifier.
    pub app_id: String,
    /// Display name recorded in the shared registry.
    pub app_display_name: String,
    /// App's directory within the shared workspace.
    pub app_folder_name: String,
    /// Version of app content understood by this host.
    pub app_format: u32,
    /// Version of the consuming application.
    pub app_version: String,
    /// User-supplied name of this device.
    pub device_label: String,
    /// Directory containing the app's local content.
    pub local_folder: String,
    /// Private directory for device-local state, outside synchronized content.
    pub data_dir: String,
    /// Provider registration client IDs keyed by route.
    pub provider_client_ids: HashMap<String, String>,
    /// Optional overrides to the engine's documented defaults.
    pub settings: Option<ConfigOverrides>,
}

/// Optional host limits and scan rules. Absent values use PSC defaults.
#[derive(Default, uniffi::Record)]
pub struct ConfigOverrides {
    /// Effective size ceiling for an application file.
    pub max_file_size_bytes: Option<u64>,
    /// Maximum size of a file on the GitHub route.
    pub github_max_file_size_bytes: Option<u64>,
    /// Default background time budget in milliseconds.
    pub default_sync_budget_ms: Option<u64>,
    /// Complete replacement for the default extension allowlist, if provided.
    pub allowed_extensions: Option<Vec<String>>,
    /// Complete replacement for the default ignore patterns, if provided.
    pub ignored_names: Option<Vec<String>>,
    /// One file, relative to the app folder, to sync by its exact path together
    /// with its conflict copies, whatever its extension.
    #[uniffi(default = None)]
    pub extra_file_path: Option<String>,
    /// One app-relative folder whose own `.json` files also sync.
    #[uniffi(default = None)]
    pub extra_folder_path: Option<String>,
}

impl Config {
    pub(super) fn validated(self) -> Result<HostConfig, PscError> {
        let config = HostConfig {
            app_id: self.app_id,
            app_display_name: self.app_display_name,
            app_folder_name: self.app_folder_name,
            app_format: self.app_format,
            app_version: self.app_version,
            device_label: self.device_label,
            local_folder: PathBuf::from(self.local_folder),
            data_dir: PathBuf::from(self.data_dir),
            provider_client_ids: self.provider_client_ids.into_iter().collect(),
            settings: self.settings.unwrap_or_default().resolve(),
        };
        config.validate()?;
        Ok(config)
    }
}

impl ConfigOverrides {
    fn resolve(self) -> Settings {
        let defaults = Settings::default();
        Settings {
            max_file_size_bytes: self
                .max_file_size_bytes
                .unwrap_or(defaults.max_file_size_bytes),
            github_max_file_size_bytes: self
                .github_max_file_size_bytes
                .unwrap_or(defaults.github_max_file_size_bytes),
            default_sync_budget_ms: self.default_sync_budget_ms,
            allowed_extensions: self
                .allowed_extensions
                .unwrap_or(defaults.allowed_extensions),
            ignored_names: self.ignored_names.unwrap_or(defaults.ignored_names),
            extra_file_path: self.extra_file_path,
            extra_folder_path: self.extra_folder_path,
            ..defaults
        }
    }
}

/// Transport limits derived from engine settings.
pub fn http_settings(settings: &Settings) -> HttpSettings {
    HttpSettings {
        timeout: Duration::from_millis(settings.request_timeout_ms),
        max_retries: settings.max_retries,
        initial_backoff: Duration::from_millis(settings.initial_backoff_ms),
        max_backoff: Duration::from_millis(settings.max_backoff_ms),
    }
}

/// Repository identity and the limits derived from engine settings.
pub fn repository_config(
    owner: String,
    name: String,
    branch: String,
    user_agent: String,
    settings: &Settings,
) -> RepositoryConfig {
    RepositoryConfig {
        owner,
        name,
        branch,
        user_agent,
        max_response_bytes: settings.max_file_size_bytes,
        max_file_bytes: settings.github_file_size_limit_bytes(),
        max_tree_requests: settings.github_max_tree_requests,
        max_inline_bytes: settings.github_inline_content_max_bytes,
    }
}
