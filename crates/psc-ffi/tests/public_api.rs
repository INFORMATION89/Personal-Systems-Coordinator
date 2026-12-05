//! Verify the Rust entry points that back the generated host bindings.

#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use psc_ffi::{
    Config, ConnectResponse, ConnectStep, Psc, PscError, Route, Status, StatusEvent, StatusListener,
};
use psc_state::{NewConflictCopy, StateStore};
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
    assert_eq!(fs::read(&marker)?, original);

    let mut state = StateStore::open_existing(&fixture.state())?;
    assert!(!state.try_sync()?.deletion_batch_approved("first")?);
    psc.confirm_pending_deletions()?;
    assert!(state.try_sync()?.deletion_batch_approved("first")?);
    assert!(!state.try_sync()?.deletion_batch_approved("changed")?);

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
    assert_eq!(fs::read(&marker)?, original);
    {
        let events = observed
            .lock()
            .map_err(|_| std::io::Error::other("test listener lock"))?;
        assert_eq!(
            events.as_slice(),
            [
                (StatusEvent::Connected, true),
                (StatusEvent::Disconnected, false)
            ]
        );
    }
    drop(subscription);
    psc.clone().begin_connect(Route::Folder).await?;
    psc.clone().complete_connect(fixture.response()).await?;
    assert_eq!(
        observed
            .lock()
            .map_err(|_| std::io::Error::other("test listener lock"))?
            .len(),
        2
    );
    Ok(())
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

#[tokio::test]
async fn github_reuses_scoped_credentials_and_preserves_binding_if_deletion_fails()
-> Result<(), Box<dyn std::error::Error>> {
    use psc_state::Scope;

    let fixture = Fixture::new()?;
    let mut state = StateStore::open(
        &fixture.state(),
        Scope {
            workspace_id: WORKSPACE,
            app_id: "sample",
        },
        DEVICE,
    )?;
    state.try_sync()?.bind_route("github")?;
    let key = format!("psc/sample/{DEVICE}/github");
    let secure = Arc::new(Mutex::new(SecureState::default()));
    {
        let mut host = secure
            .lock()
            .map_err(|_| std::io::Error::other("test store lock"))?;
        host.credentials.insert(
            key.clone(),
            psc_ffi::GitHubCredential {
                access_token: "synthetic-stored".into(),
                refresh_token: None,
                expires_at: None,
            },
        );
        host.refuse_delete = true;
    }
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
        let mut host = secure
            .lock()
            .map_err(|_| std::io::Error::other("test store lock"))?;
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
    assert!(
        secure
            .lock()
            .map_err(|_| std::io::Error::other("test store lock"))?
            .credentials
            .is_empty()
    );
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

#[tokio::test]
async fn initializes_and_syncs_two_folder_devices_through_coordinated_public_api()
-> Result<(), Box<dyn std::error::Error>> {
    let first = Fixture::new()?;
    let second = Fixture::new()?;
    let empty = first._scratch.path().join("empty workspace");
    fs::create_dir(&empty)?;
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let psc = Psc::new(
        first.config(),
        None,
        Some(Box::new(TestCoordinator(lease.clone()))),
    )?;
    let other = Psc::new(
        second.config(),
        None,
        Some(Box::new(TestCoordinator(lease.clone()))),
    )?;
    let observed = Arc::new(Mutex::new(Vec::new()));
    let _subscription = psc.subscribe(Box::new(Listener {
        psc: Arc::downgrade(&psc),
        observed: observed.clone(),
    }))?;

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
        let mut access = lease
            .lock()
            .map_err(|_| std::io::Error::other("test lease lock"))?;
        assert!(!access.held);
        assert_eq!(access.releases, 3);
        assert_eq!(access.requests, 3);
        access.refused = true;
    }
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
    assert_eq!(
        fs::read(empty.join("Sample/notes/test.md"))?,
        b"first device edit"
    );
    assert!(!psc.status()?.syncing);
    lease
        .lock()
        .map_err(|_| std::io::Error::other("test lease lock"))?
        .refused = false;
    psc.disconnect(false)?;
    assert!(!first.local.join("notes/test.md").exists());
    assert_eq!(
        fs::read(empty.join("Sample/notes/test.md"))?,
        b"first device edit"
    );
    assert!(!psc.status()?.connected);
    let events = observed
        .lock()
        .map_err(|_| std::io::Error::other("test listener lock"))?;
    assert_eq!(
        events
            .iter()
            .filter(|(event, _)| *event == StatusEvent::SyncStarted)
            .count(),
        4
    );
    assert_eq!(
        events
            .iter()
            .filter(|(event, _)| *event == StatusEvent::SyncFinished)
            .count(),
        4
    );
    Ok(())
}

