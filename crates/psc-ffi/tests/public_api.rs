//! Verify the Rust entry points that back the generated host bindings.

#![cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use psc_ffi::{
    ChangeCheck, Config, ConfigOverrides, ConnectResponse, ConnectStep, Psc, PscError, Route,
    Status, StatusEvent, StatusListener, SyncReport, WorkspaceInfo,
};
use psc_state::{DeletionStage, NewConflictCopy, PendingFileOperation, Scope, StateStore};
use serde_json::json;

const WORKSPACE: &str = "fe87ff00-db14-4aa8-b732-7d1a930736fe";
const DEVICE: &str = "b0a720df-e7a2-4fb2-b500-db3a96cf2a6c";
const CREATED: &str = "2026-01-01T12:00:00Z";

struct Fixture {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    local: PathBuf,
    data: PathBuf,
}

impl Fixture {
    fn new() -> std::io::Result<Self> {
        let scratch = tempfile::tempdir()?;
        let root = scratch.path().join("workspace");
        let local = scratch.path().join("content");
        let data = scratch.path().join("state");
        fs::create_dir_all(root.join("PSC/apps"))?;
        fs::create_dir_all(root.join("PSC/devices").join(DEVICE))?;
        fs::create_dir(&local)?;
        fs::create_dir(&data)?;
        let fixture = Self {
            _scratch: scratch,
            root,
            local,
            data,
        };
        fixture.write_marker(WORKSPACE, 1)?;
        for app in ["sample", "other"] {
            fs::write(
                fixture.root.join("PSC/apps").join(format!("{app}.json")),
                json!({
                    "format":1,"min_reader_format":1,"app_id":app,
                    "display_name":app,"folder":if app == "sample" { "Sample" } else {"Other"},
                    "app_format":1,"published":[]
                })
                .to_string(),
            )?;
            fs::write(
                fixture
                    .root
                    .join("PSC/devices")
                    .join(DEVICE)
                    .join(format!("{app}.json")),
                json!({
                    "format":1,"min_reader_format":1,"device_id":DEVICE,
                    "label":app,"platform":"macos","app_version":"1","psc_version":"1",
                    "last_sync_at":CREATED
                })
                .to_string(),
            )?;
        }
        Ok(fixture)
    }

    fn write_marker(&self, id: &str, minimum: u32) -> std::io::Result<()> {
        fs::write(
            self.root.join("PSC/workspace.json"),
            json!({
                "format":minimum,"min_reader_format":minimum,"workspace_id":id,
                "created_at":CREATED,"created_by_app":"sample"
            })
            .to_string(),
        )
    }

    fn config(&self) -> Config {
        Self::config_for(&self.local, &self.data)
    }

    fn config_for(local: &Path, data: &Path) -> Config {
        Config {
            app_id: "sample".into(),
            app_display_name: "Sample".into(),
            app_folder_name: "Sample".into(),
            app_format: 1,
            app_version: "1".into(),
            device_label: "Synthetic device".into(),
            local_folder: local.to_string_lossy().into_owned(),
            data_dir: data.to_string_lossy().into_owned(),
            provider_client_ids: HashMap::new(),
            settings: None,
        }
    }

    fn response(&self) -> ConnectResponse {
        ConnectResponse::Folder {
            path: self.root.to_string_lossy().into_owned(),
        }
    }

    fn state(&self) -> PathBuf {
        self.data.join("sample.sqlite")
    }
}

struct Listener {
    psc: Weak<Psc>,
    observed: Arc<Mutex<Vec<(StatusEvent, bool)>>>,
}

impl StatusListener for Listener {
    fn status_changed(&self, event: StatusEvent) {
        if let Some(psc) = self.psc.upgrade()
            && let Ok(status) = psc.status()
            && let Ok(mut observed) = self.observed.lock()
        {
            observed.push((event, status.connected));
        }
    }
}

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn locked<T>(shared: &Mutex<T>) -> std::io::Result<MutexGuard<'_, T>> {
    shared
        .lock()
        .map_err(|_| std::io::Error::other("test state lock"))
}

#[tokio::test]
async fn folder_connection_reads_metadata_and_emits_events_outside_its_lock()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let marker = fixture.root.join("PSC/workspace.json");
    let original = fs::read(&marker)?;
    let local_note = fixture.local.join("note.md");
    fs::write(&local_note, b"retain this note")?;
    let psc = Psc::new(fixture.config(), None, None)?;
    assert_eq!(psc.status()?, Status::default());
    assert!(!fixture.state().exists());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let subscription = psc.subscribe(Box::new(Listener {
        psc: Arc::downgrade(&psc),
        observed: observed.clone(),
    }))?;

    assert_eq!(
        psc.clone().begin_connect(Route::Folder).await?,
        ConnectStep::RequestFolder
    );
    assert_eq!(
        psc.clone()
            .complete_connect(fixture.response())
            .await?
            .workspace_id,
        WORKSPACE
    );
    assert!(psc.status()?.connected);
    // A folder has no tip to ask for.
    assert_eq!(
        psc.clone().check_for_changes().await,
        Ok(ChangeCheck::Changed)
    );
    assert_metadata_listing(&psc).await?;
    assert_eq!(fs::read(&marker)?, original);
    assert_deletion_approval(&fixture, &psc)?;

    let persisted = psc.status()?;
    assert_eq!(psc.disconnect(false), Err(PscError::GuardUnavailable));
    assert_eq!(psc.status()?, persisted);
    psc.disconnect(true)?;
    assert_eq!(fs::read(local_note)?, b"retain this note");
    assert_eq!(psc.status()?, Status::default());
    assert_eq!(
        psc.clone().workspace_info().await,
        Err(PscError::NotConnected)
    );
    assert_eq!(
        psc.clone().check_for_changes().await,
        Err(PscError::NotConnected)
    );
    assert_eq!(fs::read(&marker)?, original);
    assert_eq!(
        locked(&observed)?.as_slice(),
        [
            (StatusEvent::Connected, true),
            (StatusEvent::Disconnected, false)
        ]
    );
    drop(subscription);
    psc.clone().begin_connect(Route::Folder).await?;
    psc.clone().complete_connect(fixture.response()).await?;
    assert_eq!(locked(&observed)?.len(), 2);
    Ok(())
}

async fn assert_metadata_listing(psc: &Arc<Psc>) -> TestResult {
    assert_eq!(psc.clone().workspace_info().await?.workspace_id, WORKSPACE);
    let apps = psc.clone().list_apps().await?;
    assert_eq!(
        apps.iter()
            .map(|app| app.app_id.as_str())
            .collect::<Vec<_>>(),
        ["other", "sample"]
    );
    let devices = psc.clone().list_devices().await?;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].label, "sample");
    Ok(())
}

