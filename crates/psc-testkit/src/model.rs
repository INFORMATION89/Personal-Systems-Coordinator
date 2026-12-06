//! Typed fixture pieces shared by every adapter's scenario harness.

use std::collections::BTreeMap;

use psc_core::config::Settings;
use serde::Deserialize;

/// A device's stored state at the start of a fixture.
#[derive(Deserialize)]
pub struct InitialDevice {
    pub device_id: String,
    pub label: String,
    #[serde(default = "default_platform")]
    pub platform: String,
    #[serde(default)]
    pub local_files: BTreeMap<String, String>,
    #[serde(default)]
    pub base_state: BTreeMap<String, FixtureBase>,
    pub checkpoint: Option<String>,
    pub last_sync_at: Option<String>,
    pub bound_route: Option<String>,
}

fn default_platform() -> String {
    "macos".into()
}

/// The last agreed version of one file.
#[derive(Deserialize)]
pub struct FixtureBase {
    pub content_hash: String,
    pub revision: String,
}

/// One scripted step.
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    LocalWrite {
        device: String,
        path: String,
        content: String,
    },
    LocalDelete {
        device: String,
        path: String,
    },
    LocalRename {
        device: String,
        from_path: String,
        to_path: String,
    },
    CancelSync {
        device: String,
    },
    ConnectRoute {
        device: String,
        route: String,
        expect_error: Option<String>,
    },
    ConfirmPendingDeletions {
        device: String,
    },
    Sync {
        device: String,
        expect_error: Option<String>,
    },
    RemoteWrite {
        path: String,
        content: String,
    },
    AdvanceClock {
        seconds: Option<i64>,
        days: Option<i64>,
    },
}

/// The settings a fixture may change.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsOverrides {
    mass_delete_percent_threshold: Option<u8>,
    mass_delete_count_threshold: Option<u64>,
    max_file_size_bytes: Option<u64>,
    max_retries: Option<u32>,
    default_sync_budget_ms: Option<u64>,
}

impl SettingsOverrides {
    /// Default settings with the overrides applied.
    #[must_use]
    pub fn apply(&self) -> Settings {
        let mut settings = Settings::default();
        settings.mass_delete_percent_threshold = self
            .mass_delete_percent_threshold
            .unwrap_or(settings.mass_delete_percent_threshold);
        settings.mass_delete_count_threshold = self
            .mass_delete_count_threshold
            .unwrap_or(settings.mass_delete_count_threshold);
        settings.max_file_size_bytes = self
            .max_file_size_bytes
            .unwrap_or(settings.max_file_size_bytes);
        settings.max_retries = self.max_retries.unwrap_or(settings.max_retries);
        settings.default_sync_budget_ms = self.default_sync_budget_ms;
        settings
    }
}
