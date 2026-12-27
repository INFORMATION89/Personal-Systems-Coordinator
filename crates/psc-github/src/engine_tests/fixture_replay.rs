//! Run the shared three-way comparison fixtures through the GitHub wire adapter.

use psc_adapter::memory::{Action, FaultKind, FaultRule};
use serde::Deserialize;

use std::sync::MutexGuard;

use psc_state::{BaseEntry, PathChange, Snapshot};
use psc_testkit::model::{DeviceOutcome, InitialDevice, Operation, SettingsOverrides};
use psc_testkit::{FakeClock, InitialState, Scenario, load_scenarios};

use super::*;

const APP: &str = "Commonplace";
const APP_ID: &str = "commonplace";
const CONTENT: &str = "Commonplace/";
const TOMBSTONES: &str = "PSC/tombstones/commonplace/";

fn replay_config() -> AdapterConfig<'static> {
    AdapterConfig {
        app_id: APP_ID,
        app_folder: APP,
        ..config()
    }
}

enum WireBoundary {
    Listing,
    Publication,
    ConflictTree(String),
}

pub(super) struct WireFault {
    boundary: WireBoundary,
    remaining: u64,
    error: RepositoryError,
}

impl WireFault {
    fn from_fixture(fault: &FaultRule) -> Option<Self> {
        let count = fault.occurrence.get();
        if let Some(path) = &fault.path {
            if fault.action != Action::Put || fault.kind != FaultKind::CrashProcess {
                return None;
            }
            return Some(Self {
                boundary: WireBoundary::ConflictTree(format!("{CONTENT}{path}")),
                remaining: count,
                error: RepositoryError::Incomplete,
            });
        }
        let (boundary, error) = match (fault.action, &fault.kind) {
            (Action::List, FaultKind::AuthExpired) => {
                (WireBoundary::Listing, RepositoryError::Http(401))
            }
            (Action::List, FaultKind::Offline) => (
                WireBoundary::Listing,
                RepositoryError::Transport(HttpError::Offline),
            ),
            (Action::Put, FaultKind::PermissionDenied) => {
                (WireBoundary::Publication, RepositoryError::Http(403))
            }
            (Action::Put, FaultKind::QuotaExceeded) => {
                (WireBoundary::Publication, RepositoryError::Http(507))
            }
            (Action::Put, FaultKind::Provider5xx { http_status }) => (
                WireBoundary::Publication,
                RepositoryError::Http(http_status.unwrap_or(503)),
            ),
            (
                Action::Put,
                FaultKind::RateLimited {
                    retry_after_seconds,
                },
            ) => {
                let mut headers = HeaderMap::new();
                if let Some(seconds) = retry_after_seconds {
                    let value = HeaderValue::from_str(&seconds.to_string()).ok()?;
                    headers.insert(header::RETRY_AFTER, value);
                }
                (
                    WireBoundary::Publication,
                    rate_limit(StatusCode::TOO_MANY_REQUESTS, &headers, &[], UNIX_EPOCH)?,
                )
            }
            _ => return None,
        };
        Some(Self {
            boundary,
            remaining: count,
            error,
        })
    }

    pub(super) fn on_request(
        &mut self,
        method: &Method,
        path: &str,
        body: &Value,
    ) -> Option<Result<(StatusCode, Value), RepositoryError>> {
        let matches = match &self.boundary {
            WireBoundary::Listing => method == Method::GET && path.starts_with("/git/trees/"),
            WireBoundary::Publication => method == Method::PATCH && path.starts_with("/git/refs/"),
            WireBoundary::ConflictTree(wanted) => {
                method == Method::POST
                    && path == "/git/trees"
                    && body["tree"].as_array().is_some_and(|entries| {
                        entries
                            .iter()
                            .any(|entry| entry["path"].as_str() == Some(wanted.as_str()))
                    })
            }
        };
        if !matches || self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            match self.error {
                RepositoryError::Http(status) => {
                    Some(Ok((StatusCode::from_u16(status).ok()?, Value::Null)))
                }
                error => Some(Err(error)),
            }
        } else {
            None
        }
    }
}

pub(super) enum InstallOutcome {
    Guard(Option<Vec<u8>>),
    Interrupted,
}