fn assert_deletion_approval(fixture: &Fixture, psc: &Psc) -> TestResult {
    let mut state = StateStore::open_existing(&fixture.state())?;
    assert!(!state.try_sync()?.deletion_batch_approved("first")?);
    assert_eq!(
        psc.confirm_pending_deletions("changed".into()),
        Err(PscError::StaleDeletionBatch)
    );
    assert!(!state.try_sync()?.deletion_batch_approved("first")?);
    psc.confirm_pending_deletions("first".into())?;
    assert!(state.try_sync()?.deletion_batch_approved("first")?);
    assert!(!state.try_sync()?.deletion_batch_approved("changed")?);
    Ok(())
}

#[tokio::test]
async fn one_extra_file_syncs_when_its_extension_is_not_allowed() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let outside = with_extra_file(&first, &lease, "../roles.json");
    assert_eq!(
        outside.err(),
        Some(PscError::InvalidConfig {
            field: "extra_file_path".into()
        })
    );
    let psc = with_extra_file(&first, &lease, ".app/roles.json")?;
    let other = with_extra_file(&second, &lease, ".app/roles.json")?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    fs::create_dir(first.local.join(".app"))?;
    fs::write(first.local.join(".app/roles.json"), "{}")?;
    fs::write(first.local.join("looks.json"), "{}")?;

    assert_eq!(psc.sync_now(None, None).await?.error, None);
    assert_eq!(other.sync_now(None, None).await?.error, None);

    assert_eq!(fs::read(second.local.join(".app/roles.json"))?, b"{}");
    assert!(!second.local.join("looks.json").exists());
    Ok(())
}

#[tokio::test]
async fn taking_the_extra_file_away_mid_copy_leaves_notes_syncing() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let psc = with_extra_file(&first, &lease, ".app/roles.json")?;
    let other = with_extra_file(&second, &lease, ".app/roles.json")?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    let shared = || ConnectResponse::Folder {
        path: empty.to_string_lossy().into_owned(),
    };
    let mine = b"my roles";
    StateStore::open_existing(&second.state())?
        .try_sync()?
        .stage_conflict_copy(
            &NewConflictCopy {
                path: ".app/roles.json",
                first_path: ".app/roles (conflict Phone 2026-01-01 1200).json",
                copy_path: ".app/roles (conflict Phone 2026-01-01 1200).json",
                suffix: 1,
                content_hash: &psc_core::sync::content_hash(mine),
                outgoing: false,
            },
            mine,
        )?;
    drop(other);
    let mut config = second.config();
    config.settings = Some(ConfigOverrides {
        allowed_extensions: Some(vec![".md".into()]),
        ..ConfigOverrides::default()
    });
    let without = Psc::new(config, None, Some(Box::new(TestCoordinator(lease.clone()))))?;
    without.clone().begin_connect(Route::Folder).await?;
    without.clone().complete_connect(shared()).await?;
    fs::write(first.local.join("note.md"), "note")?;
    assert_eq!(psc.sync_now(None, None).await?.error, None);

    for _ in 0..2 {
        assert_eq!(without.clone().sync_now(None, None).await?.error, None);
    }

    assert_eq!(fs::read(second.local.join("note.md"))?, b"note");
    assert!(!second.local.join(".app").exists());
    assert_eq!(without.list_conflicts()?.len(), 1);

    // The copy was kept for when the setting comes back.
    drop(without);
    let again = with_extra_file(&second, &lease, ".app/roles.json")?;
    again.clone().begin_connect(Route::Folder).await?;
    again.clone().complete_connect(shared()).await?;
    assert_eq!(again.sync_now(None, None).await?.error, None);
    let copy = second
        .local
        .join(".app/roles (conflict Phone 2026-01-01 1200).json");
    assert_eq!(fs::read(copy)?, mine);
    Ok(())
}

const DATES: &str = ".app/dates";

#[tokio::test]
async fn only_json_directly_in_the_extra_folder_syncs() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let outside = with_extra_folder(&first, &lease, Some("../dates"));
    assert_eq!(
        outside.err(),
        Some(PscError::InvalidConfig {
            field: "extra_folder_path".into()
        })
    );
    let psc = with_extra_folder(&first, &lease, Some(DATES))?;
    let other = with_extra_folder(&second, &lease, Some(DATES))?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    let wanted = [
        ".app/dates/one.json",
        ".app/dates/one (conflict Phone 2026-01-01 1200).json",
    ];
    let unwanted = [
        ".app/dates/one.txt",
        ".app/dates/deeper/one.json",
        ".app/one.json",
        "one.json",
    ];
    fs::create_dir_all(first.local.join(".app/dates/deeper"))?;
    for path in wanted.iter().chain(&unwanted) {
        fs::write(first.local.join(path), "{}")?;
    }

    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);

    for path in wanted {
        assert!(second.local.join(path).exists(), "{path}");
    }
    for path in unwanted {
        assert!(!second.local.join(path).exists(), "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn extra_folder_removals_need_no_approval_and_are_not_listed() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let psc = with_extra_folder(&first, &lease, Some(DATES))?;
    let other = with_extra_folder(&second, &lease, Some(DATES))?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    fs::create_dir_all(first.local.join(DATES))?;
    for number in 0..5 {
        fs::write(first.local.join(format!("{number}.md")), number.to_string())?;
    }
    for number in 0..10 {
        let path = first.local.join(DATES).join(format!("{number}.json"));
        fs::write(path, format!("{{\"n\":{number}}}"))?;
    }
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);

    // Ten of fifteen files would be far past the approval limit if they counted.
    for number in 0..10 {
        fs::remove_file(first.local.join(DATES).join(format!("{number}.json")))?;
    }
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    let report = other.clone().sync_now(None, None).await?;

    assert_eq!(report.error, None);
    assert_eq!(report.deleted, 10);
    assert_eq!(other.list_removed_notes()?, []);

    // Two of five notes is past the limit, however many dates files sit beside them.
    for number in 0..30 {
        let path = first.local.join(DATES).join(format!("{number}.json"));
        fs::write(path, format!("{{\"n\":{number}}}"))?;
    }
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    for number in 0..2 {
        fs::remove_file(first.local.join(format!("{number}.md")))?;
    }
    assert!(matches!(
        psc.clone().sync_now(None, None).await?.error,
        Some(PscError::ConfirmationRequired {
            pending_deletions: 2,
            total_files: 5,
            ..
        })
    ));
    Ok(())
}

