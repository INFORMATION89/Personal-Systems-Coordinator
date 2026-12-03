use std::{collections::HashMap, path::PathBuf};

use psc_core::config::{HostConfig, Settings};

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
}

impl Config {
    pub(super) fn validated(self) -> Result<HostConfig, PscError> {
        let mut settings = Settings::default();
        if let Some(overrides) = self.settings {
            if let Some(bytes) = overrides.max_file_size_bytes {
                settings.max_file_size_bytes = bytes;
            }
            if let Some(bytes) = overrides.github_max_file_size_bytes {
                settings.github_max_file_size_bytes = bytes;
            }
            settings.default_sync_budget_ms = overrides.default_sync_budget_ms;
            if let Some(extensions) = overrides.allowed_extensions {
                settings.allowed_extensions = extensions;
            }
            if let Some(patterns) = overrides.ignored_names {
                settings.ignored_names = patterns;
            }
        }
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
            settings,
        };
        config.validate().map_err(PscError::from)?;
        for (field, valid) in [
            (
                "max_file_size_bytes",
                config.settings.max_file_size_bytes > 0,
            ),
            (
                "github_max_file_size_bytes",
                config.settings.github_max_file_size_bytes > 0,
            ),
            (
                "app_folder_name",
                !config
                    .app_folder_name
                    .eq_ignore_ascii_case(&config.settings.psc_metadata_dir_name),
            ),
        ] {
            if !valid {
                return Err(PscError::invalid(field));
            }
        }
        Ok(config)
    }
}