pub(super) struct InstallFault {
    path: Option<String>,
    remaining: u64,
    outcome: InstallOutcome,
}

impl InstallFault {
    /// Fail the first install of `path` as if the file had just changed.
    pub(super) fn guard(path: &str, concurrent_content: Option<Vec<u8>>) -> Self {
        Self {
            path: Some(path.into()),
            remaining: 1,
            outcome: InstallOutcome::Guard(concurrent_content),
        }
    }

    fn from_fixture(fault: &FaultRule) -> Option<Self> {
        if fault.action != Action::ReplaceLocal {
            return None;
        }
        let outcome = if let FaultKind::PreconditionFailed { concurrent_content } = &fault.kind {
            InstallOutcome::Guard(concurrent_content.clone())
        } else if fault.kind == FaultKind::CrashProcess {
            InstallOutcome::Interrupted
        } else {
            return None;
        };
        Some(Self {
            path: fault.path.clone(),
            remaining: fault.occurrence.get(),
            outcome,
        })
    }

    pub(super) fn on_install(&mut self, path: &str) -> Option<&InstallOutcome> {
        if self.remaining > 0 && self.path.as_deref().is_none_or(|wanted| wanted == path) {
            self.remaining -= 1;
            if self.remaining == 0 {
                return Some(&self.outcome);
            }
        }
        None
    }
}

#[derive(Default)]
struct FaultPlan {
    checkpoint: Option<u64>,
    cancel_upload: bool,
    wire: Option<WireFault>,
    local: Vec<InstallFault>,
}