#[tokio::test]
async fn changing_only_a_date_on_disk_sends_nothing() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let psc = with_extra_folder(&first, &lease, Some(DATES))?;
    let other = with_extra_folder(&second, &lease, Some(DATES))?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    fs::write(first.local.join("note.md"), "note")?;
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);

    let earlier = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    for fixture in [&first, &second] {
        fs::File::options()
            .write(true)
            .open(fixture.local.join("note.md"))?
            .set_modified(earlier)?;
    }

    for app in [&psc, &other] {
        let report = app.clone().sync_now(None, None).await?;
        assert_eq!(report.error, None);
        assert_eq!(
            (
                report.uploaded,
                report.downloaded,
                report.deleted,
                report.renamed
            ),
            (0, 0, 0, 0)
        );
        assert_eq!(report.conflicts, []);
    }
    let note = fs::metadata(second.local.join("note.md"))?;
    assert_eq!(note.modified()?, earlier);
    Ok(())
}

fn with_extra_folder(
    fixture: &Fixture,
    lease: &Arc<Mutex<LeaseState>>,
    path: Option<&str>,
) -> Result<Arc<Psc>, PscError> {
    let mut config = fixture.config();
    config.settings = Some(ConfigOverrides {
        allowed_extensions: Some(vec![".md".into()]),
        extra_folder_path: path.map(str::to_owned),
        ..ConfigOverrides::default()
    });
    Psc::new(config, None, Some(Box::new(TestCoordinator(lease.clone()))))
}

fn with_extra_file(
    fixture: &Fixture,
    lease: &Arc<Mutex<LeaseState>>,
    path: &str,
) -> Result<Arc<Psc>, PscError> {
    let mut config = fixture.config();
    config.settings = Some(ConfigOverrides {
        allowed_extensions: Some(vec![".md".into()]),
        extra_file_path: Some(path.into()),
        ..ConfigOverrides::default()
    });
    Psc::new(config, None, Some(Box::new(TestCoordinator(lease.clone()))))
}

#[tokio::test]
async fn invalid_or_replaced_workspaces_fail_and_disconnect_preserves_recovery()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let mut config = fixture.config();
    config.data_dir = fixture.root.to_string_lossy().into_owned();
    let bad_location = Psc::new(config, None, None)?;
    bad_location.clone().begin_connect(Route::Folder).await?;
    assert_eq!(
        bad_location.complete_connect(fixture.response()).await,
        Err(PscError::InvalidConfig {
            field: "data_dir".into()
        })
    );
    assert!(!Path::new(&fixture.root).join("sample.sqlite").exists());

    let psc = Psc::new(fixture.config(), None, None)?;
    psc.clone().begin_connect(Route::Folder).await?;
    fixture.write_marker(WORKSPACE, 2)?;
    assert_eq!(
        psc.clone().complete_connect(fixture.response()).await,
        Err(PscError::UpdateRequired {
            found_format: 2,
            supported_format: 1
        })
    );
    assert!(!fixture.state().exists());
    fixture.write_marker(WORKSPACE, 1)?;
    psc.clone().complete_connect(fixture.response()).await?;
    fixture.write_marker("98b2449d-f408-4fb7-b6a3-084fa8ec3914", 1)?;
    assert!(matches!(
        psc.clone().list_apps().await,
        Err(PscError::CorruptMetadata { .. })
    ));

    let mut store = StateStore::open_existing(&fixture.state())?;
    let copy = store.try_sync()?.stage_conflict_copy(
        &NewConflictCopy {
            path: "note.md",
            first_path: "copy.md",
            copy_path: "copy.md",
            suffix: 1,
            content_hash: "fixture-hash",
            outgoing: true,
        },
        b"preserve my edit",
    )?;
    assert_eq!(psc.disconnect(true), Err(PscError::PendingRecovery));
    assert_eq!(psc.list_conflicts()?.len(), 1);
    assert_eq!(
        store.try_sync()?.staged_conflict_bytes(&copy)?,
        b"preserve my edit"
    );
    Ok(())
}

#[derive(Default)]
struct SecureState {
    credentials: HashMap<String, psc_ffi::GitHubCredential>,
    attempted_deletes: Vec<String>,
    offline: bool,
    refuse_delete: bool,
}

struct SecureStore(Arc<Mutex<SecureState>>);

impl psc_ffi::PlatformServices for SecureStore {
    fn load_github_credential(&self, connection: String) -> psc_ffi::CredentialLookup {
        let Ok(state) = self.0.lock() else {
            return psc_ffi::CredentialLookup::Unavailable;
        };
        match state.credentials.get(&connection) {
            Some(value) => psc_ffi::CredentialLookup::Available {
                credential: psc_ffi::GitHubCredential {
                    access_token: value.access_token.clone(),
                    refresh_token: value.refresh_token.clone(),
                    expires_at: value.expires_at,
                },
            },
            None => psc_ffi::CredentialLookup::Missing,
        }
    }

    fn save_github_credential(
        &self,
        connection: String,
        credential: psc_ffi::GitHubCredential,
    ) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        state.credentials.insert(connection, credential);
        true
    }

    fn delete_github_credential(&self, connection: String) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        state.attempted_deletes.push(connection.clone());
        if state.refuse_delete {
            return false;
        }
        state.credentials.remove(&connection);
        true
    }

    fn is_offline(&self) -> bool {
        self.0.lock().map_or(true, |state| state.offline)
    }
}

fn bound_to_github(fixture: &Fixture) -> TestResult<StateStore> {
    let scope = Scope {
        workspace_id: WORKSPACE,
        app_id: "sample",
    };
    let mut state = StateStore::open(&fixture.state(), scope, DEVICE)?;
    state.try_sync()?.bind_route("github")?;
    Ok(state)
}

/// A host store holding one credential that it refuses to delete.
fn refusing_store(key: &str) -> TestResult<Arc<Mutex<SecureState>>> {
    let secure = Arc::new(Mutex::new(SecureState::default()));
    {
        let mut host = locked(&secure)?;
        host.credentials.insert(
            key.into(),
            psc_ffi::GitHubCredential {
                access_token: "synthetic-stored".into(),
                refresh_token: None,
                expires_at: None,
            },
        );
        host.refuse_delete = true;
    }
    Ok(secure)
}

#[tokio::test]
async fn github_reuses_scoped_credentials_and_preserves_binding_if_deletion_fails()
-> Result<(), Box<dyn std::error::Error>> {
    let fixture = Fixture::new()?;
    let mut state = bound_to_github(&fixture)?;
    let key = format!("psc/sample/{DEVICE}/github");
    let secure = refusing_store(&key)?;
    let psc = Psc::new(
        fixture.config(),
        Some(Box::new(SecureStore(secure.clone()))),
        None,
    )?;
    let route = || Route::GitHub {
        owner: "test-owner".into(),
        repository: "sandbox".into(),
        branch: None,
    };
    assert_eq!(
        psc.clone().begin_connect(route()).await?,
        ConnectStep::Ready
    );
    assert_eq!(
        psc.clone().complete_connect(fixture.response()).await,
        Err(PscError::InvalidConfig {
            field: "connection_response".into()
        })
    );

    assert_eq!(psc.disconnect(true), Err(PscError::CredentialStorage));
    assert_eq!(state.snapshot()?.route.as_deref(), Some("github"));
    {
        let mut host = locked(&secure)?;
        assert!(host.credentials.contains_key(&key));
        assert_eq!(host.attempted_deletes.as_slice(), [key.as_str()]);
        host.offline = true;
        host.refuse_delete = false;
    }
    assert_eq!(
        psc.clone().begin_connect(route()).await,
        Err(PscError::Offline)
    );
    psc.disconnect(true)?;
    assert!(state.snapshot()?.route.is_none());
    assert!(locked(&secure)?.credentials.is_empty());
    Ok(())
}

