//! Execution and assertions for the supported offline sync scenarios.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use psc_adapter::memory::{Action, FaultKind, MemoryAdapter};
use psc_adapter::{AdapterError, DeletionRecord};
use psc_core::config::Settings;
use psc_core::scanner::ScanResult;
use psc_core::sync::{self, ConflictContext, LocalFiles, SyncError, content_hash};
use psc_core::workspace::{self, AppProfile};
use psc_state::{BaseEntry, IndexEntry, PathChange, Progress, Scope, Snapshot, StateStore};
use serde::Deserialize;
use serde_json::{Value, json};
use time::{OffsetDateTime, SignedDuration};

use crate::{Scenario, ScenarioEnvironment};

const WORKSPACE_ID: &str = "04e1d088-aa61-4f06-aa69-ff36909f2925";
const APP_ID: &str = "commonplace";
const APP_NAME: &str = "Commonplace";
const HOST_APP_VERSION: &str = "1.0.0";

pub(crate) fn supports(id: &str) -> bool {
    matches!(
        id,
        "row_1_unchanged"
            | "row_2_upload"
            | "row_3_download"
            | "row_4_identical_edits"
            | "create_local_upload"
            | "create_remote_download"
            | "create_race_matching_bytes"
            | "download_interrupted_before_install"
            | "crash_before_checkpoint"
            | "crash_recovery"
            | "duplicate_listing"
            | "oversized_upload"
            | "oversized_download"
            | "row_5_conflict_converges"
            | "conflict_copy_checkpoint_interrupted"
            | "conflict_copy_upload_interrupted"
            | "conflict_copy_name_taken_on_retry"
            | "conflict_copy_escapes_device_label"
            | "stale_upload_conflict"
            | "local_edit_during_download"
            | "conflict_copy_staged_until_guard_available"
            | "conflict_copy_immediate_edit"
            | "conflict_copy_edit_after_interrupted_checkpoint"
            | "row_6_local_delete"
            | "row_7_tombstone"
            | "row_8_edit_beats_local_delete"
            | "row_9_edit_beats_remote_delete"
            | "expired_tombstone_resurrects"
            | "missing_without_tombstone"
            | "partial_listing_keeps_local"
            | "lost_cursor_full_reconcile"
            | "guard_count_blocks"
            | "guard_count_confirmed"
            | "guard_percentage_blocks"
            | "guard_percentage_confirmed"
            | "folder_delete_recovery"
            | "folder_delete_recreated"
            | "folder_delete_staging_race"
            | "guard_batch_changed_after_confirmation"
            | "folder_delete_recreated_same_bytes"
            | "incoming_delete_checkpoint_interrupted"
            | "newer_format_refuses_writes"
            | "newer_registry_refuses_writes"
            | "newer_device_refuses_writes"
            | "metadata_update_preserves_unknown_fields"
    )
}

#[derive(Deserialize)]
struct InitialDevice {
    device_id: String,
    label: String,
    #[serde(default = "default_platform")]
    platform: String,
    #[serde(default)]
    local_files: BTreeMap<String, String>,
    #[serde(default)]
    base_state: BTreeMap<String, FixtureBase>,
    checkpoint: Option<String>,
    last_sync_at: Option<String>,
}

fn default_platform() -> String {
    "macos".into()
}

#[derive(Deserialize)]
struct FixtureBase {
    content_hash: String,
    revision: String,
}

#[derive(Deserialize)]
struct FixtureDeletion {
    path: String,
    content_hash: String,
    deleted_at: String,
    device_id: String,
}