impl FaultPlan {
    fn from_fixture(faults: &[FaultRule]) -> Option<Self> {
        if let Some(local) = faults
            .iter()
            .map(InstallFault::from_fixture)
            .collect::<Option<Vec<_>>>()
        {
            return Some(Self {
                local,
                ..Self::default()
            });
        }
        let [fault] = faults else {
            return None;
        };
        let count = fault.occurrence.get();
        let mut plan = Self::default();
        match (fault.action, &fault.kind) {
            (Action::Checkpoint, FaultKind::CrashProcess) if fault.path.is_none() => {
                plan.checkpoint = Some(count);
            }
            (Action::Put, FaultKind::CancelToken) if count == 1 && fault.path.is_none() => {
                plan.cancel_upload = true;
            }
            _ => plan.wire = Some(WireFault::from_fixture(fault)?),
        }
        Some(plan)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    remote_files: BTreeMap<String, ExpectedFile>,
    devices: BTreeMap<String, serde_json::Map<String, Value>>,
    #[serde(default)]
    adapter_action_counts: BTreeMap<String, u32>,
    #[serde(default)]
    invariants: Vec<String>,
    tombstones_count: Option<usize>,
    #[serde(default)]
    remote_metadata: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct ExpectedFile {
    content: String,
}

struct Device {
    content: std::path::PathBuf,
    staging: std::path::PathBuf,
    database: std::path::PathBuf,
    state: StateStore,
    status: SyncStatus,
    cancel: CancellationToken,
    error: Option<String>,
}

fn fixture_path(root: &Path, path: &str) -> io::Result<std::path::PathBuf> {
    if !valid_path(path) {
        return Err(io::Error::other("invalid fixture path"));
    }
    Ok(root.join(path))
}

fn write_file(root: &Path, path: &str, bytes: &[u8]) -> io::Result<()> {
    let destination = fixture_path(root, path)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(destination, bytes)
}

fn translate_revision(initial: &InitialState, path: &str, revision: &str) -> String {
    initial
        .remote_files
        .get(path)
        .filter(|file| file.revision == revision)
        .map_or_else(|| revision.into(), |file| blob_id(file.content.as_bytes()))
}

fn connect_all(
    fixture: &InitialState,
    initial_devices: &BTreeMap<String, InitialDevice>,
    root: &Path,
    settings: &Settings,
) -> Result<BTreeMap<String, Device>, Box<dyn std::error::Error>> {
    let mut devices = BTreeMap::new();
    for (name, initial) in initial_devices {
        if !component(name) {
            return Err(io::Error::other("invalid fixture device name").into());
        }
        let home = root.join(name);
        let content = home.join("content");
        fs::create_dir_all(&content)?;
        for (path, file) in &initial.local_files {
            write_file(&content, path, file.as_bytes())?;
        }
        let database = home.join("state.sqlite");
        let mut state = StateStore::open(
            &database,
            Scope {
                workspace_id: workspace_id(fixture),
                app_id: APP_ID,
            },
            &initial.device_id,
        )?;
        let scan = scan_local(&content, &BTreeMap::new(), settings)?;
        {
            let mut session = state.try_sync()?;
            session.bind_route(initial.bound_route.as_deref().unwrap_or("github"))?;
            session.commit_progress(&Progress {
                index: scan
                    .index
                    .into_iter()
                    .map(|(path, entry)| PathChange::Set { path, entry })
                    .collect(),
                bases: initial
                    .base_state
                    .iter()
                    .map(|(path, base)| PathChange::Set {
                        path: path.clone(),
                        entry: BaseEntry {
                            content_hash: base.content_hash.clone(),
                            revision: translate_revision(fixture, path, &base.revision),
                        },
                    })
                    .collect(),
                checkpoint: initial.checkpoint.clone(),
                last_sync_at: initial.last_sync_at.clone(),
            })?;
        }
        devices.insert(
            name.clone(),
            Device {
                content,
                staging: home.join("staged"),
                database,
                state,
                status: SyncStatus::default(),
                cancel: CancellationToken::default(),
                error: None,
            },
        );
    }
    Ok(devices)
}

fn workspace_id(initial: &InitialState) -> &str {
    initial
        .remote_metadata
        .get(METADATA)
        .and_then(|marker| marker["workspace_id"].as_str())
        .unwrap_or(WORKSPACE)
}

fn initial_network(initial: &InitialState) -> Result<Recorded, Box<dyn std::error::Error>> {
    let mut files = BTreeMap::from([(METADATA.into(), MARKER.to_vec())]);
    files.extend(
        initial
            .remote_files
            .iter()
            .map(|(path, file)| (format!("{CONTENT}{path}"), file.content.as_bytes().to_vec())),
    );
    for (path, value) in &initial.remote_metadata {
        files.insert(path.clone(), serde_json::to_vec(value)?);
    }
    for entry in &initial.tombstones {
        let mut entry = entry
            .as_object()
            .cloned()
            .ok_or_else(|| io::Error::other("invalid deletion record"))?;
        let device = entry
            .remove("device_id")
            .ok_or_else(|| io::Error::other("missing deletion device"))?;
        let device = device
            .as_str()
            .filter(|device| component(device))
            .ok_or_else(|| io::Error::other("invalid deletion device"))?;
        let log = files
            .entry(format!("{TOMBSTONES}{device}.jsonl"))
            .or_default();
        serde_json::to_writer(&mut *log, &entry)?;
        log.push(b'\n');
    }
    Ok(Recorded(Mutex::new(Replies::with_files(false, files))))
}

fn sync_error(status: &SyncStatus) -> Result<Option<String>, serde_json::Error> {
    let error = status
        .last_report()
        .and_then(|report| report.error.as_ref());
    Ok(serde_json::to_value(error)?["code"]
        .as_str()
        .map(str::to_owned))
}

struct Replay<'a> {
    fixture: &'a Scenario,
    faults: FaultPlan,
    settings: Settings,
    clock: FakeClock,
    initial_devices: BTreeMap<String, InitialDevice>,
    devices: BTreeMap<String, Device>,
    repository: Repository,
    network: Recorded,
    uploads: u64,
    moves: u64,
}

fn recorded(network: &Recorded) -> io::Result<MutexGuard<'_, Replies>> {
    network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))
}

async fn replay(
    fixture: &Scenario,
    mut faults: FaultPlan,
) -> Result<(), Box<dyn std::error::Error>> {
    let overrides: SettingsOverrides =
        serde_json::from_value(Value::Object(fixture.config_overrides.clone()))?;
    let settings = overrides.apply();
    let clock = fixture.clock()?;
    let root = tempfile::tempdir()?;
    let initial_devices = fixture.devices()?;
    let devices = connect_all(
        &fixture.initial_state,
        &initial_devices,
        root.path(),
        &settings,
    )?;
    let repository = selected_with(10, 500_000)?;
    let network = initial_network(&fixture.initial_state)?;
    recorded(&network)?.fault = faults.wire.take();

    let mut replay = Replay {
        fixture,
        faults,
        settings,
        clock,
        initial_devices,
        devices,
        repository,
        network,
        uploads: 0,
        moves: 0,
    };
    for step in &fixture.operations {
        replay.apply(serde_json::from_value(step.clone())?).await?;
    }
    replay.assert_faults_reached()?;

    assert_outcomes(
        fixture,
        &replay.settings,
        &mut replay.devices,
        &replay.network,
        replay.uploads,
        replay.moves,
    )
}

