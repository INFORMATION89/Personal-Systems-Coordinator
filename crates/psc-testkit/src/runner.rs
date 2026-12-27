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
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

use crate::model::{
    DeviceOutcome, InitialDevice, Operation, SettingsOverrides, equal, invalid, object,
};
use crate::{FakeClock, Scenario, ScenarioEnvironment};

#[cfg(all(
    test,
    any(
        target_os = "macos",
        target_os = "linux",
        target_os = "android",
        target_os = "windows"
    )
))]
mod folder;

#[cfg(test)]
mod batch;

const WORKSPACE_ID: &str = "04e1d088-aa61-4f06-aa69-ff36909f2925";
const APP_ID: &str = "commonplace";
const APP_NAME: &str = "Commonplace";
const HOST_APP_VERSION: &str = "1.0.0";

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

struct Replay<'a, R> {
    scenario: &'a Scenario,
    remote: R,
    clock: FakeClock,
    settings: &'a Settings,
    workspace_id: String,
    devices: BTreeMap<String, Device>,
}

fn replay(
    scenario: &Scenario,
    mut remote: impl ReplayStorage,
    clock: FakeClock,
    settings: &Settings,
) -> io::Result<()> {
    let workspace_id = workspace_id(scenario, &mut remote, &clock, settings)?;
    let temp = tempfile::tempdir()?;
    let mut devices = BTreeMap::new();
    for (slot, (name, initial)) in scenario.devices()?.into_iter().enumerate() {
        let database = temp.path().join(slot.to_string());
        let device = seeded_device(initial, database, &workspace_id, scenario, &remote)?;
        devices.insert(name, device);
    }
    let mut replay = Replay {
        scenario,
        remote,
        clock,
        settings,
        workspace_id,
        devices,
    };
    for operation in &scenario.operations {
        replay.apply(operation)?;
    }
    assert_outcomes(scenario, &mut replay.devices, &mut replay.remote)
}

/// Reuses the seeded marker's identity, or creates the workspace.
fn workspace_id(
    scenario: &Scenario,
    remote: &mut impl ReplayStorage,
    clock: &FakeClock,
    settings: &Settings,
) -> io::Result<String> {
    let marker_path = format!("{}/workspace.json", settings.psc_metadata_dir_name);
    if let Some(marker) = scenario.initial_state.remote_metadata.get(&marker_path) {
        return Ok(marker
            .get("workspace_id")
            .and_then(Value::as_str)
            .unwrap_or(WORKSPACE_ID)
            .to_owned());
    }
    let opened = complete(workspace::open_workspace(
        remote,
        settings,
        WORKSPACE_ID,
        APP_ID,
        clock.now(),
    ))?
    .map_err(|error| invalid(format!("workspace setup failed: {error:?}")))?;
    Ok(opened.workspace_id)
}

fn seeded_device(
    initial: InitialDevice,
    database: PathBuf,
    workspace_id: &str,
    scenario: &Scenario,
    remote: &impl ReplayStorage,
) -> io::Result<Device> {
    let mut store = StateStore::open(&database, scope(workspace_id), &initial.device_id)
        .map_err(io::Error::other)?;
    let progress = Progress {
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
    };
    store
        .try_sync()
        .and_then(|mut session| {
            if let Some(route) = &initial.bound_route {
                session.bind_route(route)?;
            }
            session.commit_progress(&progress)
        })
        .map_err(io::Error::other)?;
    let files = FixtureLocal {
        files: initial
            .local_files
            .into_iter()
            .map(|(path, text)| (path, text.into_bytes()))
            .collect(),
        faults: MemoryAdapter::new(BTreeMap::new(), scenario.local_install_faults()),
        staged_removals: BTreeMap::new(),
    };
    Ok(Device::new(files, store, database).named(initial.label, initial.platform))
}

impl Device {
    fn new(files: FixtureLocal, store: StateStore, database: PathBuf) -> Self {
        Self {
            files,
            store,
            database,
            label: String::new(),
            platform: String::new(),
            last_error: Value::Null,
            failed_sync: false,
            status: SyncStatus::default(),
            cancel: CancellationToken::default(),
            events: Vec::new(),
        }
    }

    fn named(self, label: String, platform: String) -> Self {
        Self {
            label,
            platform,
            ..self
        }
    }

    fn snapshot(&mut self) -> io::Result<Snapshot> {
        self.store.snapshot().map_err(io::Error::other)
    }

    fn rename(&mut self, from_path: &str, to_path: String) -> io::Result<()> {
        if self.files.files.contains_key(&to_path) {
            return Err(invalid("fixture rename destination exists"));
        }
        let bytes = self
            .files
            .files
            .remove(from_path)
            .ok_or_else(|| invalid("fixture rename source missing"))?;
        self.files.files.insert(to_path, bytes);
        Ok(())
    }

