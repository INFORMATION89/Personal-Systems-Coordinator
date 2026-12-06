//! Execution and assertions for the supported offline sync scenarios.

use std::collections::BTreeMap;
use std::future::Future;
use std::io;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use psc_adapter::memory::{Action, FaultKind, MemoryAdapter};
use psc_adapter::{AdapterError, DeletionRecord, StorageAdapter, StoredFile};
use psc_core::config::Settings;
use psc_core::error::PscError;
use psc_core::scanner::{ScanResult, rename_candidates};
use psc_core::sync::{
    CancellationToken, ConflictContext, LocalFiles, SyncError, SyncEvent, SyncOptions, SyncStatus,
    content_hash,
};
use psc_core::workspace::{self, AppProfile};
use psc_state::{BaseEntry, IndexEntry, PathChange, Progress, Scope, Snapshot, StateStore};
use serde::Deserialize;
use serde_json::{Value, json};
use time::{OffsetDateTime, SignedDuration, UtcOffset, format_description::well_known::Rfc3339};

use crate::{FakeClock, Scenario, ScenarioEnvironment};

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "android")
))]
mod folder;

#[cfg(test)]
mod batch;

const WORKSPACE_ID: &str = "04e1d088-aa61-4f06-aa69-ff36909f2925";
const APP_ID: &str = "commonplace";
const APP_NAME: &str = "Commonplace";
const HOST_APP_VERSION: &str = "1.0.0";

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
    bound_route: Option<String>,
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
            ..Self::default()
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
    status: SyncStatus,
    cancel: CancellationToken,
    events: Vec<SyncEvent>,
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
        let index: BTreeMap<_, _> = self
            .files
            .iter()
            .map(|(path, bytes)| (path.clone(), index_entry(bytes)))
            .collect();
        let added: Vec<_> = index
            .keys()
            .filter(|path| !previous.contains_key(*path))
            .cloned()
            .collect();
        let missing: Vec<_> = previous
            .keys()
            .filter(|path| !index.contains_key(*path))
            .cloned()
            .collect();
        let renames = rename_candidates(&added, &missing, &index, previous);
        Ok(ScanResult {
            index,
            added,
            missing,
            renames,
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

trait ReplayStorage: StorageAdapter {
    fn inspect_files(&mut self) -> io::Result<BTreeMap<String, StoredFile>>;
    fn write_external(&mut self, path: &str, bytes: Vec<u8>) -> io::Result<()>;
    fn attempts(&self, action: Action) -> u64;
    fn checkpoint_fault(&mut self) -> Option<FaultKind>;

    fn fixture_revision(&self, _path: &str, revision: &str) -> String {
        revision.into()
    }

    fn has_cursor(&self) -> bool {
        true
    }

    fn reopen(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ReplayStorage for MemoryAdapter {
    fn inspect_files(&mut self) -> io::Result<BTreeMap<String, StoredFile>> {
        Ok(self.files().clone())
    }

    fn write_external(&mut self, path: &str, bytes: Vec<u8>) -> io::Result<()> {
        self.external_write(path, bytes)
            .map(|_| ())
            .map_err(adapter_io)
    }

    fn attempts(&self, action: Action) -> u64 {
        MemoryAdapter::attempts(self, action)
    }

    fn checkpoint_fault(&mut self) -> Option<FaultKind> {
        self.before_action(Action::Checkpoint, None)
    }
}

fn adapter_io(error: AdapterError) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

fn seed_tombstones(scenario: &Scenario) -> io::Result<Vec<DeletionRecord>> {
    scenario
        .initial_state
        .tombstones
        .iter()
        .map(|value| serde_json::from_value::<FixtureDeletion>(value.clone()).map(Into::into))
        .collect::<serde_json::Result<_>>()
        .map_err(Into::into)
}

fn seed_metadata(scenario: &Scenario) -> io::Result<BTreeMap<String, Vec<u8>>> {
    scenario
        .initial_state
        .remote_metadata
        .iter()
        .map(|(path, value)| Ok((path.clone(), serde_json::to_vec(value)?)))
        .collect::<serde_json::Result<_>>()
        .map_err(Into::into)
}

pub(crate) fn run(scenario: &Scenario, mut environment: ScenarioEnvironment) -> io::Result<()> {
    environment
        .remote
        .seed_tombstones(seed_tombstones(scenario)?);
    if scenario.initial_state.route.as_deref() == Some("folder") {
        environment.remote.use_journaled_removals();
    }
    replay(
        scenario,
        environment.remote.seed_metadata(seed_metadata(scenario)?),
        environment.clock,
        &fixture_settings(scenario)?,
    )
}

fn replay(
    scenario: &Scenario,
    mut remote: impl ReplayStorage,
    mut clock: FakeClock,
    settings: &Settings,
) -> io::Result<()> {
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
                &mut remote,
                settings,
                WORKSPACE_ID,
                APP_ID,
                clock.now(),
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
                if let Some(route) = &initial.bound_route {
                    session.bind_route(route)?;
                }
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
                            entry: BaseEntry {
                                content_hash: base.content_hash,
                                revision: remote.fixture_revision(&path, &base.revision),
                            },
                            path,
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
                status: SyncStatus::default(),
                cancel: CancellationToken::default(),
                events: Vec::new(),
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
            Operation::LocalRename {
                device,
                from_path,
                to_path,
            } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                if device.files.files.contains_key(&to_path) {
                    return Err(invalid("fixture rename destination exists"));
                }
                let bytes = device
                    .files
                    .files
                    .remove(&from_path)
                    .ok_or_else(|| invalid("fixture rename source missing"))?;
                device.files.files.insert(to_path, bytes);
            }
            Operation::CancelSync { device } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                device.cancel.cancel();
            }
            Operation::ConnectRoute { device, route } => {
                let device = devices
                    .get_mut(device.as_str())
                    .ok_or_else(|| invalid("unknown device"))?;
                let result = device
                    .store
                    .try_sync()
                    .and_then(|mut session| session.bind_route(&route));
                device.last_error = match result {
                    Ok(()) => Value::Null,
                    Err(error) => {
                        serde_json::to_value(PscError::from(&SyncError::from(error)))?["code"]
                            .clone()
                    }
                };
                if let Some(expected) = operation.get("expect_error") {
                    equal("connect result", expected, &device.last_error)?;
                }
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
                remote.write_external(&path, content.into_bytes())?;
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
                clock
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
                .then(|| {
                    complete(remote.metadata())?
                        .map(|snapshot| snapshot.files)
                        .map_err(adapter_io)
                })
                .transpose()?;
                let result = complete(sync_once(
                    device,
                    &mut remote,
                    settings,
                    clock.now(),
                    scenario.has_fault_on(Action::Checkpoint),
                ))?;
                if device.status.is_syncing()
                    || device.events != [SyncEvent::Started, SyncEvent::Finished]
                {
                    return Err(invalid("sync lifecycle events did not match the request"));
                }
                device.cancel = CancellationToken::default();
                if matches!(result, Err(SyncError::Adapter(AdapterError::Interrupted))) {
                    remote.reopen()?;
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
                } else if device
                    .status
                    .last_report()
                    .is_some_and(|report| report.incomplete_listing)
                {
                    if after != before {
                        return Err(invalid("incomplete listing committed device progress"));
                    }
                } else if remote.has_cursor() {
                    if after.checkpoint.is_none() || after.checkpoint == before.checkpoint {
                        return Err(invalid("completed sync did not commit its checkpoint"));
                    }
                } else if after.checkpoint != before.checkpoint
                    || after.last_sync_at.as_deref()
                        != Some(
                            &clock
                                .now()
                                .to_offset(UtcOffset::UTC)
                                .format(&Rfc3339)
                                .map_err(io::Error::other)?,
                        )
                {
                    return Err(invalid(
                        "full scan did not commit its sync time or changed the cursor",
                    ));
                }
                device.last_error = match result {
                    Ok(()) => Value::Null,
                    Err(SyncError::Adapter(AdapterError::Interrupted)) => json!("interrupted"),
                    Err(error) if operation.get("expect_error").is_some() => {
                        serde_json::to_value(PscError::from(&error))?["code"].clone()
                    }
                    Err(error) => return Err(invalid(format!("sync failed: {error:?}"))),
                };
                if let Some(files) = before_metadata
                    && files != complete(remote.metadata())?.map_err(adapter_io)?.files
                {
                    return Err(invalid("reader refusal changed the metadata catalog"));
                }
                if let Some(expected) = operation.get("expect_error") {
                    equal("sync result", expected, &device.last_error)?;
                }
            }
        }
    }
    assert_outcomes(scenario, &mut devices, &mut remote)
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
            "max_retries" => {
                settings.max_retries = value
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| invalid("invalid retry count"))?;
            }
            "default_sync_budget_ms" => {
                settings.default_sync_budget_ms = if value.is_null() {
                    None
                } else {
                    Some(
                        value
                            .as_u64()
                            .ok_or_else(|| invalid("invalid sync budget"))?,
                    )
                };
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
    remote: &mut impl ReplayStorage,
    settings: &Settings,
    now: OffsetDateTime,
    checkpoint_fault: bool,
) -> Result<(), SyncError> {
    let profile = AppProfile {
        display_name: APP_NAME,
        folder: APP_NAME,
        app_format: NonZeroU32::MIN,
        app_version: HOST_APP_VERSION,
        platform: &device.platform,
    };
    let options = SyncOptions {
        device: ConflictContext {
            device_label: &device.label,
            now,
        },
        app: &profile,
        cancel: &device.cancel,
        budget: None,
    };
    device.events.clear();
    if !checkpoint_fault {
        return device
            .status
            .sync_now(
                &mut device.store,
                &mut device.files,
                remote,
                settings,
                options,
                |event| device.events.push(event),
            )
            .await
            .map(|_| ());
    }
    let mut run = device
        .status
        .start(settings, options, |event| device.events.push(event));
    let result = async {
        run.check()?;
        let mut session = device.store.try_sync()?;
        let progress = run
            .prepare(&mut session, &mut device.files, remote, settings)
            .await?;
        if let Some(fault) = remote.checkpoint_fault() {
            return interrupted(fault);
        }
        session.commit_progress(&progress)?;
        Ok(())
    }
    .await;
    device
        .status
        .finish(run, &result, |event| device.events.push(event));
    result
}