#[derive(Default)]
struct LeaseState {
    held: bool,
    refused: bool,
    requests: usize,
    releases: usize,
}

struct TestCoordinator(Arc<Mutex<LeaseState>>);

impl psc_ffi::FileCoordinator for TestCoordinator {
    fn acquire(&self, directories: Vec<String>) -> Option<String> {
        let mut state = self.0.lock().ok()?;
        state.requests += 1;
        assert!(!directories.is_empty());
        assert!(directories.windows(2).all(|pair| pair[0] < pair[1]));
        if state.refused || state.held {
            return None;
        }
        state.held = true;
        Some("test-lease".into())
    }

    fn release(&self, lease: String) {
        assert_eq!(lease, "test-lease");
        if let Ok(mut state) = self.0.lock() {
            assert!(state.held);
            state.held = false;
            state.releases += 1;
        }
    }

    fn remove_app_files(&self, lease: String, directory: String) -> bool {
        assert_eq!(lease, "test-lease");
        // The fixture host owns these generated files and deletes only the test note.
        fs::remove_file(Path::new(&directory).join("notes/test.md")).is_ok()
    }
}

fn coordinated(fixture: &Fixture, lease: &Arc<Mutex<LeaseState>>) -> Result<Arc<Psc>, PscError> {
    Psc::new(
        fixture.config(),
        None,
        Some(Box::new(TestCoordinator(lease.clone()))),
    )
}

/// Connects to the workspace folder that `shared` owns.
async fn join(client: &Arc<Psc>, shared: &Fixture) -> Result<WorkspaceInfo, PscError> {
    client.clone().begin_connect(Route::Folder).await?;
    client.clone().complete_connect(shared.response()).await
}

#[tokio::test]
async fn initializes_and_syncs_two_folder_devices_through_coordinated_public_api()
-> Result<(), Box<dyn std::error::Error>> {
    let first = Fixture::new()?;
    let second = Fixture::new()?;
    let empty = first._scratch.path().join("empty workspace");
    fs::create_dir(&empty)?;
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let psc = coordinated(&first, &lease)?;
    let other = coordinated(&second, &lease)?;
    let observed = Arc::new(Mutex::new(Vec::new()));
    let _subscription = psc.subscribe(Box::new(Listener {
        psc: Arc::downgrade(&psc),
        observed: observed.clone(),
    }))?;

    initialize_and_join(&psc, &other, &empty).await?;
    fs::create_dir(first.local.join("notes"))?;
    fs::write(first.local.join("notes/test.md"), b"first device edit")?;
    let upload = psc.clone().sync_now(None, None).await?;
    assert_eq!(upload.error, None);
    assert_eq!(upload.uploaded, 1);
    let download = other.clone().sync_now(None, None).await?;
    assert_eq!(download.error, None);
    assert_eq!(download.downloaded, 1);
    assert_eq!(
        fs::read(second.local.join("notes/test.md"))?,
        b"first device edit"
    );
    assert_eq!(psc.status()?.last_report.as_ref(), Some(&upload));

    {
        let mut access = locked(&lease)?;
        assert!(!access.held);
        assert_eq!(access.releases, 3);
        assert_eq!(access.requests, 3);
        access.refused = true;
    }
    assert_stopped_syncs(&psc).await?;
    assert_eq!(
        fs::read(empty.join("Sample/notes/test.md"))?,
        b"first device edit"
    );
    assert!(!psc.status()?.syncing);
    locked(&lease)?.refused = false;
    psc.disconnect(false)?;
    assert!(!first.local.join("notes/test.md").exists());
    assert_eq!(
        fs::read(empty.join("Sample/notes/test.md"))?,
        b"first device edit"
    );
    assert!(!psc.status()?.connected);
    assert_sync_events(&observed, 4)
}

/// One device creates the empty workspace and the other joins it.
async fn initialize_and_join(psc: &Arc<Psc>, other: &Arc<Psc>, empty: &Path) -> TestResult {
    let path = empty.to_string_lossy().into_owned();
    psc.clone().begin_connect(Route::Folder).await?;
    let workspace = psc
        .clone()
        .open_or_create_workspace(Some(ConnectResponse::InitializeFolder {
            path: path.clone(),
        }))
        .await?;
    assert!(empty.join("PSC/workspace.json").is_file());
    assert_eq!(psc.clone().open_or_create_workspace(None).await?, workspace);
    other.clone().begin_connect(Route::Folder).await?;
    let joined = other
        .clone()
        .complete_connect(ConnectResponse::Folder { path })
        .await?;
    assert_eq!(joined.workspace_id, workspace.workspace_id);
    Ok(())
}

/// Cancelled, out-of-time and uncoordinated syncs each report why they stopped.
async fn assert_stopped_syncs(psc: &Arc<Psc>) -> TestResult {
    let cancellation = psc_ffi::SyncCancellation::new();
    cancellation.cancel();
    assert_eq!(
        psc.clone().sync_now(None, Some(cancellation)).await?.error,
        Some(PscError::Cancelled)
    );
    assert_eq!(
        psc.clone().sync_now(Some(0), None).await?.error,
        Some(PscError::Cancelled)
    );
    assert_eq!(
        psc.clone().sync_now(None, None).await?.error,
        Some(PscError::GuardUnavailable)
    );
    Ok(())
}

fn assert_sync_events(observed: &Mutex<Vec<(StatusEvent, bool)>>, expected: usize) -> TestResult {
    let events = locked(observed)?;
    for wanted in [StatusEvent::SyncStarted, StatusEvent::SyncFinished] {
        let count = events.iter().filter(|(event, _)| *event == wanted).count();
        assert_eq!(count, expected);
    }
    Ok(())
}