    fn connect(&mut self, route: &str, operation: &Value) -> io::Result<()> {
        let result = self
            .store
            .try_sync()
            .and_then(|mut session| session.bind_route(route));
        self.last_error = match result {
            Ok(()) => Value::Null,
            Err(error) => error_code(&SyncError::from(error))?,
        };
        if let Some(expected) = operation.get("expect_error") {
            equal("connect result", expected, &self.last_error)?;
        }
        Ok(())
    }

    fn confirm_pending_deletions(&mut self) -> io::Result<()> {
        self.store
            .try_sync()
            .and_then(|mut session| {
                let batch = session.pending_deletion_batch()?.unwrap_or_default();
                session.confirm_pending_deletions(&batch)
            })
            .map_err(io::Error::other)
    }
}

fn error_code(error: &SyncError) -> io::Result<Value> {
    Ok(serde_json::to_value(PscError::from(error))?["code"].clone())
}

fn device_mut<'a>(
    devices: &'a mut BTreeMap<String, Device>,
    name: &str,
) -> io::Result<&'a mut Device> {
    devices
        .get_mut(name)
        .ok_or_else(|| invalid("unknown device"))
}

impl<R: ReplayStorage> Replay<'_, R> {
    fn apply(&mut self, operation: &Value) -> io::Result<()> {
        let devices = &mut self.devices;
        match serde_json::from_value(operation.clone())? {
            Operation::LocalWrite {
                device,
                path,
                content,
            } => {
                let files = &mut device_mut(devices, &device)?.files.files;
                files.insert(path, content.into_bytes());
            }
            Operation::LocalDelete { device, path } => {
                device_mut(devices, &device)?.files.files.remove(&path);
            }
            Operation::LocalRename {
                device,
                from_path,
                to_path,
            } => device_mut(devices, &device)?.rename(&from_path, to_path)?,
            Operation::CancelSync { device } => device_mut(devices, &device)?.cancel.cancel(),
            Operation::ConnectRoute { device, route, .. } => {
                device_mut(devices, &device)?.connect(&route, operation)?;
            }
            Operation::ConfirmPendingDeletions { device } => {
                device_mut(devices, &device)?.confirm_pending_deletions()?;
            }
            Operation::RemoteWrite { path, content } => {
                self.remote.write_external(&path, content.into_bytes())?;
            }
            Operation::AdvanceClock { seconds, days } => {
                self.clock.advance_step(seconds, days)?;
            }
            Operation::Sync { device, .. } => self.sync(&device, operation)?,
        }
        Ok(())
    }

    fn sync(&mut self, name: &str, operation: &Value) -> io::Result<()> {
        let device = device_mut(&mut self.devices, name)?;
        let before = device.snapshot()?;
        let before_metadata = refusal_metadata(&mut self.remote, operation)?;
        let result = complete(sync_once(
            device,
            &mut self.remote,
            self.settings,
            self.clock.now(),
            self.scenario.has_fault_on(Action::Checkpoint),
        ))?;
        if device.status.is_syncing() || device.events != [SyncEvent::Started, SyncEvent::Finished]
        {
            return Err(invalid("sync lifecycle events did not match the request"));
        }
        device.cancel = CancellationToken::default();
        if matches!(result, Err(SyncError::Adapter(AdapterError::Interrupted))) {
            self.remote.reopen()?;
            device.store = StateStore::open(
                &device.database,
                scope(&self.workspace_id),
                &before.device_id,
            )
            .map_err(io::Error::other)?;
        }
        let after = device.snapshot()?;
        device.failed_sync |= result.is_err();
        // Work left for a later cycle keeps the old checkpoint, so it is retried.
        let waiting = matches!(
            self.scenario.id.as_str(),
            "conflict_copy_staged_until_guard_available" | "local_edit_during_download"
        ) && after.checkpoint == before.checkpoint;
        if !waiting {
            Commit::expected(&result, device, &self.remote).check(&before, &after, &self.clock)?;
        }
        device.last_error = recorded_error(result, operation)?;
        if let Some(files) = before_metadata
            && files != complete(self.remote.metadata())?.map_err(adapter_io)?.files
        {
            return Err(invalid("reader refusal changed the metadata catalog"));
        }
        if let Some(expected) = operation.get("expect_error") {
            equal("sync result", expected, &device.last_error)?;
        }
        Ok(())
    }
}

/// The catalog before a sync that expects an older reader to be refused.
fn refusal_metadata(
    remote: &mut impl ReplayStorage,
    operation: &Value,
) -> io::Result<Option<BTreeMap<String, Vec<u8>>>> {
    if operation.get("expect_error").and_then(Value::as_str) != Some("update_required") {
        return Ok(None);
    }
    let snapshot = complete(remote.metadata())?.map_err(adapter_io)?;
    Ok(Some(snapshot.files))
}