impl Replay<'_> {
    async fn apply(&mut self, step: Operation) -> Result<(), Box<dyn std::error::Error>> {
        let name = match &step {
            Operation::Sync { device, .. }
            | Operation::LocalWrite { device, .. }
            | Operation::LocalDelete { device, .. }
            | Operation::LocalRename { device, .. }
            | Operation::ConfirmPendingDeletions { device }
            | Operation::ConnectRoute { device, .. }
            | Operation::CancelSync { device } => device,
            Operation::RemoteWrite { path, content } => {
                if !valid_path(path) {
                    return Err(io::Error::other("invalid remote fixture path").into());
                }
                recorded(&self.network)?
                    .outside_write(format!("{CONTENT}{path}"), content.as_bytes().to_vec());
                return Ok(());
            }
            Operation::AdvanceClock { days, seconds } => {
                self.clock.advance_step(*seconds, *days)?;
                return Ok(());
            }
        };
        let device = self
            .devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown fixture device"))?;
        if let Operation::Sync { expect_error, .. } = &step {
            return self.sync(name, expect_error.as_deref()).await;
        }
        device.apply(&step, &self.fixture.id)
    }

    async fn sync(
        &mut self,
        name: &str,
        expect_error: Option<&str>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let device = self
            .devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown fixture device"))?;
        let initial = &self.initial_devices[name];
        let profile = AppProfile {
            display_name: APP,
            folder: APP,
            app_format: NonZeroU32::MIN,
            app_version: "1.0.0",
            platform: &initial.platform,
        };
        let local = FixtureFolder {
            content: &device.content,
            staging: &device.staging,
            cancel_before_put: std::mem::take(&mut self.faults.cancel_upload)
                .then_some(&device.cancel),
            install_faults: &mut self.faults.local,
            disk: Disk::Ordinary,
        };
        let adapter = Batch::new(&self.repository, &self.network, replay_config())?;
        let before = Before::capture(&mut device.state, &self.network)?;
        let options = SyncOptions {
            device: ConflictContext {
                device_label: &initial.label,
                now: self.clock.now(),
            },
            app: &profile,
            cancel: &device.cancel,
            budget: None,
        };
        let mut cycle = Cycle {
            state: &mut device.state,
            status: &mut device.status,
            local,
            adapter,
            settings: &self.settings,
        };
        let (result, reached) = match &mut self.faults.checkpoint {
            Some(remaining) => cycle.run_to_checkpoint(options, remaining).await,
            None => (cycle.run(options).await, Reached::Usual),
        };
        device.cancel = CancellationToken::default();
        self.settle(name, &before, (result, reached), expect_error)
    }

    /// Checks what a finished cycle committed and reported.
    fn settle(
        &mut self,
        name: &str,
        before: &Before,
        (result, reached): (Result<(), SyncError>, Reached),
        expect_error: Option<&str>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let device = self
            .devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown fixture device"))?;
        let interrupted = before.interrupted_at_tree(&result, &self.network)
            || matches!(result, Err(SyncError::Adapter(AdapterError::Interrupted)));
        if interrupted {
            let scope = Scope {
                workspace_id: workspace_id(&self.fixture.initial_state),
                app_id: APP_ID,
            };
            let device_id = &self.initial_devices[name].device_id;
            device.state = StateStore::open(&device.database, scope, device_id)?;
        }
        let after = device.state.snapshot()?;
        let ending = match (&result, reached) {
            (Ok(()), _) => Ending::Succeeded,
            (Err(_), Reached::Usual) => Ending::Failed,
            (Err(_), Reached::Publication) => Ending::FailedAfterPublication,
        };
        before.assert_progress(ending, &after, &self.network, &self.fixture.id)?;
        device.error = if interrupted {
            None
        } else {
            sync_error(&device.status)?
        };
        assert_eq!(device.error.as_deref(), expect_error, "{}", self.fixture.id);
        assert!(
            result.is_ok() || expect_error.is_some() || interrupted,
            "{}: {result:?}",
            self.fixture.id
        );
        let report = device
            .status
            .last_report()
            .ok_or_else(|| io::Error::other("missing sync report"))?;
        self.uploads += report.uploaded;
        self.moves += report.renamed;
        Ok(())
    }

    fn assert_faults_reached(&self) -> io::Result<()> {
        let id = &self.fixture.id;
        assert!(
            self.faults
                .checkpoint
                .is_none_or(|remaining| remaining == 0),
            "{id}: checkpoint fault was not reached"
        );
        assert!(
            self.faults.local.iter().all(|fault| fault.remaining == 0),
            "{id}: local fault was not reached"
        );
        assert!(
            recorded(&self.network)?
                .fault
                .as_ref()
                .is_none_or(|fault| fault.remaining == 0),
            "{id}: wire fault was not reached"
        );
        Ok(())
    }
}