#[tokio::test]
async fn two_offline_editors_converge_with_notes_images_and_layout()
-> Result<(), Box<dyn std::error::Error>> {
    let desktop = Fixture::new()?;
    let phone = Fixture::new()?;
    let coordinator = Arc::new(Mutex::new(LeaseState::default()));
    let desktop_psc = coordinated(&desktop, &coordinator)?;
    let phone_psc = coordinated(&phone, &coordinator)?;
    let desktop_workspace = join(&desktop_psc, &desktop).await?;
    let phone_workspace = join(&phone_psc, &desktop).await?;
    assert_eq!(desktop_workspace.workspace_id, phone_workspace.workspace_id);

    let note = "notes/field-notes.md";
    let layout = "boards/layout.json";
    let image = "assets/swatch.png";
    let linked_image = "![Color swatch](../assets/swatch.png)";
    let original = format!("---\nid: field-notes\n---\n# Field notes\n\n{linked_image}\n");
    let desktop_edit = format!("{original}\nMade an observation on desktop.\n");
    let phone_edit = format!("{original}\nAdded an idea on the phone.\n");
    let original_layout = br#"{"field-notes":{"x":40,"y":80}}"#;
    let moved_layout = br#"{"field-notes":{"x":120,"y":240}}"#;
    let png = include_bytes!("fixtures/commonplace-swatch.png");

    for directory in ["notes", "boards", "assets"] {
        fs::create_dir(desktop.local.join(directory))?;
    }
    fs::write(desktop.local.join(note), original.as_bytes())?;
    fs::write(desktop.local.join(layout), original_layout)?;
    fs::write(desktop.local.join(image), png)?;
    let initial_upload = desktop_psc.clone().sync_now(None, None).await?;
    assert_eq!(initial_upload.error, None);
    assert_eq!(initial_upload.uploaded, 3);
    let initial_download = phone_psc.clone().sync_now(None, None).await?;
    assert_eq!(initial_download.error, None);
    assert_eq!(initial_download.downloaded, 3);
    assert_eq!(fs::read(phone.local.join(note))?, original.as_bytes());
    assert_eq!(fs::read(phone.local.join(layout))?, original_layout);
    assert_eq!(fs::read(phone.local.join(image))?, png);

    // Complete both devices' edits before either device reconnects to the workspace.
    fs::write(desktop.local.join(note), desktop_edit.as_bytes())?;
    fs::write(phone.local.join(note), phone_edit.as_bytes())?;
    fs::write(phone.local.join(layout), moved_layout)?;
    let phone_note = "notes/phone-only.md";
    let phone_only = b"---\nid: phone-only\n---\n# New note from the phone\n";
    fs::write(phone.local.join(phone_note), phone_only)?;

    assert_eq!(desktop_psc.clone().sync_now(None, None).await?.error, None);
    let conflict = phone_psc.clone().sync_now(None, None).await?;
    assert_eq!(conflict.error, None);
    assert_eq!(conflict.conflicts.len(), 1);
    assert_eq!(conflict.conflicts[0].path, note);
    let retained = &conflict.conflicts[0].copy_path;
    assert_ne!(retained, note);
    assert_eq!(desktop_psc.clone().sync_now(None, None).await?.error, None);

    let remote_content = desktop.root.join("Sample");
    for content in [&desktop.local, &phone.local, &remote_content] {
        assert_eq!(fs::read(content.join(note))?, desktop_edit.as_bytes());
        assert_eq!(fs::read(content.join(retained))?, phone_edit.as_bytes());
        assert_eq!(fs::read(content.join(phone_note))?, phone_only);
        assert_eq!(fs::read(content.join(layout))?, moved_layout);
        assert_eq!(fs::read(content.join(image))?, png);
        assert_eq!(fs::read_dir(content.join("notes"))?.count(), 3);
    }

    assert_nothing_left_to_do([desktop_psc, phone_psc]).await
}

async fn assert_nothing_left_to_do(clients: [Arc<Psc>; 2]) -> TestResult {
    for client in clients {
        let repeat = client.sync_now(None, None).await?;
        assert_eq!(repeat.error, None);
        assert_eq!(
            (
                repeat.uploaded,
                repeat.downloaded,
                repeat.deleted,
                repeat.renamed
            ),
            (0, 0, 0, 0)
        );
    }
    Ok(())
}

const CRASH_WORKSPACE: &str = "PSC_TEST_CRASH_WORKSPACE";
const CRASH_PHASE: &str = "PSC_TEST_CRASH_PHASE";

struct PausingCoordinator {
    phase: String,
    root: PathBuf,
}

impl PausingCoordinator {
    fn pause(&self) {
        if self.mark_ready() {
            loop {
                std::thread::park();
            }
        }
    }

    fn mark_ready(&self) -> bool {
        if let Err(error) = fs::write(self.root.join("ready"), b"ready") {
            eprintln!("Could not write the crash rendezvous marker: {error}");
            return false;
        }
        true
    }
}

impl psc_ffi::FileCoordinator for PausingCoordinator {
    fn acquire(&self, _directories: Vec<String>) -> Option<String> {
        match self.phase.as_str() {
            "acquire" => self.pause(),
            "timed" => {
                if !self.mark_ready() {
                    return None;
                }
                let resume = self.root.join("resume");
                while !resume.is_file() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            _ => {}
        }
        Some("subprocess-lease".into())
    }

    fn release(&self, _lease: String) {
        if matches!(self.phase.as_str(), "release" | "timed") {
            self.pause();
        }
    }

    fn remove_app_files(&self, _lease: String, _directory: String) -> bool {
        false
    }
}

#[tokio::test]
async fn folder_crash_child() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = std::env::var_os(CRASH_WORKSPACE).map(PathBuf::from) else {
        return Ok(());
    };
    let psc = Psc::new(
        Fixture::config_for(&path.join("content"), &path.join("state")),
        None,
        Some(Box::new(PausingCoordinator {
            phase: std::env::var(CRASH_PHASE)?,
            root: path.clone(),
        })),
    )?;
    psc.clone().begin_connect(Route::Folder).await?;
    psc.clone()
        .complete_connect(ConnectResponse::Folder {
            path: path.join("workspace").to_string_lossy().into_owned(),
        })
        .await?;
    psc.sync_now(None, None).await?;
    Err(std::io::Error::other("crash child finished without pausing").into())
}