impl From<FixtureDeletion> for DeletionRecord {
    fn from(record: FixtureDeletion) -> Self {
        Self {
            path: record.path,
            content_hash: record.content_hash,
            deleted_at: record.deleted_at,
            device_id: record.device_id,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Operation {
    LocalWrite {
        device: String,
        path: String,
        content: String,
    },
    LocalDelete {
        device: String,
        path: String,
    },
    ConfirmPendingDeletions {
        device: String,
    },
    Sync {
        device: String,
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

struct Device {
    files: FixtureLocal,
    store: StateStore,
    database: PathBuf,
    label: String,
    platform: String,
    last_error: Value,
    failed_sync: bool,
}

struct FixtureLocal {
    files: BTreeMap<String, Vec<u8>>,
    faults: MemoryAdapter,
    staged_removals: BTreeMap<String, Vec<u8>>,
}

impl LocalFiles for FixtureLocal {
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        _: &Settings,
    ) -> Result<ScanResult, SyncError> {
        Ok(ScanResult {
            index: self
                .files
                .iter()
                .map(|(path, bytes)| (path.clone(), index_entry(bytes)))
                .collect(),
            missing: previous
                .keys()
                .filter(|path| !self.files.contains_key(path.as_str()))
                .cloned()
                .collect(),
            ..ScanResult::default()
        })
    }

    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(self.files.get(path).cloned())
    }

    fn stage_removal(
        &mut self,
        path: &str,
        expected: &str,
        staging_key: &str,
    ) -> Result<(), SyncError> {
        let bytes = self.files.get(path).ok_or(SyncError::LocalChanged)?;
        if content_hash(bytes) != expected || self.staged_removals.contains_key(staging_key) {
            return Err(SyncError::LocalChanged);
        }
        self.staged_removals
            .insert(staging_key.into(), bytes.clone());
        self.files.remove(path);
        Ok(())
    }

    fn staged_removal(&mut self, staging_key: &str) -> Result<Option<Vec<u8>>, SyncError> {
        Ok(self.staged_removals.get(staging_key).cloned())
    }

    fn install(
        &mut self,
        path: &str,
        expected: Option<&str>,
        bytes: &[u8],
        incoming_hash: &str,
    ) -> Result<IndexEntry, SyncError> {
        if let Some(fault) = self.faults.before_action(Action::ReplaceLocal, Some(path)) {
            if let FaultKind::PreconditionFailed { concurrent_content } = fault {
                if let Some(content) = concurrent_content {
                    self.files.insert(path.into(), content);
                }
                return Err(SyncError::LocalChanged);
            }
            return interrupted(fault);
        }
        if self
            .files
            .get(path)
            .map(|bytes| content_hash(bytes))
            .as_deref()
            != expected
        {
            return Err(SyncError::LocalChanged);
        }
        let entry = index_entry(bytes);
        if entry.content_hash != incoming_hash {
            return Err(SyncError::ContentMismatch);
        }
        self.files.insert(path.into(), bytes.to_vec());
        Ok(entry)
    }
}

fn index_entry(bytes: &[u8]) -> IndexEntry {
    IndexEntry {
        size_bytes: bytes.len() as u64,
        modified_at_ns: 0,
        content_hash: content_hash(bytes),
    }
}

fn interrupted<T>(fault: FaultKind) -> Result<T, SyncError> {
    match fault {
        FaultKind::CrashProcess => Err(AdapterError::Interrupted.into()),
        _ => Err(AdapterError::Storage.into()),
    }
}

pub(crate) fn run(scenario: &Scenario, mut environment: ScenarioEnvironment) -> io::Result<()> {
    let records = scenario
        .initial_state
        .tombstones
        .iter()
        .map(|value| serde_json::from_value::<FixtureDeletion>(value.clone()))
        .map(|result| result.map(DeletionRecord::from))
        .collect::<serde_json::Result<Vec<_>>>()?;
    environment.remote.seed_tombstones(records);
    if scenario.initial_state.route.as_deref() == Some("folder") {
        environment.remote.use_journaled_removals();
    }
    let settings = fixture_settings(scenario)?;
    let metadata = scenario
        .initial_state
        .remote_metadata
        .iter()
        .map(|(path, value)| Ok((path.clone(), serde_json::to_vec(value)?)))
        .collect::<serde_json::Result<BTreeMap<_, _>>>()?;
    environment.remote = environment.remote.seed_metadata(metadata);
    let marker_path = format!("{}/workspace.json", settings.psc_metadata_dir_name);
    let workspace_id =
        if let Some(marker) = scenario.initial_state.remote_metadata.get(&marker_path) {
            marker
                .get("workspace_id")
                .and_then(Value::as_str)
                .unwrap_or(WORKSPACE_ID)
                .to_owned()
        } else {
            complete(workspace::open_workspace(
                &mut environment.remote,
                &settings,
                WORKSPACE_ID,
                APP_ID,
                environment.clock.now(),
            ))?
            .map_err(|error| invalid(format!("workspace setup failed: {error:?}")))?
            .workspace_id
        };
    let temp = tempfile::tempdir()?;
    let mut devices = BTreeMap::new();
    for (slot, (name, initial)) in scenario.initial_state.devices.iter().enumerate() {
        let initial: InitialDevice = serde_json::from_value(initial.clone())?;
        let database = temp.path().join(slot.to_string());
        let mut store = StateStore::open(&database, scope(&workspace_id), &initial.device_id)
            .map_err(io::Error::other)?;
        store
            .try_sync()
            .and_then(|mut session| {
                session.commit_progress(&Progress {
                    index: initial
                        .local_files
                        .iter()
                        .map(|(path, content)| PathChange::Set {
                            path: path.clone(),
                            entry: index_entry(content.as_bytes()),
                        })
                        .collect(),
                    bases: initial
                        .base_state
                        .into_iter()
                        .map(|(path, base)| PathChange::Set {
                            path,
                            entry: BaseEntry {
                                content_hash: base.content_hash,
                                revision: base.revision,
                            },
                        })
                        .collect(),
                    checkpoint: initial.checkpoint,
                    last_sync_at: initial.last_sync_at,
                })
            })
            .map_err(io::Error::other)?;
        devices.insert(
            name.as_str(),
            Device {
                files: FixtureLocal {
                    files: initial
                        .local_files
                        .into_iter()
                        .map(|(path, text)| (path, text.into_bytes()))
                        .collect(),
                    faults: MemoryAdapter::new(BTreeMap::new(), scenario.local_install_faults()),
                    staged_removals: BTreeMap::new(),
                },
                store,
                database,
                label: initial.label,
                platform: initial.platform,
                last_error: Value::Null,
                failed_sync: false,
            },
        );
    }
    for operation in &scenario.operations {
        match serde_json::from_value(operation.clone())? {
            Operation::LocalWrite {
                device,
                path,
                content,
            } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                device.files.files.insert(path, content.into_bytes());
            }
            Operation::LocalDelete { device, path } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                device.files.files.remove(&path);
            }
            Operation::ConfirmPendingDeletions { device } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                device
                    .store
                    .try_sync()
                    .and_then(|mut session| session.confirm_pending_deletions())
                    .map_err(io::Error::other)?;
            }
            Operation::RemoteWrite { path, content } => {
                environment
                    .remote
                    .external_write(&path, content.into_bytes())
                    .map_err(|error| invalid(format!("remote fixture write failed: {error:?}")))?;
            }
            Operation::AdvanceClock { seconds, days } => {
                let duration = match (seconds, days) {
                    (Some(seconds), None) => SignedDuration::seconds(seconds),
                    (None, Some(days)) => SignedDuration::seconds(
                        days.checked_mul(86_400)
                            .ok_or_else(|| invalid("fake clock overflowed"))?,
                    ),
                    _ => return Err(invalid("invalid clock advance")),
                };
                environment
                    .clock
                    .advance(duration)
                    .ok_or_else(|| invalid("fake clock overflowed"))?;
            }
            Operation::Sync { device } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                let before = device.store.snapshot().map_err(io::Error::other)?;
                let before_metadata = (operation.get("expect_error").and_then(Value::as_str)
                    == Some("update_required"))
                .then(|| environment.remote.metadata_files().clone());
                let result = complete(sync_once(
                    device,
                    &mut environment.remote,
                    &settings,
                    environment.clock.now(),
                    scenario.has_fault_on(Action::Checkpoint),
                ))?;
                if matches!(result, Err(SyncError::Adapter(AdapterError::Interrupted))) {
                    device.store =
                        StateStore::open(&device.database, scope(&workspace_id), &before.device_id)
                            .map_err(io::Error::other)?;
                }
                let after = device.store.snapshot().map_err(io::Error::other)?;
                if result.is_err() {
                    device.failed_sync = true;
                    if after != before {
                        return Err(invalid("failed sync committed device progress"));
                    }
                } else if scenario.has_partial_listing() {
                    if after != before {
                        return Err(invalid("incomplete listing committed device progress"));
                    }
                } else if after.checkpoint.is_none() || after.checkpoint == before.checkpoint {
                    return Err(invalid("completed sync did not commit its checkpoint"));
                }
                device.last_error = match result {
                    Ok(()) => Value::Null,
                    Err(SyncError::Adapter(AdapterError::Interrupted)) => json!("interrupted"),
                    Err(SyncError::Rejected(error)) => serde_json::to_value(error)?["code"].clone(),
                    Err(error) => return Err(invalid(format!("sync failed: {error:?}"))),
                };
                if before_metadata
                    .is_some_and(|files| &files != environment.remote.metadata_files())
                {
                    return Err(invalid("reader refusal changed the metadata catalog"));
                }
                if let Some(expected) = operation.get("expect_error") {
                    equal("sync result", expected, &device.last_error)?;
                }
            }
        }
    }
    assert_outcomes(scenario, &mut devices, &environment.remote)
}