#[tokio::test]
async fn two_offline_editors_converge_with_notes_images_and_layout()
-> Result<(), Box<dyn std::error::Error>> {
    let desktop = Fixture::new()?;
    let phone = Fixture::new()?;
    let coordinator = Arc::new(Mutex::new(LeaseState::default()));
    let desktop_psc = Psc::new(
        desktop.config(),
        None,
        Some(Box::new(TestCoordinator(coordinator.clone()))),
    )?;
    let phone_psc = Psc::new(
        phone.config(),
        None,
        Some(Box::new(TestCoordinator(coordinator))),
    )?;
    let shared_path = desktop.root.to_string_lossy().into_owned();
    desktop_psc.clone().begin_connect(Route::Folder).await?;
    let desktop_workspace = desktop_psc
        .clone()
        .complete_connect(ConnectResponse::Folder {
            path: shared_path.clone(),
        })
        .await?;
    phone_psc.clone().begin_connect(Route::Folder).await?;
    let phone_workspace = phone_psc
        .clone()
        .complete_connect(ConnectResponse::Folder { path: shared_path })
        .await?;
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

    for client in [desktop_psc, phone_psc] {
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
    let open = |fixture: &Fixture| {
        Psc::new(
            fixture.config(),
            None,
            Some(Box::new(TestCoordinator(lease.clone()))),
        )
    };
    let writer = open(&source)?;
    let reader = open(&receiver)?;
    for client in [&writer, &reader] {
        client.clone().begin_connect(Route::Folder).await?;
        client.clone().complete_connect(source.response()).await?;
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
        assert_eq!(fs::read_dir(receiver.local.join(directory))?.count(), count);
        assert_eq!(
            fs::read_dir(source.root.join("Sample").join(directory))?.count(),
            count
        );
        for entry in fs::read_dir(source.local.join(directory))? {
            let entry = entry?;
            let relative = Path::new(directory).join(entry.file_name());
            let expected = fs::read(entry.path())?;
            assert_eq!(
                fs::read(receiver.local.join(&relative))?,
                expected,
                "{relative:?}"
            );
            assert_eq!(
                fs::read(source.root.join("Sample").join(&relative))?,
                expected,
                "{relative:?}"
            );
        }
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

#[tokio::test]
#[ignore = "opt-in timed process-kill stress test"]
async fn folder_soak_recovers_from_timed_process_kills() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Duration;

    fn setting(name: &str, default: u64) -> Result<u64, Box<dyn std::error::Error>> {
        match std::env::var(name) {
            Ok(value) => Ok(value.parse::<u64>()?),
            Err(std::env::VarError::NotPresent) => Ok(default),
            Err(error) => Err(error.into()),
        }
    }
    let seed = setting("PSC_CRASH_SEED", 24)?;
    let notes = usize::try_from(setting("PSC_CRASH_NOTES", 32)?)?;
    let rounds = usize::try_from(setting("PSC_CRASH_ROUNDS", 24)?)?;
    assert!(notes > 0, "PSC_CRASH_NOTES must be positive");
    let mut random = seed;
    let source = Fixture::new()?;
    let receiver = Fixture::new()?;
    let coordinator = Arc::new(Mutex::new(LeaseState::default()));
    let open = |fixture: &Fixture| {
        Psc::new(
            fixture.config(),
            None,
            Some(Box::new(TestCoordinator(coordinator.clone()))),
        )
    };
    let reader = open(&receiver)?;
    reader.clone().begin_connect(Route::Folder).await?;
    reader.clone().complete_connect(source.response()).await?;
    let published = source.root.join("Sample");
    let title = |note: usize| format!("note-{note:02}.md");
    let contents = |note: usize, round: usize| format!("# Note {note}\nEdit {round}\n");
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
            outcomes[match updated {
                0 => 0,
                count if count == notes => 2,
                _ => 1,
            }] += 1;
            eprintln!("{context}: {updated}/{notes} updates published before recovery");
        }

        let recovered = open(&source)?;
        recovered.clone().begin_connect(Route::Folder).await?;
        recovered
            .clone()
            .complete_connect(source.response())
            .await?;
        for client in [&recovered, &reader] {
            let report = client.clone().sync_now(None, None).await?;
            assert_eq!(report.error, None, "seed {seed}, round {round}");
            assert!(report.conflicts.is_empty(), "seed {seed}, round {round}");
        }
        for root in [&source.local, &receiver.local, &published] {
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

#[tokio::test]
#[ignore = "opt-in folder sync timing report"]
async fn folder_sync_timing_report() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::Instant;

    const NOTES: usize = 512;
    const LARGE_MIB: usize = 20;
    let source = Fixture::new()?;
    let receiver = Fixture::new()?;
    let lease = Arc::new(Mutex::new(LeaseState::default()));
    let open = |fixture: &Fixture| {
        Psc::new(
            fixture.config(),
            None,
            Some(Box::new(TestCoordinator(lease.clone()))),
        )
    };
    let writer = open(&source)?;
    let reader = open(&receiver)?;
    for client in [&writer, &reader] {
        client.clone().begin_connect(Route::Folder).await?;
        client.clone().complete_connect(source.response()).await?;
    }
    // Pseudo-random bytes so hashing and copying see incompressible data.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let large: Vec<u8> = (0..LARGE_MIB * 1024 * 1024)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u8
        })
        .collect();
    fs::create_dir(source.local.join("notes"))?;
    for i in 0..NOTES {
        fs::write(
            source.local.join(format!("notes/{i:04}.md")),
            format!("# Note {i}\n{}\n", "text ".repeat(100)),
        )?;
    }
    let mut rows = Vec::new();
    let mut measure = |label: &'static str, started: Instant, uploaded: u64, downloaded: u64| {
        rows.push(format!(
            "{label}: {:.0} ms ({uploaded} up, {downloaded} down)",
            started.elapsed().as_secs_f64() * 1000.0
        ));
    };

    let started = Instant::now();
    let up = writer.clone().sync_now(None, None).await?;
    measure(
        "512 notes, first upload",
        started,
        up.uploaded,
        up.downloaded,
    );
    let started = Instant::now();
    let down = reader.clone().sync_now(None, None).await?;
    measure(
        "512 notes, first download",
        started,
        down.uploaded,
        down.downloaded,
    );
    let started = Instant::now();
    let idle = writer.clone().sync_now(None, None).await?;
    measure(
        "512 notes, nothing changed",
        started,
        idle.uploaded,
        idle.downloaded,
    );

    fs::write(source.local.join("notes/0000.md"), "# Note 0\nedited\n")?;
    let started = Instant::now();
    let up = writer.clone().sync_now(None, None).await?;
    measure(
        "one note edited, upload",
        started,
        up.uploaded,
        up.downloaded,
    );
    let started = Instant::now();
    let down = reader.clone().sync_now(None, None).await?;
    measure(
        "one note edited, download",
        started,
        down.uploaded,
        down.downloaded,
    );

    fs::write(source.local.join("large.png"), &large)?;
    let started = Instant::now();
    let up = writer.clone().sync_now(None, None).await?;
    measure("20 MiB image, upload", started, up.uploaded, up.downloaded);
    let started = Instant::now();
    let down = reader.clone().sync_now(None, None).await?;
    measure(
        "20 MiB image, download",
        started,
        down.uploaded,
        down.downloaded,
    );

    assert_eq!(fs::read(receiver.local.join("large.png"))?, large);
    for report in [&up, &down] {
        assert_eq!(report.error, None);
    }
    for row in rows {
        println!("{row}");
    }
    Ok(())
}