fn kill_folder_child(
    fixture: &Fixture,
    phase: &str,
    delay: Option<std::time::Duration>,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let root = fixture._scratch.path();
    let ready = root.join("ready");
    let resume = root.join("resume");
    for marker in [&ready, &resume] {
        if marker.is_file() {
            fs::remove_file(marker)?;
        }
    }
    let mut child = Command::new(std::env::current_exe()?)
        .args(["--exact", "folder_crash_child"])
        .env(CRASH_WORKSPACE, root)
        .env(CRASH_PHASE, phase)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    let rendezvous = (|| -> std::io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !ready.is_file() {
            if Instant::now() >= deadline || child.try_wait()?.is_some() {
                return Err(std::io::Error::other(format!(
                    "child never reached {phase}"
                )));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(delay) = delay {
            fs::write(resume, b"resume")?;
            std::thread::sleep(delay);
        }
        Ok(())
    })();
    let killed = child.kill();
    let status = child.wait()?;
    rendezvous?;
    killed?;
    assert!(!status.success(), "{phase}");
    Ok(())
}

#[tokio::test]
async fn killed_folder_host_reopens_and_converges() -> Result<(), Box<dyn std::error::Error>> {
    let old = b"original text";
    let next = b"edit on the device before its process is killed";
    for phase in ["acquire", "release"] {
        let fixture = Fixture::new()?;
        let content = fixture.local.join("test.md");
        let published = fixture.root.join("Sample/test.md");
        fs::write(&content, old)?;
        let open = || {
            Psc::new(
                fixture.config(),
                None,
                Some(Box::new(TestCoordinator(Arc::default()))),
            )
        };
        let seed = open()?;
        seed.clone().begin_connect(Route::Folder).await?;
        seed.clone().complete_connect(fixture.response()).await?;
        assert_eq!(seed.sync_now(None, None).await?.error, None);
        assert_eq!(fs::read(&published)?, old);
        fs::write(&content, next)?;

        kill_folder_child(&fixture, phase, None)?;
        assert_eq!(fs::read(&content)?, next, "{phase}");
        let before_retry = if phase == "release" {
            next.as_slice()
        } else {
            old.as_slice()
        };
        assert_eq!(fs::read(&published)?, before_retry, "{phase}");

        let reopened = open()?;
        reopened.clone().begin_connect(Route::Folder).await?;
        reopened
            .clone()
            .complete_connect(fixture.response())
            .await?;
        let retry = reopened.clone().sync_now(None, None).await?;
        assert_eq!(retry.error, None, "{phase}");
        assert_eq!(retry.uploaded, u64::from(phase == "acquire"), "{phase}");
        assert_eq!(fs::read(&published)?, next, "{phase}");
        assert_eq!(
            fs::read_dir(fixture.root.join("Sample"))?.count(),
            1,
            "{phase}"
        );
        let settled = reopened.sync_now(None, None).await?;
        assert_eq!(settled.error, None, "{phase}");
        assert_eq!(
            (settled.uploaded, settled.downloaded, settled.deleted),
            (0, 0, 0),
            "{phase}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn folder_soak_reconciles_many_images_and_sparse_edits()
-> Result<(), Box<dyn std::error::Error>> {
    const IMAGES: usize = 384;
    const NOTES: usize = 128;
    const ROUNDS: usize = 4;
    const UPDATED: usize = 8;
    let source = Fixture::new()?;
    let receiver = Fixture::new()?;
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let writer = coordinated(&source, &lease)?;
    let reader = coordinated(&receiver, &lease)?;
    for client in [&writer, &reader] {
        join(client, &source).await?;
    }

    fs::create_dir(source.local.join("images"))?;
    fs::create_dir(source.local.join("notes"))?;
    let png = include_bytes!("fixtures/commonplace-swatch.png");
    for i in 0..IMAGES {
        fs::write(source.local.join(format!("images/{i:04}.png")), png)?;
    }
    for i in 0..NOTES {
        fs::write(
            source.local.join(format!("notes/{i:04}.md")),
            format!("# Note {i}\n"),
        )?;
    }

    for round in 0..=ROUNDS {
        if round > 0 {
            for i in 0..UPDATED {
                fs::write(
                    source.local.join(format!("notes/{i:04}.md")),
                    format!("# Note {i}\nEdit sequence {round}\n"),
                )?;
            }
        }
        let changes = if round == 0 { IMAGES + NOTES } else { UPDATED };
        let uploaded = writer.clone().sync_now(None, None).await?;
        let downloaded = reader.clone().sync_now(None, None).await?;
        for report in [&uploaded, &downloaded] {
            assert_eq!(report.error, None, "round {round}");
            assert_eq!(report.deleted, 0, "round {round}");
            assert!(report.conflicts.is_empty(), "round {round}");
            assert!(report.unavailable_files.is_empty(), "round {round}");
        }
        assert_eq!(uploaded.uploaded, changes as u64, "round {round}");
        assert_eq!(downloaded.downloaded, changes as u64, "round {round}");
    }

    for (directory, count) in [("images", IMAGES), ("notes", NOTES)] {
        assert_same_directory(&source, &receiver, directory, count)?;
    }
    for client in [writer, reader] {
        let settled = client.sync_now(None, None).await?;
        assert_eq!(settled.error, None);
        assert_eq!(
            (settled.uploaded, settled.downloaded, settled.deleted),
            (0, 0, 0)
        );
    }
    Ok(())
}

fn assert_same_directory(
    source: &Fixture,
    receiver: &Fixture,
    directory: &str,
    count: usize,
) -> TestResult {
    let published = source.root.join("Sample");
    assert_eq!(fs::read_dir(receiver.local.join(directory))?.count(), count);
    assert_eq!(fs::read_dir(published.join(directory))?.count(), count);
    for entry in fs::read_dir(source.local.join(directory))? {
        let entry = entry?;
        let relative = Path::new(directory).join(entry.file_name());
        let expected = fs::read(entry.path())?;
        assert_eq!(
            fs::read(receiver.local.join(&relative))?,
            expected,
            "{}",
            relative.display()
        );
        assert_eq!(
            fs::read(published.join(&relative))?,
            expected,
            "{}",
            relative.display()
        );
    }
    Ok(())
}

fn setting(name: &str, default: u64) -> TestResult<u64> {
    match std::env::var(name) {
        Ok(value) => Ok(value.parse::<u64>()?),
        Err(std::env::VarError::NotPresent) => Ok(default),
        Err(error) => Err(error.into()),
    }
}

fn title(note: usize) -> String {
    format!("note-{note:02}.md")
}

fn contents(note: usize, round: usize) -> String {
    format!("# Note {note}\nEdit {round}\n")
}

/// Counts the notes that reached this round; each must be wholly old or new.
fn published_updates(
    published: &Path,
    notes: usize,
    round: usize,
    context: &str,
) -> TestResult<usize> {
    let mut updated = 0;
    for note in 0..notes {
        let actual = fs::read(published.join(title(note)))?;
        let next = contents(note, round);
        let old = contents(note, round - 1);
        assert!(
            actual == next.as_bytes() || actual == old.as_bytes(),
            "{context}, note {note} was torn or overwritten"
        );
        updated += usize::from(actual == next.as_bytes());
    }
    Ok(updated)
}

fn assert_round_files(root: &Path, notes: usize, round: usize, seed: u64) -> TestResult {
    assert_eq!(
        fs::read_dir(root)?.count(),
        notes,
        "seed {seed}, round {round}"
    );
    for note in 0..notes {
        assert_eq!(
            fs::read(root.join(title(note)))?,
            contents(note, round).as_bytes(),
            "seed {seed}, round {round}, note {note}"
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "opt-in timed process-kill stress test"]
async fn folder_soak_recovers_from_timed_process_kills() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    let seed = setting("PSC_CRASH_SEED", 24)?;
    let notes = usize::try_from(setting("PSC_CRASH_NOTES", 32)?)?;
    let rounds = usize::try_from(setting("PSC_CRASH_ROUNDS", 24)?)?;
    assert!(notes > 0, "PSC_CRASH_NOTES must be positive");
    let mut random = seed;
    let source = Fixture::new()?;
    let receiver = Fixture::new()?;
    let coordinator = Arc::new(Mutex::new(LeaseState::default()));
    let reader = coordinated(&receiver, &coordinator)?;
    join(&reader, &source).await?;
    let published = source.root.join("Sample");
    let mut outcomes = [0; 3];

    for round in 0..=rounds {
        for note in 0..notes {
            fs::write(source.local.join(title(note)), contents(note, round))?;
        }
        if round > 0 {
            // Use a seeded LCG for a repeatable delay schedule across subprocess runs.
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let delay_ms = (random >> 32) % 60;
            let context = format!("seed {seed}, round {round}, delay {delay_ms} ms");
            kill_folder_child(&source, "timed", Some(Duration::from_millis(delay_ms)))
                .map_err(|error| std::io::Error::other(format!("{context}: {error}")))?;
            let updated = published_updates(&published, notes, round, &context)?;
            outcomes[match updated {
                0 => 0,
                count if count == notes => 2,
                _ => 1,
            }] += 1;
            eprintln!("{context}: {updated}/{notes} updates published before recovery");
        }

        let recovered = coordinated(&source, &coordinator)?;
        join(&recovered, &source).await?;
        for client in [&recovered, &reader] {
            let report = client.clone().sync_now(None, None).await?;
            assert_eq!(report.error, None, "seed {seed}, round {round}");
            assert!(report.conflicts.is_empty(), "seed {seed}, round {round}");
        }
        for root in [&source.local, &receiver.local, &published] {
            assert_round_files(root, notes, round, seed)?;
        }
        let settled = recovered.sync_now(None, None).await?;
        assert_eq!(settled.error, None, "seed {seed}, round {round}");
        assert_eq!(
            (settled.uploaded, settled.downloaded, settled.deleted),
            (0, 0, 0)
        );
    }
    eprintln!(
        "Seed {seed}: {} killed before publishing, {} after partial publishing, {} after all updates appeared",
        outcomes[0], outcomes[1], outcomes[2]
    );
    Ok(())
}

/// Pseudo-random bytes so hashing and copying see incompressible data.
fn incompressible(length: usize) -> Vec<u8> {
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    (0..length)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        })
        .collect()
}

async fn timed(
    client: &Arc<Psc>,
    label: &str,
    rows: &mut Vec<String>,
) -> Result<SyncReport, PscError> {
    let started = std::time::Instant::now();
    let report = client.clone().sync_now(None, None).await?;
    rows.push(format!(
        "{label}: {:.0} ms ({} up, {} down)",
        started.elapsed().as_secs_f64() * 1000.0,
        report.uploaded,
        report.downloaded
    ));
    Ok(report)
}

#[tokio::test]
#[ignore = "opt-in folder sync timing report"]
async fn folder_sync_timing_report() -> Result<(), Box<dyn std::error::Error>> {
    const NOTES: usize = 512;
    const LARGE_MIB: usize = 20;
    let source = Fixture::new()?;
    let receiver = Fixture::new()?;
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let writer = coordinated(&source, &lease)?;
    let reader = coordinated(&receiver, &lease)?;
    for client in [&writer, &reader] {
        join(client, &source).await?;
    }
    let large = incompressible(LARGE_MIB * 1024 * 1024);
    fs::create_dir(source.local.join("notes"))?;
    for i in 0..NOTES {
        fs::write(
            source.local.join(format!("notes/{i:04}.md")),
            format!("# Note {i}\n{}\n", "text ".repeat(100)),
        )?;
    }
    let mut rows = Vec::new();
    timed(&writer, "512 notes, first upload", &mut rows).await?;
    timed(&reader, "512 notes, first download", &mut rows).await?;
    timed(&writer, "512 notes, nothing changed", &mut rows).await?;

    fs::write(source.local.join("notes/0000.md"), "# Note 0\nedited\n")?;
    timed(&writer, "one note edited, upload", &mut rows).await?;
    timed(&reader, "one note edited, download", &mut rows).await?;

    fs::write(source.local.join("large.png"), &large)?;
    let up = timed(&writer, "20 MiB image, upload", &mut rows).await?;
    let down = timed(&reader, "20 MiB image, download", &mut rows).await?;

    assert_eq!(fs::read(receiver.local.join("large.png"))?, large);
    for report in [&up, &down] {
        assert_eq!(report.error, None);
    }
    for row in rows {
        println!("{row}");
    }
    Ok(())
}

/// Two folder devices that both hold `files`, ready for one of them to delete some.
async fn synced_pair(
    first: &Fixture,
    second: &Fixture,
    lease: &Arc<Mutex<LeaseState>>,
    files: &[(&str, &[u8])],
) -> TestResult<(Arc<Psc>, Arc<Psc>)> {
    let psc = coordinated(first, lease)?;
    let other = coordinated(second, lease)?;
    let empty = first.root.with_file_name("empty workspace");
    fs::create_dir(&empty)?;
    initialize_and_join(&psc, &other, &empty).await?;
    fs::create_dir(first.local.join("notes"))?;
    for (path, bytes) in files {
        fs::write(first.local.join(path), bytes)?;
    }
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    Ok((psc, other))
}

/// Text from the caller is looked up, never used as a path.
fn assert_hostile_ids_find_nothing(second: &Fixture, other: &Psc) -> TestResult {
    let outside = second.data.join("outside");
    fs::write(&outside, b"not a removed note")?;
    for hostile in ["../../outside", "/etc/hosts", "..", "", "sample.sqlite"] {
        assert_eq!(other.read_removed_note(hostile.into())?, None);
        other.forget_removed_note(hostile.into())?;
    }
    assert!(outside.exists() && second.data.join("sample.sqlite").exists());
    Ok(())
}

/// A restored note is a new note to the next sync: it goes back to every device.
async fn assert_restore_syncs_back(
    (first, psc): (&Fixture, &Arc<Psc>),
    (second, other): (&Fixture, &Arc<Psc>),
) -> TestResult {
    fs::write(second.local.join("notes/gone.md"), b"words to keep")?;
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    for device in [&first, &second] {
        assert_eq!(
            fs::read(device.local.join("notes/gone.md"))?,
            b"words to keep"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_note_another_device_deleted_can_be_listed_read_and_forgotten() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let kept: &[u8] = b"a note that stays";
    let (psc, other) = synced_pair(
        &first,
        &second,
        &lease,
        &[
            ("notes/gone.md", b"words to keep"),
            ("notes/a.md", kept),
            ("notes/b.md", b"two"),
            ("notes/c.md", b"three"),
            ("notes/d.md", b"four"),
        ],
    )
    .await?;
    assert_eq!(other.list_removed_notes()?, []);

    fs::remove_file(first.local.join("notes/gone.md"))?;
    psc.clone().sync_now(None, None).await?;
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    assert!(!second.local.join("notes/gone.md").exists());

    let listed = other.list_removed_notes()?;
    let [note] = listed.as_slice() else {
        return Err(format!("expected one removed note, got {}", listed.len()).into());
    };
    assert_eq!(note.path, "notes/gone.md");
    assert!(!note.device_id.is_empty() && !note.removed_at.is_empty());
    assert_eq!(
        other.read_removed_note(note.id.clone())?.as_deref(),
        Some(b"words to keep".as_slice())
    );
    // The device that deleted it did not have it removed by a sync.
    assert_eq!(psc.list_removed_notes()?, []);

    assert_hostile_ids_find_nothing(&second, &other)?;

    // Putting the same bytes back takes it off the list; removing them again brings it back.
    fs::write(second.local.join("notes/gone.md"), b"words to keep")?;
    assert_eq!(other.list_removed_notes()?, []);
    assert_eq!(other.read_removed_note(note.id.clone())?, None);
    fs::remove_file(second.local.join("notes/gone.md"))?;
    assert_eq!(other.list_removed_notes()?, listed);

    assert_restore_syncs_back((&first, &psc), (&second, &other)).await?;
    // Deleted again, it is listed once for each time a sync removed it.
    fs::remove_file(first.local.join("notes/gone.md"))?;
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    let listed = other.list_removed_notes()?;
    let [note, earlier] = listed.as_slice() else {
        return Err(format!("expected two entries, got {}", listed.len()).into());
    };

    // The list survives disconnecting, and forgetting is final.
    other.disconnect(true)?;
    assert_eq!(other.list_removed_notes()?, listed);
    other.forget_removed_note(note.id.clone())?;
    assert_eq!(other.list_removed_notes()?, std::slice::from_ref(earlier));
    other.forget_removed_note(earlier.id.clone())?;
    assert_eq!(other.list_removed_notes()?, []);
    assert_eq!(other.read_removed_note(note.id.clone())?, None);
    let recovery = second.data.join("local-recovery/sample");
    assert_eq!(fs::read_dir(recovery.join("removed"))?.count(), 0);
    assert_eq!(fs::read_dir(recovery.join("removed-records"))?.count(), 0);
    Ok(())
}

#[tokio::test]
async fn the_removed_list_never_offers_a_note_it_cannot_give_back() -> TestResult {
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let (psc, other) = synced_pair(
        &first,
        &second,
        &lease,
        &[
            ("notes/x.md", b"first"),
            ("notes/y.md", b"second"),
            ("notes/a.md", b"a"),
            ("notes/b.md", b"b"),
            ("notes/c.md", b"c"),
            ("notes/d.md", b"d"),
            ("notes/e.md", b"e"),
            ("notes/f.md", b"f"),
        ],
    )
    .await?;
    fs::remove_file(first.local.join("notes/x.md"))?;
    fs::remove_file(first.local.join("notes/y.md"))?;
    psc.clone().sync_now(None, None).await?;
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    let listed = other.list_removed_notes()?;
    assert_eq!(listed.len(), 2);

    // Bytes lost from the private folder: the entry is hidden, the other stays.
    let recovery = second.data.join("local-recovery/sample");
    let x = listed
        .iter()
        .find(|note| note.path == "notes/x.md")
        .ok_or("x is not listed")?;
    fs::remove_file(recovery.join("removed").join(&x.id))?;
    let listed = other.list_removed_notes()?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, "notes/y.md");

    // A damaged record is skipped.
    fs::write(recovery.join("removed-records").join(&listed[0].id), b"{")?;
    assert_eq!(other.list_removed_notes()?, []);

    // A store that cannot be read is an error, not an empty list.
    fs::remove_dir_all(recovery.join("removed-records"))?;
    fs::write(recovery.join("removed-records"), b"not a folder")?;
    assert!(other.list_removed_notes().is_err());
    Ok(())
}

#[tokio::test]
async fn a_note_stays_until_it_is_listed_and_a_half_removed_one_cannot_be_forgotten() -> TestResult
{
    let (first, second) = (Fixture::new()?, Fixture::new()?);
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let (psc, other) = synced_pair(
        &first,
        &second,
        &lease,
        &[
            ("notes/x.md", b"words"),
            ("notes/a.md", b"a"),
            ("notes/b.md", b"b"),
            ("notes/c.md", b"c"),
            ("notes/d.md", b"d"),
        ],
    )
    .await?;
    fs::remove_file(first.local.join("notes/x.md"))?;
    assert_eq!(psc.clone().sync_now(None, None).await?.error, None);

    // The list cannot be written, so the sync must not take the note away.
    let recovery = second.data.join("local-recovery/sample");
    fs::create_dir_all(&recovery)?;
    fs::write(recovery.join("removed-records"), b"not a folder")?;
    let report = other.clone().sync_now(None, None).await;
    assert!(report.map_or(true, |report| report.error.is_some()));
    assert_eq!(fs::read(second.local.join("notes/x.md"))?, b"words");

    fs::remove_file(recovery.join("removed-records"))?;
    assert_eq!(other.clone().sync_now(None, None).await?.error, None);
    let listed = other.list_removed_notes()?;
    assert_eq!(listed.len(), 1);

    // A removal a sync still has to finish needs these bytes.
    {
        let mut state = StateStore::open_existing(&second.state())?;
        state.try_sync()?.record_pending(
            "unfinished",
            &PendingFileOperation::Deletion {
                path: "notes/x.md".into(),
                expected_revision: "1".into(),
                content_hash: "1".into(),
                // The key PSC derives for this removal, which its id is a hash of.
                staging_path: psc_core::sync::content_hash(
                    format!(
                        "local\0notes/x.md\0{}\0{}\0{}",
                        psc_core::sync::content_hash(b"words"),
                        listed[0].device_id,
                        listed[0].removed_at
                    )
                    .as_bytes(),
                ),
                deleted_at: CREATED.into(),
                publish_tombstone: false,
                stage: DeletionStage::Planned,
            },
        )?;
    }
    assert!(matches!(
        other.forget_removed_note(listed[0].id.clone()),
        Err(PscError::SyncInProgress)
    ));
    assert_eq!(other.list_removed_notes()?, listed);
    Ok(())
}