fn scope(workspace_id: &str) -> Scope<'_> {
    Scope {
        workspace_id,
        app_id: APP_ID,
    }
}

fn fixture_settings(scenario: &Scenario) -> io::Result<Settings> {
    let mut settings = Settings::default();
    for (name, value) in &scenario.config_overrides {
        match name.as_str() {
            "mass_delete_count_threshold" => {
                settings.mass_delete_count_threshold = value
                    .as_u64()
                    .ok_or_else(|| invalid("invalid deletion count limit"))?;
            }
            "mass_delete_percent_threshold" => {
                settings.mass_delete_percent_threshold = value
                    .as_u64()
                    .and_then(|value| u8::try_from(value).ok())
                    .ok_or_else(|| invalid("invalid deletion percentage limit"))?;
            }
            "max_file_size_bytes" => {
                settings.max_file_size_bytes = value
                    .as_u64()
                    .ok_or_else(|| invalid("invalid file size limit"))?;
            }
            _ => {
                return Err(invalid(
                    "sync scenario has an unsupported settings override",
                ));
            }
        }
    }
    Ok(settings)
}

async fn sync_once(
    device: &mut Device,
    remote: &mut MemoryAdapter,
    settings: &Settings,
    now: OffsetDateTime,
    checkpoint_fault: bool,
) -> Result<(), SyncError> {
    let mut session = device.store.try_sync()?;
    let profile = AppProfile {
        display_name: APP_NAME,
        folder: APP_NAME,
        app_format: NonZeroU32::MIN,
        app_version: HOST_APP_VERSION,
        platform: &device.platform,
    };
    let context = ConflictContext {
        device_label: &device.label,
        now,
    };
    if checkpoint_fault {
        let progress = sync::reconcile(
            &mut session,
            &mut device.files,
            remote,
            settings,
            context,
            &profile,
        )
        .await?;
        if let Some(fault) = remote.before_action(Action::Checkpoint, None) {
            return interrupted(fault);
        }
        session.commit_progress(&progress)?;
        Ok(())
    } else {
        sync::sync(
            &mut session,
            &mut device.files,
            remote,
            settings,
            context,
            &profile,
        )
        .await
    }
}