impl Device {
    fn apply(&mut self, step: &Operation, id: &str) -> Result<(), Box<dyn std::error::Error>> {
        match step {
            Operation::LocalWrite { path, content, .. } => {
                write_file(&self.content, path, content.as_bytes())?;
            }
            Operation::LocalDelete { path, .. } => {
                fs::remove_file(fixture_path(&self.content, path)?)?;
            }
            Operation::LocalRename {
                from_path, to_path, ..
            } => {
                let destination = fixture_path(&self.content, to_path)?;
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(fixture_path(&self.content, from_path)?, destination)?;
            }
            Operation::ConfirmPendingDeletions { .. } => {
                let mut session = self.state.try_sync()?;
                let batch = session.pending_deletion_batch()?.unwrap_or_default();
                session.confirm_pending_deletions(&batch)?;
            }
            Operation::ConnectRoute {
                route,
                expect_error,
                ..
            } => {
                let outcome = self.state.try_sync()?.bind_route(route);
                self.error = outcome.err().map(|error| error.to_string());
                assert_eq!(&self.error, expect_error, "{id}");
            }
            Operation::CancelSync { .. } => self.cancel.cancel(),
            Operation::Sync { .. }
            | Operation::AdvanceClock { .. }
            | Operation::RemoteWrite { .. } => {
                return Err(io::Error::other("global step in device operations").into());
            }
        }
        Ok(())
    }
}

/// How far an interrupted checkpoint cycle got.
enum Reached {
    Usual,
    Publication,
}

#[derive(Clone, Copy)]
enum Ending {
    Succeeded,
    Failed,
    FailedAfterPublication,
}

struct Cycle<'a, L, A> {
    state: &'a mut StateStore,
    status: &'a mut SyncStatus,
    local: L,
    adapter: A,
    settings: &'a Settings,
}

impl<L: LocalFiles, A: StorageAdapter> Cycle<'_, L, A> {
    async fn run(&mut self, options: SyncOptions<'_>) -> Result<(), SyncError> {
        self.status
            .sync_now(
                self.state,
                &mut self.local,
                &mut self.adapter,
                self.settings,
                options,
                |_| {},
            )
            .await
            .map(|_| ())
    }

    /// Stops between publication and the local commit on the chosen attempt.
    async fn run_to_checkpoint(
        &mut self,
        options: SyncOptions<'_>,
        remaining: &mut u64,
    ) -> (Result<(), SyncError>, Reached) {
        let mut reached = Reached::Usual;
        let mut run = self.status.start(self.settings, options, |_| {});
        let result = async {
            let mut session = self.state.try_sync()?;
            let progress = run
                .prepare(
                    &mut session,
                    &mut self.local,
                    &mut self.adapter,
                    self.settings,
                )
                .await?;
            if counted_down(remaining) {
                reached = Reached::Publication;
                return Err(AdapterError::Interrupted.into());
            }
            run.check()?;
            session.commit_progress(&progress)?;
            Ok(())
        }
        .await;
        self.status.finish(run, &result, |_| {});
        (result, reached)
    }
}