fn recorded_error(result: Result<(), SyncError>, operation: &Value) -> io::Result<Value> {
    match result {
        Ok(()) => Ok(Value::Null),
        Err(SyncError::Adapter(AdapterError::Interrupted)) => Ok(json!("interrupted")),
        Err(error) if operation.get("expect_error").is_some() => error_code(&error),
        Err(error) => Err(invalid(format!("sync failed: {error:?}"))),
    }
}

/// What a finished sync may commit to the device's progress.
enum Commit {
    Nothing(&'static str),
    Checkpoint,
    SyncTime,
}

impl Commit {
    fn expected(
        result: &Result<(), SyncError>,
        device: &Device,
        remote: &impl ReplayStorage,
    ) -> Self {
        if result.is_err() {
            Self::Nothing("failed sync committed device progress")
        } else if device
            .status
            .last_report()
            .is_some_and(|report| report.incomplete_listing)
        {
            Self::Nothing("incomplete listing committed device progress")
        } else if remote.has_cursor() {
            Self::Checkpoint
        } else {
            Self::SyncTime
        }
    }

    fn check(self, before: &Snapshot, after: &Snapshot, clock: &FakeClock) -> io::Result<()> {
        let message = match self {
            Self::Nothing(message) => (after != before).then_some(message),
            Self::Checkpoint => (after.checkpoint.is_none()
                || after.checkpoint == before.checkpoint)
                .then_some("completed sync did not commit its checkpoint"),
            Self::SyncTime => {
                let now = clock
                    .now()
                    .to_offset(UtcOffset::UTC)
                    .format(&Rfc3339)
                    .map_err(io::Error::other)?;
                (after.checkpoint != before.checkpoint
                    || after.last_sync_at.as_deref() != Some(&now))
                .then_some("full scan did not commit its sync time or changed the cursor")
            }
        };
        message.map_or(Ok(()), |message| Err(invalid(message)))
    }
}

fn scope(workspace_id: &str) -> Scope<'_> {
    Scope {
        workspace_id,
        app_id: APP_ID,
    }
}

fn fixture_settings(scenario: &Scenario) -> io::Result<Settings> {
    let overrides: SettingsOverrides =
        serde_json::from_value(Value::Object(scenario.config_overrides.clone()))?;
    Ok(overrides.apply())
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
    devices: &mut BTreeMap<String, Device>,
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
            "devices" => assert_devices(devices, expected, remote)?,
            "remote_metadata" => assert_metadata(expected, remote)?,
            "tombstones_count" => equal(
                field,
                expected,
                &json!(complete(remote.tombstones())?.map_err(adapter_io)?.len()),
            )?,
            "adapter_action_counts" => assert_action_counts(expected, remote)?,
            "invariants" => assert_invariants(scenario, devices, expected)?,
            _ => return Err(invalid(format!("unsupported assertion: {field}"))),
        }
    }
    Ok(())
}

fn assert_metadata(expected: &Value, remote: &mut impl ReplayStorage) -> io::Result<()> {
    let snapshot = complete(remote.metadata())?.map_err(adapter_io)?;
    for (path, record) in object(expected)? {
        let bytes = snapshot
            .files
            .get(path)
            .ok_or_else(|| invalid("expected metadata file missing"))?;
        equal(path, record, &serde_json::from_slice(bytes)?)?;
    }
    Ok(())
}

fn assert_action_counts(expected: &Value, remote: &impl ReplayStorage) -> io::Result<()> {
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
    Ok(())
}

fn assert_invariants(
    scenario: &Scenario,
    devices: &BTreeMap<String, Device>,
    expected: &Value,
) -> io::Result<()> {
    let invariants = expected
        .as_array()
        .ok_or_else(|| invalid("invalid invariants"))?;
    let asserts = |field| scenario.expected.contains_key(field);
    for invariant in invariants {
        match invariant.as_str() {
            // Exact local/remote maps assert file preservation. The same maps and
            // attempted-write counts assert convergence without duplicate writes.
            Some("no_data_loss" | "idempotent_duplicate_delivery") => {
                if !asserts("remote_files") || !asserts("devices") {
                    return Err(invalid("invariant needs exact file maps"));
                }
            }
            Some("unknown_metadata_preserved") => {
                if !asserts("remote_metadata") {
                    return Err(invalid("metadata preservation needs explicit assertions"));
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
    Ok(())
}

fn assert_devices(
    devices: &mut BTreeMap<String, Device>,
    expected: &Value,
    remote: &impl ReplayStorage,
) -> io::Result<()> {
    for (name, expected) in object(expected)? {
        let device = devices
            .get_mut(name)
            .ok_or_else(|| invalid("unknown expected device"))?;
        DeviceOutcome {
            files: &device.files.files,
            store: &mut device.store,
            status: &device.status,
            error: &device.last_error,
        }
        .check(object(expected)?, |path, revision| {
            remote.fixture_revision(path, revision)
        })?;
    }
    Ok(())
}

fn complete<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(invalid("offline sync unexpectedly yielded")),
    }
}

fn text(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes).map_err(io::Error::other)
}
