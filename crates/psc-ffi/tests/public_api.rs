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
        Config {
            app_id: "sample".into(),
            app_display_name: "Sample".into(),
            app_folder_name: "Sample".into(),
            app_format: 1,
            app_version: "1".into(),
            device_label: "Synthetic device".into(),
            local_folder: self.local.to_string_lossy().into_owned(),
            data_dir: self.data.to_string_lossy().into_owned(),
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
    let psc = Psc::new(fixture.config())?;
    assert_eq!(psc.status()?, Status::default());
    assert!(!fixture.state().exists());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let subscription = psc.subscribe(Box::new(Listener {
        psc: Arc::downgrade(&psc),
        observed: observed.clone(),
    }))?;

    assert_eq!(
        psc.begin_connect(Route::Folder)?,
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
    assert_eq!(
        psc.disconnect(false),
        Err(PscError::InvalidConfig {
            field: "keep_local_files".into()
        })
    );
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
    psc.begin_connect(Route::Folder)?;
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
    let bad_location = Psc::new(config)?;
    bad_location.begin_connect(Route::Folder)?;
    assert_eq!(
        bad_location.complete_connect(fixture.response()).await,
        Err(PscError::InvalidConfig {
            field: "data_dir".into()
        })
    );
    assert!(!Path::new(&fixture.root).join("sample.sqlite").exists());

    let psc = Psc::new(fixture.config())?;
    psc.begin_connect(Route::Folder)?;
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