fn counted_down(remaining: &mut u64) -> bool {
    if *remaining == 0 {
        return false;
    }
    *remaining -= 1;
    *remaining == 0
}

/// Local and remote state before a cycle.
struct Before {
    snapshot: Snapshot,
    tip: String,
    tree_fault_pending: bool,
}

impl Before {
    fn capture(
        state: &mut StateStore,
        network: &Recorded,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let snapshot = state.snapshot()?;
        let remote = recorded(network)?;
        let tree_fault_pending = remote.fault.as_ref().is_some_and(|fault| {
            matches!(&fault.boundary, WireBoundary::ConflictTree(_)) && fault.remaining != 0
        });
        Ok(Self {
            snapshot,
            tip: remote.tip.clone(),
            tree_fault_pending,
        })
    }

    fn interrupted_at_tree(&self, result: &Result<(), SyncError>, network: &Recorded) -> bool {
        self.tree_fault_pending
            && result.as_ref().is_err_and(|error| {
                matches!(error, SyncError::Adapter(AdapterError::Storage))
                    && tree_fault_fired(network)
            })
    }

    fn assert_progress(
        &self,
        ending: Ending,
        after: &Snapshot,
        network: &Recorded,
        id: &str,
    ) -> io::Result<()> {
        if matches!(ending, Ending::Succeeded) {
            let tip = recorded(network)?.tip.clone();
            // A cycle that leaves something for a later one keeps the old checkpoint.
            let waiting = matches!(
                id,
                "conflict_copy_staged_until_guard_available" | "local_edit_during_download"
            ) && after.checkpoint == self.snapshot.checkpoint;
            assert!(
                waiting || after.checkpoint.as_deref() == Some(tip.as_str()),
                "{id}"
            );
            return Ok(());
        }
        assert_eq!(
            after, &self.snapshot,
            "{id}: failed cycle committed local progress"
        );
        if matches!(ending, Ending::Failed) {
            assert_eq!(
                recorded(network)?.tip,
                self.tip,
                "{id}: failed cycle published a commit"
            );
        }
        Ok(())
    }
}

fn tree_fault_fired(network: &Recorded) -> bool {
    network.0.lock().is_ok_and(|remote| {
        remote.fault.as_ref().is_some_and(|fault| {
            matches!(&fault.boundary, WireBoundary::ConflictTree(_)) && fault.remaining == 0
        })
    })
}

fn assert_outcomes(
    fixture: &Scenario,
    settings: &Settings,
    devices: &mut BTreeMap<String, Device>,
    network: &Recorded,
    uploads: u64,
    moves: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let expected: Expected = serde_json::from_value(Value::Object(fixture.expected.clone()))?;
    assert!(expected.invariants.iter().all(|invariant| {
        matches!(
            invariant.as_str(),
            "no_data_loss"
                | "idempotent_duplicate_delivery"
                | "checkpoint_not_advanced_on_error"
                | "unknown_metadata_preserved"
        )
    }));
    let network = recorded(network)?;
    assert_remote(&fixture.id, &expected, &network);
    assert_action_counts(&fixture.id, &expected, &network, uploads, moves)?;
    assert_metadata(&fixture.id, &expected, &network)?;

    for (name, expected) in &expected.devices {
        let device = devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown expected device"))?;
        assert_device(fixture, settings, name, device, expected)?;
    }
    Ok(())
}

/// Remote content files and the number of deletion records.
fn assert_remote(id: &str, expected: &Expected, network: &Replies) {
    let remote: BTreeMap<_, _> = network
        .files
        .iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix(CONTENT)
                .map(|path| (path, bytes.as_slice()))
        })
        .collect();
    let expected_remote = expected
        .remote_files
        .iter()
        .map(|(path, file)| (path.as_str(), file.content.as_bytes()))
        .collect();
    assert_eq!(remote, expected_remote, "{id}: remote files");

    if let Some(count) = expected.tombstones_count {
        let actual: usize = network
            .files
            .iter()
            .filter(|(path, _)| path.starts_with(TOMBSTONES))
            .map(|(_, bytes)| {
                bytes
                    .split(|byte| *byte == b'\n')
                    .filter(|line| !line.is_empty())
                    .count()
            })
            .sum();
        assert_eq!(actual, count, "{id}: deletion records");
    }
}

