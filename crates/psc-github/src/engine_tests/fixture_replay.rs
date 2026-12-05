//! Run the shared three-way comparison fixtures through the GitHub wire adapter.

use serde::Deserialize;
use time::{SignedDuration, format_description::well_known::Rfc3339};

use psc_state::{BaseEntry, PathChange};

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

#[derive(Deserialize)]
struct Fixture {
    id: String,
    #[serde(default)]
    config_overrides: SettingsOverrides,
    initial_state: Initial,
    operations: Vec<Operation>,
    expected: Expected,
}

#[derive(Deserialize)]
struct Fault {
    on_action: String,
    fault: String,
    occurrence: Option<u32>,
    path: Option<String>,
    http_status: Option<u16>,
    retry_after_seconds: Option<u64>,
    concurrent_content: Option<String>,
}

enum WireBoundary {
    Listing,
    Publication,
    ConflictTree(String),
}

pub(super) struct WireFault {
    boundary: WireBoundary,
    remaining: u32,
    error: RepositoryError,
}

impl WireFault {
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
    Guard(Option<String>),
    Interrupted,
}

pub(super) struct InstallFault {
    path: Option<String>,
    remaining: u32,
    outcome: InstallOutcome,
}

impl InstallFault {
    fn from_fixture(fault: &Fault) -> Option<Self> {
        if fault.on_action != "replace_local" {
            return None;
        }
        let outcome = match fault.fault.as_str() {
            "precondition_failed" => InstallOutcome::Guard(fault.concurrent_content.clone()),
            "crash_process" => InstallOutcome::Interrupted,
            _ => return None,
        };
        Some(Self {
            path: fault.path.clone(),
            remaining: fault.occurrence.unwrap_or(1),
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
    checkpoint: Option<u32>,
    cancel_upload: bool,
    wire: Option<WireFault>,
    local: Vec<InstallFault>,
}

impl FaultPlan {
    fn from_fixture(faults: &[Fault]) -> Option<Self> {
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
            return if faults.is_empty() {
                Some(Self::default())
            } else {
                None
            };
        };
        let count = fault.occurrence.unwrap_or(1);
        let mut plan = Self::default();
        if let Some(path) = &fault.path {
            if fault.on_action != "put" || fault.fault != "crash_process" {
                return None;
            }
            plan.wire = Some(WireFault {
                boundary: WireBoundary::ConflictTree(format!("{CONTENT}{path}")),
                remaining: count,
                error: RepositoryError::Transport(HttpError::Failed),
            });
            return Some(plan);
        }
        let (boundary, error) = match (fault.on_action.as_str(), fault.fault.as_str()) {
            ("checkpoint", "crash_process") => {
                plan.checkpoint = Some(count);
                return Some(plan);
            }
            ("put", "cancel_token") if count == 1 => {
                plan.cancel_upload = true;
                return Some(plan);
            }
            ("list", "auth_expired") => (WireBoundary::Listing, RepositoryError::Http(401)),
            ("list", "offline") => (
                WireBoundary::Listing,
                RepositoryError::Transport(HttpError::Offline),
            ),
            ("put", "permission_denied") => (WireBoundary::Publication, RepositoryError::Http(403)),
            ("put", "quota_exceeded") => (WireBoundary::Publication, RepositoryError::Http(507)),
            ("put", "provider_5xx") => (
                WireBoundary::Publication,
                RepositoryError::Http(fault.http_status.unwrap_or(503)),
            ),
            ("put", "rate_limited") => {
                let mut headers = HeaderMap::new();
                if let Some(seconds) = fault.retry_after_seconds {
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
        plan.wire = Some(WireFault {
            boundary,
            remaining: count,
            error,
        });
        Some(plan)
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsOverrides {
    mass_delete_percent_threshold: Option<u8>,
    mass_delete_count_threshold: Option<u64>,
    max_file_size_bytes: Option<u64>,
    max_retries: Option<u32>,
    default_sync_budget_ms: Option<u64>,
}

impl SettingsOverrides {
    fn apply(&self) -> Settings {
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

#[derive(Deserialize)]
struct Initial {
    clock: String,
    remote_files: BTreeMap<String, RemoteFile>,
    devices: BTreeMap<String, InitialDevice>,
    #[serde(default)]
    tombstones: Vec<Value>,
    #[serde(default)]
    remote_metadata: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct RemoteFile {
    content: String,
    revision: String,
}

#[derive(Deserialize)]
struct CommonBase {
    content_hash: String,
    revision: String,
}

#[derive(Deserialize)]
struct InitialDevice {
    device_id: String,
    label: String,
    platform: String,
    local_files: BTreeMap<String, String>,
    #[serde(default)]
    base_state: BTreeMap<String, CommonBase>,
    checkpoint: Option<String>,
    last_sync_at: Option<String>,
    bound_route: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Operation {
    Sync {
        device: String,
        expect_error: Option<String>,
    },
    LocalWrite {
        device: String,
        path: String,
        content: String,
    },
    RemoteWrite {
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
    ConfirmPendingDeletions {
        device: String,
    },
    ConnectRoute {
        device: String,
        route: String,
        expect_error: Option<String>,
    },
    CancelSync {
        device: String,
    },
    AdvanceClock {
        days: Option<i64>,
        seconds: Option<i64>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    remote_files: BTreeMap<String, ExpectedFile>,
    devices: BTreeMap<String, ExpectedDevice>,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedDevice {
    local_files: BTreeMap<String, String>,
    last_error: Option<String>,
    conflicts: Option<Vec<String>>,
    base_state: Option<BTreeMap<String, CommonBase>>,
    checkpoint: Option<String>,
    last_report: Option<BTreeMap<String, Value>>,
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

fn translate_revision(initial: &Initial, path: &str, revision: &str) -> String {
    initial
        .remote_files
        .get(path)
        .filter(|file| file.revision == revision)
        .map_or_else(|| revision.into(), |file| blob_id(file.content.as_bytes()))
}

fn connect_all(
    fixture: &Fixture,
    root: &Path,
    settings: &Settings,
) -> Result<BTreeMap<String, Device>, Box<dyn std::error::Error>> {
    let mut devices = BTreeMap::new();
    for (name, initial) in &fixture.initial_state.devices {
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
                workspace_id: workspace_id(&fixture.initial_state),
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
                            revision: translate_revision(
                                &fixture.initial_state,
                                path,
                                &base.revision,
                            ),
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

fn workspace_id(initial: &Initial) -> &str {
    initial
        .remote_metadata
        .get(METADATA)
        .and_then(|marker| marker["workspace_id"].as_str())
        .unwrap_or(WORKSPACE)
}

fn initial_network(initial: &Initial) -> Result<Recorded, Box<dyn std::error::Error>> {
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

async fn replay(fixture: Fixture, mut faults: FaultPlan) -> Result<(), Box<dyn std::error::Error>> {
    let settings = fixture.config_overrides.apply();
    let mut now = OffsetDateTime::parse(&fixture.initial_state.clock, &Rfc3339)?;
    let root = tempfile::tempdir()?;
    let mut devices = connect_all(&fixture, root.path(), &settings)?;
    let repository = selected_with(10, 500_000)?;
    let network = initial_network(&fixture.initial_state)?;
    network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?
        .fault = faults.wire.take();

    let mut uploads = 0;
    let mut moves = 0;
    for step in &fixture.operations {
        let name = match step {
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
                network
                    .0
                    .lock()
                    .map_err(|_| io::Error::other("recorded state lock"))?
                    .outside_write(format!("{CONTENT}{path}"), content.as_bytes().to_vec());
                continue;
            }
            Operation::AdvanceClock { days, seconds } => {
                let delta = match (days, seconds) {
                    (Some(days), None) => SignedDuration::seconds(
                        days.checked_mul(86_400)
                            .ok_or_else(|| io::Error::other("clock overflow"))?,
                    ),
                    (None, Some(seconds)) => SignedDuration::seconds(*seconds),
                    _ => return Err(io::Error::other("invalid clock advance").into()),
                };
                now = now
                    .checked_add(delta)
                    .ok_or_else(|| io::Error::other("clock overflow"))?;
                continue;
            }
        };
        let device = devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown fixture device"))?;
        match step {
            Operation::Sync { expect_error, .. } => {
                let initial = &fixture.initial_state.devices[name];
                let profile = AppProfile {
                    display_name: APP,
                    folder: APP,
                    app_format: NonZeroU32::MIN,
                    app_version: "1.0.0",
                    platform: &initial.platform,
                };
                let mut local = FixtureFolder {
                    content: &device.content,
                    staging: &device.staging,
                    cancel_before_put: std::mem::take(&mut faults.cancel_upload)
                        .then_some(&device.cancel),
                    install_faults: &mut faults.local,
                };
                let mut adapter = Batch::new(&repository, &network, replay_config())?;
                let before = device.state.snapshot()?;
                let (prior_tip, tree_fault_pending) = {
                    let remote = network
                        .0
                        .lock()
                        .map_err(|_| io::Error::other("recorded state lock"))?;
                    let tree_fault_pending = remote.fault.as_ref().is_some_and(|fault| {
                        matches!(&fault.boundary, WireBoundary::ConflictTree(_))
                            && fault.remaining != 0
                    });
                    (remote.tip.clone(), tree_fault_pending)
                };
                let options = SyncOptions {
                    device: ConflictContext {
                        device_label: &initial.label,
                        now,
                    },
                    app: &profile,
                    cancel: &device.cancel,
                    budget: None,
                };
                let mut interrupted_after_publication = false;
                let result = if let Some(remaining) = &mut faults.checkpoint {
                    let mut run = device.status.start(&settings, options, |_| {});
                    let result = async {
                        let mut session = device.state.try_sync()?;
                        let progress = run
                            .prepare(&mut session, &mut local, &mut adapter, &settings)
                            .await?;
                        if *remaining > 0 {
                            *remaining -= 1;
                            if *remaining == 0 {
                                interrupted_after_publication = true;
                                return Err(AdapterError::Interrupted.into());
                            }
                        }
                        run.check()?;
                        session.commit_progress(&progress)?;
                        Ok(())
                    }
                    .await;
                    device.status.finish(run, &result, |_| {});
                    result
                } else {
                    device
                        .status
                        .sync_now(
                            &mut device.state,
                            &mut local,
                            &mut adapter,
                            &settings,
                            options,
                            |_| {},
                        )
                        .await
                        .map(|_| ())
                };
                device.cancel = CancellationToken::default();
                let interrupted_at_tree = tree_fault_pending
                    && result.as_ref().is_err_and(|error| {
                        matches!(error, SyncError::Adapter(AdapterError::Storage))
                            && network.0.lock().is_ok_and(|remote| {
                                remote.fault.as_ref().is_some_and(|fault| {
                                    matches!(&fault.boundary, WireBoundary::ConflictTree(_))
                                        && fault.remaining == 0
                                })
                            })
                    });
                let interrupted = interrupted_at_tree
                    || matches!(result, Err(SyncError::Adapter(AdapterError::Interrupted)));
                if interrupted {
                    device.state = StateStore::open(
                        &device.database,
                        Scope {
                            workspace_id: workspace_id(&fixture.initial_state),
                            app_id: APP_ID,
                        },
                        &initial.device_id,
                    )?;
                }
                let after = device.state.snapshot()?;
                if result.is_ok() {
                    let tip = network
                        .0
                        .lock()
                        .map_err(|_| io::Error::other("recorded state lock"))?
                        .tip
                        .clone();
                    assert_eq!(after.checkpoint.as_deref(), Some(tip.as_str()));
                } else {
                    assert_eq!(
                        after, before,
                        "{}: failed cycle committed local progress",
                        fixture.id
                    );
                    if !interrupted_after_publication {
                        let remote = network
                            .0
                            .lock()
                            .map_err(|_| io::Error::other("recorded state lock"))?;
                        assert_eq!(
                            remote.tip, prior_tip,
                            "{}: failed cycle published a commit",
                            fixture.id
                        );
                    }
                }
                device.error = if interrupted {
                    None
                } else {
                    sync_error(&device.status)?
                };
                assert_eq!(&device.error, expect_error, "{}", fixture.id);
                assert!(
                    result.is_ok() || expect_error.is_some() || interrupted,
                    "{}: {result:?}",
                    fixture.id
                );
                let report = device
                    .status
                    .last_report()
                    .ok_or_else(|| io::Error::other("missing sync report"))?;
                uploads += report.uploaded;
                moves += report.renamed;
            }
            Operation::LocalWrite { path, content, .. } => {
                write_file(&device.content, path, content.as_bytes())?
            }
            Operation::LocalDelete { path, .. } => {
                fs::remove_file(fixture_path(&device.content, path)?)?
            }
            Operation::LocalRename {
                from_path, to_path, ..
            } => {
                let destination = fixture_path(&device.content, to_path)?;
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(fixture_path(&device.content, from_path)?, destination)?;
            }
            Operation::ConfirmPendingDeletions { .. } => {
                device.state.try_sync()?.confirm_pending_deletions()?
            }
            Operation::ConnectRoute {
                route,
                expect_error,
                ..
            } => {
                let outcome = device.state.try_sync()?.bind_route(route);
                device.error = outcome.err().map(|error| error.to_string());
                assert_eq!(&device.error, expect_error, "{}", fixture.id);
            }
            Operation::CancelSync { .. } => device.cancel.cancel(),
            Operation::AdvanceClock { .. } | Operation::RemoteWrite { .. } => {
                return Err(io::Error::other("global step in device operations").into());
            }
        }
    }

    assert!(
        faults.checkpoint.is_none_or(|remaining| remaining == 0),
        "{}: checkpoint fault was not reached",
        fixture.id
    );
    assert!(
        faults.local.iter().all(|fault| fault.remaining == 0),
        "{}: local fault was not reached",
        fixture.id
    );
    let remote = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
    assert!(
        remote
            .fault
            .as_ref()
            .is_none_or(|fault| fault.remaining == 0),
        "{}: wire fault was not reached",
        fixture.id
    );
    drop(remote);

    assert_outcomes(&fixture, &settings, &mut devices, &network, uploads, moves)
}

fn assert_outcomes(
    fixture: &Fixture,
    settings: &Settings,
    devices: &mut BTreeMap<String, Device>,
    network: &Recorded,
    uploads: u64,
    moves: u64,
) -> Result<(), Box<dyn std::error::Error>> {
    let expected = &fixture.expected;
    assert!(expected.invariants.iter().all(|invariant| {
        matches!(
            invariant.as_str(),
            "no_data_loss"
                | "idempotent_duplicate_delivery"
                | "checkpoint_not_advanced_on_error"
                | "unknown_metadata_preserved"
        )
    }));
    let network = network
        .0
        .lock()
        .map_err(|_| io::Error::other("recorded state lock"))?;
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
    assert_eq!(remote, expected_remote, "{}: remote files", fixture.id);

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
        assert_eq!(actual, count, "{}: deletion records", fixture.id);
    }
    for (action, count) in &expected.adapter_action_counts {
        let actual = match action.as_str() {
            "get" => u64::from(network.content_gets),
            "put" => uploads,
            "move" => moves,
            "delete" => u64::from(network.content_deletes) - moves,
            _ => return Err(io::Error::other("unsupported fixture action assertion").into()),
        };
        assert_eq!(actual, u64::from(*count), "{}: {action}", fixture.id);
    }

    for (path, expected) in &expected.remote_metadata {
        let bytes = network
            .files
            .get(path)
            .ok_or_else(|| io::Error::other("expected metadata missing"))?;
        assert_eq!(
            &serde_json::from_slice::<Value>(bytes)?,
            expected,
            "{}: {path}",
            fixture.id
        );
    }

    for (name, expected) in &expected.devices {
        let device = devices
            .get_mut(name)
            .ok_or_else(|| io::Error::other("unknown expected device"))?;
        let scan = scan_local(&device.content, &BTreeMap::new(), settings)?;
        let actual = scan
            .index
            .into_keys()
            .map(|path| Ok((path.clone(), fs::read(device.content.join(path))?)))
            .collect::<io::Result<BTreeMap<_, _>>>()?;
        let files = expected
            .local_files
            .iter()
            .map(|(path, bytes)| (path.clone(), bytes.as_bytes().to_vec()))
            .collect();
        assert_eq!(actual, files, "{}: {name} local files", fixture.id);
        assert_eq!(device.error, expected.last_error, "{}: {name}", fixture.id);

        if let Some(checkpoint) = &expected.checkpoint {
            assert_eq!(
                device.state.snapshot()?.checkpoint.as_ref(),
                Some(checkpoint),
                "{}: {name} checkpoint",
                fixture.id
            );
        }
        if let Some(fields) = &expected.last_report {
            let report = serde_json::to_value(device.status.last_report())?;
            for (name, value) in fields {
                assert_eq!(&report[name], value, "{}: {name} report field", fixture.id);
            }
        }
        if let Some(copies) = &expected.conflicts {
            let actual: Vec<_> = device
                .state
                .try_sync()?
                .list_conflicts()?
                .into_iter()
                .map(|entry| entry.copy_path)
                .collect();
            assert_eq!(&actual, copies, "{}: {name} conflicts", fixture.id);
        }
        if let Some(bases) = &expected.base_state {
            let actual = device.state.snapshot()?.bases;
            let expected = bases
                .iter()
                .map(|(path, base)| {
                    (
                        path.clone(),
                        BaseEntry {
                            content_hash: base.content_hash.clone(),
                            revision: translate_revision(
                                &fixture.initial_state,
                                path,
                                &base.revision,
                            ),
                        },
                    )
                })
                .collect();
            assert_eq!(actual, expected, "{}: {name} common bases", fixture.id);
        }
    }
    Ok(())
}

#[tokio::test]
async fn replays_shared_scenarios_through_the_github_adapter()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut paths = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    let mut ordinary = 0;
    let mut injected = 0;
    let mut skipped: Vec<String> = Vec::new();
    for path in paths {
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let source = fs::read(path)?;
        let envelope: Value = serde_json::from_slice(&source)?;
        let faults: Vec<Fault> = envelope
            .get("faults")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let id = envelope["id"].as_str().unwrap_or("unknown fixture");
        let Some(plan) = FaultPlan::from_fixture(&faults) else {
            skipped.push(id.to_owned());
            continue;
        };
        let fixture = serde_json::from_slice(&source)?;
        replay(fixture, plan)
            .await
            .map_err(|error| io::Error::other(format!("{id}: {error}")))?;
        if faults.is_empty() {
            ordinary += 1;
        } else {
            injected += 1;
        }
    }
    assert_eq!((ordinary, injected), (31, 18));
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