fn assert_outcomes(
    scenario: &Scenario,
    devices: &mut BTreeMap<&str, Device>,
    remote: &MemoryAdapter,
) -> io::Result<()> {
    for (field, expected) in &scenario.expected {
        match field.as_str() {
            "remote_files" => {
                let actual = remote
                    .files()
                    .iter()
                    .map(|(path, file)| Ok((path, json!({"content": text(&file.bytes)?}))))
                    .collect::<io::Result<BTreeMap<_, _>>>()?;
                equal(field, expected, &json!(actual))?;
            }
            "devices" => {
                for (name, expected) in object(expected)? {
                    let device = devices
                        .get_mut(name.as_str())
                        .ok_or_else(|| invalid("unknown expected device"))?;
                    assert_device(device, expected)?;
                }
            }
            "remote_metadata" => {
                for (path, record) in object(expected)? {
                    let bytes = remote
                        .metadata_files()
                        .get(path)
                        .ok_or_else(|| invalid("expected metadata file missing"))?;
                    equal(path, record, &serde_json::from_slice(bytes)?)?;
                }
            }
            "tombstones_count" => equal(field, expected, &json!(remote.deletion_records().len()))?,
            "adapter_action_counts" => {
                for (name, value) in object(expected)? {
                    let action = match name.as_str() {
                        "get" => Action::Get,
                        "put" => Action::Put,
                        "delete" => Action::Delete,
                        "move" => Action::Move,
                        _ => return Err(invalid("unsupported adapter action assertion")),
                    };
                    equal(name, value, &json!(remote.attempts(action)))?;
                }
            }
            "invariants" => {
                let invariants = expected
                    .as_array()
                    .ok_or_else(|| invalid("invalid invariants"))?;
                for invariant in invariants {
                    match invariant.as_str() {
                        // Exact local/remote maps assert file preservation. The same maps and
                        // attempted-write counts assert convergence without duplicate writes.
                        Some("no_data_loss" | "idempotent_duplicate_delivery") => {
                            if !scenario.expected.contains_key("remote_files")
                                || !scenario.expected.contains_key("devices")
                            {
                                return Err(invalid("invariant needs exact file maps"));
                            }
                        }
                        Some("unknown_metadata_preserved") => {
                            if !scenario.expected.contains_key("remote_metadata") {
                                return Err(invalid(
                                    "metadata preservation needs explicit assertions",
                                ));
                            }
                        }
                        Some("checkpoint_not_advanced_on_error") => {
                            if !devices.values().any(|device| device.failed_sync) {
                                return Err(invalid("expected a failed sync"));
                            }
                        }
                        _ => return Err(invalid("unsupported invariant")),
                    }
                }
            }
            _ => return Err(invalid(format!("unsupported assertion: {field}"))),
        }
    }
    Ok(())
}