fn assert_action_counts(
    id: &str,
    expected: &Expected,
    network: &Replies,
    uploads: u64,
    moves: u64,
) -> io::Result<()> {
    for (action, count) in &expected.adapter_action_counts {
        let actual = match action.as_str() {
            "get" => u64::from(network.content_gets),
            "put" => uploads,
            "move" => moves,
            "delete" => u64::from(network.content_deletes) - moves,
            _ => return Err(io::Error::other("unsupported fixture action assertion")),
        };
        assert_eq!(actual, u64::from(*count), "{id}: {action}");
    }
    Ok(())
}

fn assert_metadata(
    id: &str,
    expected: &Expected,
    network: &Replies,
) -> Result<(), Box<dyn std::error::Error>> {
    for (path, expected) in &expected.remote_metadata {
        let bytes = network
            .files
            .get(path)
            .ok_or_else(|| io::Error::other("expected metadata missing"))?;
        assert_eq!(
            &serde_json::from_slice::<Value>(bytes)?,
            expected,
            "{id}: {path}"
        );
    }
    Ok(())
}

fn assert_device(
    fixture: &Scenario,
    settings: &Settings,
    name: &str,
    device: &mut Device,
    expected: &serde_json::Map<String, Value>,
) -> Result<(), Box<dyn std::error::Error>> {
    let scan = scan_local(&device.content, &BTreeMap::new(), settings)?;
    let actual = scan
        .index
        .into_keys()
        .map(|path| Ok((path.clone(), fs::read(device.content.join(path))?)))
        .collect::<io::Result<BTreeMap<_, _>>>()?;
    if !expected.contains_key("local_files") {
        return Err(io::Error::other("missing expected local files").into());
    }
    if !expected.contains_key("last_error") {
        assert!(device.error.is_none(), "{}: {name}", fixture.id);
    }
    DeviceOutcome {
        files: &actual,
        store: &mut device.state,
        status: &device.status,
        error: &serde_json::json!(device.error),
    }
    .check(expected, |path, revision| {
        translate_revision(&fixture.initial_state, path, revision)
    })?;
    Ok(())
}

#[tokio::test]
async fn replays_shared_scenarios_through_the_github_adapter()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut ordinary = 0;
    let mut injected = 0;
    let mut skipped: Vec<String> = Vec::new();
    for fixture in load_scenarios(&directory)? {
        let faults = fixture.fault_rules();
        let Some(plan) = FaultPlan::from_fixture(&faults) else {
            skipped.push(fixture.id);
            continue;
        };
        replay(&fixture, plan)
            .await
            .map_err(|error| io::Error::other(format!("{}: {error}", fixture.id)))?;
        if faults.is_empty() {
            ordinary += 1;
        } else {
            injected += 1;
        }
    }
    assert_eq!((ordinary, injected), (34, 18));
    // Every shared scenario the GitHub replay cannot run, with the reason and
    // where the behaviour is covered instead. A new fixture that is not listed
    // here fails the test, so exclusions cannot grow unnoticed.
    const EXCLUDED: [(&str, &str); 9] = [
        ("folder_delete_recovery", "folder route: deletion journal"),
        ("folder_delete_recreated", "folder route: deletion journal"),
        (
            "folder_delete_recreated_same_bytes",
            "folder route: deletion journal",
        ),
        (
            "folder_delete_staging_race",
            "folder route: deletion journal",
        ),
        (
            "lost_cursor_full_reconcile",
            "GitHub issues no listing cursor",
        ),
        (
            "duplicate_listing",
            "snapshot test: duplicate tree entries are rejected",
        ),
        (
            "partial_listing_keeps_local",
            "snapshot test: incomplete subtrees are refused",
        ),
        (
            "create_race_matching_bytes",
            "adapter test: concurrent winner is preserved",
        ),
        (
            "stale_upload_conflict",
            "adapter test: stale branch and file guards",
        ),
    ];
    let mut expected: Vec<&str> = EXCLUDED.iter().map(|(id, _)| *id).collect();
    expected.sort_unstable();
    assert_eq!(skipped, expected, "unlisted or newly runnable scenarios");
    eprintln!(
        "Replayed {ordinary} ordinary scenarios and {injected} fault-injection scenarios through the GitHub adapter."
    );
    Ok(())
}
