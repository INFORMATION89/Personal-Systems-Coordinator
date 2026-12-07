//! Typed fixture pieces shared by every adapter's scenario harness.

use std::collections::BTreeMap;
use std::io;

use psc_core::{config::Settings, sync::SyncStatus};
use psc_state::{BaseEntry, Snapshot, StateStore};
use serde::Deserialize;
use serde_json::{Map, Value, json};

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

/// Device observations used by all scenario replay routes.
pub struct DeviceOutcome<'a> {
    /// File bytes seen by the local scanner.
    pub files: &'a BTreeMap<String, Vec<u8>>,
    /// Device-local sync state.
    pub store: &'a mut StateStore,
    /// Most recent sync report.
    pub status: &'a SyncStatus,
    /// Last public error code, or null after success.
    pub error: &'a Value,
}

impl DeviceOutcome<'_> {
    /// Compare the fields selected by the fixture.
    pub fn check(
        &mut self,
        expected: &Map<String, Value>,
        revision: impl Fn(&str, &str) -> String,
    ) -> io::Result<()> {
        let Snapshot {
            bases, checkpoint, ..
        } = self.store.snapshot().map_err(io::Error::other)?;
        for (field, expected) in expected {
            let actual = match field.as_str() {
                "checkpoint" => json!(checkpoint),
                "last_report" => {
                    check_report(self.status, expected)?;
                    continue;
                }
                "last_error" => self.error.clone(),
                "conflicts" => json!(
                    self.store
                        .try_sync()
                        .and_then(|session| session.list_conflicts())
                        .map_err(io::Error::other)?
                        .into_iter()
                        .map(|entry| entry.copy_path)
                        .collect::<Vec<_>>()
                ),
                "base_state" => {
                    check_bases(&bases, expected, &revision)?;
                    continue;
                }
                "local_files" => json!(
                    self.files
                        .iter()
                        .map(|(path, bytes)| Ok((
                            path,
                            std::str::from_utf8(bytes).map_err(io::Error::other)?
                        )))
                        .collect::<io::Result<BTreeMap<_, _>>>()?
                ),
                _ => return Err(invalid(format!("unsupported device assertion: {field}"))),
            };
            equal(field, expected, &actual)?;
        }
        Ok(())
    }
}

fn check_report(status: &SyncStatus, expected: &Value) -> io::Result<()> {
    let report = serde_json::to_value(status.last_report())?;
    for (name, value) in object(expected)? {
        equal(name, value, &report[name])?;
    }
    Ok(())
}

fn check_bases(
    bases: &BTreeMap<String, BaseEntry>,
    expected: &Value,
    revision: impl Fn(&str, &str) -> String,
) -> io::Result<()> {
    let mut expected = object(expected)?.clone();
    for (path, base) in &mut expected {
        let value = base["revision"]
            .as_str()
            .ok_or_else(|| invalid("invalid fixture revision"))?;
        base["revision"] = json!(revision(path, value));
    }
    let actual = bases
        .iter()
        .map(|(path, base)| {
            (
                path,
                json!({"content_hash": base.content_hash, "revision": base.revision}),
            )
        })
        .collect::<BTreeMap<_, _>>();
    equal("base_state", &json!(expected), &json!(actual))
}

pub(crate) fn object(value: &Value) -> io::Result<&Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| invalid("expected an object"))
}

pub(crate) fn equal(field: &str, expected: &Value, actual: &Value) -> io::Result<()> {
    if expected == actual {
        Ok(())
    } else {
        Err(invalid(format!(
            "{field}: expected {expected}, got {actual}"
        )))
    }
}

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