fn assert_device(device: &mut Device, expected: &Value) -> io::Result<()> {
    let Snapshot {
        bases, checkpoint, ..
    } = device.store.snapshot().map_err(io::Error::other)?;
    for (field, expected) in object(expected)? {
        let actual = match field.as_str() {
            "checkpoint" => json!(checkpoint),
            "last_error" => device.last_error.clone(),
            "conflicts" => {
                let paths = device
                    .store
                    .try_sync()
                    .and_then(|session| session.list_conflicts())
                    .map_err(io::Error::other)?
                    .into_iter()
                    .map(|entry| entry.copy_path)
                    .collect::<Vec<_>>();
                json!(paths)
            }
            "base_state" => json!(
                bases
                    .iter()
                    .map(|(path, base)| (
                        path,
                        json!({
                            "content_hash": base.content_hash,
                            "revision": base.revision
                        })
                    ))
                    .collect::<BTreeMap<_, _>>()
            ),
            "local_files" => json!(
                device
                    .files
                    .files
                    .iter()
                    .map(|(path, bytes)| Ok((path, text(bytes)?)))
                    .collect::<io::Result<BTreeMap<_, _>>>()?
            ),
            _ => return Err(invalid(format!("unsupported device assertion: {field}"))),
        };
        equal(field, expected, &actual)?;
    }
    Ok(())
}

fn complete<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(invalid("in-memory sync unexpectedly yielded")),
    }
}

fn object(value: &Value) -> io::Result<&serde_json::Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| invalid("expected a fixture object"))
}

fn text(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes).map_err(io::Error::other)
}

fn equal(field: &str, expected: &Value, actual: &Value) -> io::Result<()> {
    if expected != actual {
        return Err(invalid(format!("{field} did not match the fixture")));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
