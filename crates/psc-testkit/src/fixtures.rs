//! The fixture envelope and the fields used to prepare an offline environment.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::num::NonZeroU64;
use std::path::Path;

use psc_adapter::StoredFile;
use psc_adapter::memory::{Action, FaultKind, FaultRule, MemoryAdapter};
use serde::Deserialize;
use serde_json::{Map, Value};
use time::error::Parse;

use crate::{FakeClock, ScenarioEnvironment};

const SCHEMA_VERSION: u32 = 1;

/// One offline scenario and the data needed by its eventual engine runner.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    schema_version: u32,
    /// Stable fixture identifier.
    pub id: String,
    /// Human-readable fixture title.
    pub title: String,
    /// Optional fixture description.
    pub description: Option<String>,
    /// Required behavior covered by this scenario.
    pub covers: Vec<String>,
    /// Configuration overrides applied by the engine runner.
    #[serde(default)]
    pub config_overrides: Map<String, Value>,
    /// Initial scenario state, including the device and metadata data for the engine.
    pub initial_state: InitialState,
    #[serde(default)]
    faults: Vec<FixtureFault>,
    /// Ordered operations, including optional and explicitly null expectations.
    pub operations: Vec<Value>,
    /// Expected state and invariants checked when the engine runs.
    pub expected: Map<String, Value>,
}

/// Data at the start of a fixture.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InitialState {
    clock: String,
    /// Route named by the scenario. Absence selects the memory route.
    pub route: Option<String>,
    #[serde(default)]
    /// Starting content and fixture revisions by app-relative path.
    pub remote_files: BTreeMap<String, FixtureFile>,
    /// Starting metadata objects by workspace path.
    #[serde(default)]
    pub remote_metadata: Map<String, Value>,
    /// Starting deletion records.
    #[serde(default)]
    pub tombstones: Vec<Value>,
    /// Starting device information, files, and checkpoints.
    pub devices: Map<String, Value>,
}

/// File content and its provider-independent fixture revision.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureFile {
    /// Exact file contents.
    pub content: String,
    /// Revision used in the shared scenario.
    pub revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureFault {
    id: String,
    #[serde(with = "FixtureAction")]
    on_action: Action,
    path: Option<String>,
    occurrence: Option<NonZeroU64>,
    fault: FixtureFaultKind,
    retry_after_seconds: Option<u64>,
    http_status: Option<u16>,
    concurrent_content: Option<String>,
    omitted_paths: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(remote = "Action", rename_all = "snake_case")]
enum FixtureAction {
    List,
    Get,
    Put,
    Delete,
    Move,
    Checkpoint,
    ReplaceLocal,
    StageDelete,
    PublishTombstone,
    Any,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum FixtureFaultKind {
    Offline,
    AuthExpired,
    RateLimited,
    QuotaExceeded,
    PermissionDenied,
    #[serde(rename = "provider_5xx")]
    Provider5xx,
    PreconditionFailed,
    PartialListing,
    LostCursor,
    DuplicateListing,
    CrashProcess,
    CancelToken,
}

impl From<&FixtureFault> for FaultRule {
    fn from(value: &FixtureFault) -> Self {
        let kind = match value.fault {
            FixtureFaultKind::Offline => FaultKind::Offline,
            FixtureFaultKind::AuthExpired => FaultKind::AuthExpired,
            FixtureFaultKind::RateLimited => FaultKind::RateLimited {
                retry_after_seconds: value.retry_after_seconds,
            },
            FixtureFaultKind::QuotaExceeded => FaultKind::QuotaExceeded,
            FixtureFaultKind::PermissionDenied => FaultKind::PermissionDenied,
            FixtureFaultKind::Provider5xx => FaultKind::Provider5xx {
                http_status: value.http_status,
            },
            FixtureFaultKind::PreconditionFailed => FaultKind::PreconditionFailed {
                concurrent_content: value
                    .concurrent_content
                    .as_deref()
                    .map(|text| text.as_bytes().to_vec()),
            },
            FixtureFaultKind::PartialListing => FaultKind::PartialListing {
                omitted_paths: value.omitted_paths.clone().unwrap_or_default(),
            },
            FixtureFaultKind::LostCursor => FaultKind::LostCursor,
            FixtureFaultKind::DuplicateListing => FaultKind::DuplicateListing,
            FixtureFaultKind::CrashProcess => FaultKind::CrashProcess,
            FixtureFaultKind::CancelToken => FaultKind::CancelToken,
        };
        Self {
            id: value.id.clone(),
            action: value.on_action,
            path: value.path.clone(),
            occurrence: value.occurrence.unwrap_or(NonZeroU64::MIN),
            kind,
        }
    }
}

impl Scenario {
    #[cfg(any(unix, windows))]
    pub(crate) fn has_fault_on(&self, action: Action) -> bool {
        self.faults.iter().any(|rule| rule.on_action == action)
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn local_install_faults(&self) -> Vec<FaultRule> {
        self.faults
            .iter()
            .filter(|rule| rule.on_action == Action::ReplaceLocal)
            .map(FaultRule::from)
            .collect()
    }

    /// Start a clock at the fixture's timestamp.
    pub fn clock(&self) -> Result<FakeClock, Parse> {
        FakeClock::from_rfc3339(&self.initial_state.clock)
    }

    /// Decode the faults for replay at the appropriate provider boundaries.
    #[must_use]
    pub fn fault_rules(&self) -> Vec<FaultRule> {
        self.faults.iter().map(FaultRule::from).collect()
    }

    /// Decode initial device data for an engine replay.
    #[cfg(any(unix, windows))]
    pub fn devices(&self) -> serde_json::Result<BTreeMap<String, crate::model::InitialDevice>> {
        self.initial_state
            .devices
            .iter()
            .map(|(name, device)| Ok((name.clone(), serde_json::from_value(device.clone())?)))
            .collect()
    }

    /// Seed a fresh clock and remote adapter without mutating the fixture.
    pub fn prepare(&self) -> Result<ScenarioEnvironment, Parse> {
        let clock = self.clock()?;
        let files = self
            .initial_state
            .remote_files
            .iter()
            .map(|(path, file)| {
                let stored = StoredFile {
                    bytes: file.content.as_bytes().to_vec(),
                    revision: file.revision.clone(),
                };
                (path.clone(), stored)
            })
            .collect();
        let faults = self.fault_rules();
        Ok(ScenarioEnvironment {
            clock,
            remote: MemoryAdapter::new(files, faults),
        })
    }
}

/// Load fixture JSON files in filename order. CI validates the full JSON Schema separately.
pub fn load_scenarios(directory: &Path) -> io::Result<Vec<Scenario>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            paths.push(path);
        }
    }
    paths.sort_unstable();
    if paths.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: no scenario files", directory.display()),
        ));
    }
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path)?;
            let invalid = |message: &str| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {message}", path.display()),
                )
            };
            let scenario: Scenario =
                serde_json::from_slice(&bytes).map_err(|error| invalid(&error.to_string()))?;
            if scenario.schema_version != SCHEMA_VERSION
                || path.file_stem().and_then(|stem| stem.to_str()) != Some(scenario.id.as_str())
            {
                return Err(invalid(
                    "unsupported schema version or mismatched fixture ID",
                ));
            }
            Ok(scenario)
        })
        .collect()
}