fn assert_outcomes(
    scenario: &Scenario,
    devices: &mut BTreeMap<&str, Device>,
    remote: &mut impl ReplayStorage,
) -> io::Result<()> {
    for (field, expected) in &scenario.expected {
        match field.as_str() {
            "remote_files" => {
                let actual = remote
                    .inspect_files()?
                    .into_iter()
                    .map(|(path, file)| Ok((path, json!({"content": text(&file.bytes)?}))))
                    .collect::<io::Result<BTreeMap<_, _>>>()?;
                equal(field, expected, &json!(actual))?;
            }
            "devices" => {
                for (name, expected) in object(expected)? {
                    let device = devices
                        .get_mut(name.as_str())
                        .ok_or_else(|| invalid("unknown expected device"))?;
                    assert_device(device, expected, remote)?;
                }
            }
            "remote_metadata" => {
                let snapshot = complete(remote.metadata())?.map_err(adapter_io)?;
                for (path, record) in object(expected)? {
                    let bytes = snapshot
                        .files
                        .get(path)
                        .ok_or_else(|| invalid("expected metadata file missing"))?;
                    equal(path, record, &serde_json::from_slice(bytes)?)?;
                }
            }
            "tombstones_count" => equal(
                field,
                expected,
                &json!(complete(remote.tombstones())?.map_err(adapter_io)?.len()),
            )?,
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

fn assert_device(
    device: &mut Device,
    expected: &Value,
    remote: &impl ReplayStorage,
) -> io::Result<()> {
    let Snapshot {
        bases, checkpoint, ..
    } = device.store.snapshot().map_err(io::Error::other)?;
    for (field, expected) in object(expected)? {
        let actual = match field.as_str() {
            "checkpoint" => json!(checkpoint),
            "last_report" => {
                let report = serde_json::to_value(device.status.last_report())?;
                for (name, expected) in object(expected)? {
                    equal(name, expected, &report[name])?;
                }
                continue;
            }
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
        if field == "base_state" && !remote.has_cursor() {
            let mut expected = object(expected)?.clone();
            for (path, base) in &mut expected {
                let revision = base["revision"]
                    .as_str()
                    .ok_or_else(|| invalid("invalid fixture revision"))?;
                base["revision"] = json!(remote.fixture_revision(path, revision));
            }
            equal(field, &json!(expected), &actual)?;
        } else {
            equal(field, expected, &actual)?;
        }
    }
    Ok(())
}

fn complete<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(invalid("offline sync unexpectedly yielded")),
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
