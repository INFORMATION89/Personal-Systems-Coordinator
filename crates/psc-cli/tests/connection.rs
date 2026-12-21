//! Exercise the route commands with synthetic workspace and device state.

#![cfg(any(target_os = "macos", target_os = "linux"))]
#![forbid(unsafe_code)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use psc_state::{BaseEntry, NewConflictCopy, PathChange, Progress, Scope, StateStore};
use serde_json::json;

const WORKSPACE: &str = "fe87ff00-db14-4aa8-b732-7d1a930736fe";
const OTHER_WORKSPACE: &str = "98b2449d-f408-4fb7-b6a3-084fa8ec3914";
const DEVICE: &str = "b0a720df-e7a2-4fb2-b500-db3a96cf2a6c";
const APP: &str = "sample";
const MARKER: &str = "PSC/workspace.json";

fn cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_psc-cli"));
    command.env_remove("PSC_GITHUB_CLIENT_ID");
    command
}

fn connect(state: &Path, route: &str) -> Command {
    let mut command = cli();
    command
        .arg("connect")
        .arg(state)
        .args([APP, "Sample", DEVICE, route]);
    command
}

fn disconnect(path: &Path) -> std::io::Result<Output> {
    cli().arg("disconnect").arg(path).output()
}

fn workspace(root: &Path, id: &str) -> std::io::Result<()> {
    fs::create_dir_all(root.join("PSC"))?;
    fs::create_dir_all(root.join("Sample"))?;
    fs::write(root.join("Sample/note.md"), b"owned by the user")?;
    fs::write(
        root.join(MARKER),
        json!({
            "format": 1, "min_reader_format": 1, "workspace_id": id,
            "created_at": "2026-01-01T12:00:00Z", "created_by_app": APP
        })
        .to_string(),
    )
}

fn open(path: &Path) -> Result<StateStore, psc_state::StateError> {
    StateStore::open(
        path,
        Scope {
            app_id: APP,
            workspace_id: WORKSPACE,
        },
        DEVICE,
    )
}

#[test]
fn connect_and_disconnect_keep_files_and_clear_only_sync_progress()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("selected folder");
    let state = scratch.path().join("device state.sqlite");
    workspace(&root, WORKSPACE)?;
    let original_marker = fs::read(root.join(MARKER))?;
    let original_note = fs::read(root.join("Sample/note.md"))?;
    let result = connect(&state, "folder").arg(&root).output()?;
    assert!(result.status.success(), "{:?}", result.stderr);
    let mut store = open(&state)?;
    assert_eq!(store.snapshot()?.route.as_deref(), Some("folder"));
    store.try_sync()?.commit_progress(&Progress {
        index: vec![],
        bases: vec![PathChange::Set {
            path: "note.md".into(),
            entry: BaseEntry {
                content_hash: "synthetic-hash".into(),
                revision: "folder-revision".into(),
            },
        }],
        checkpoint: Some("folder-checkpoint".into()),
        last_sync_at: Some("2026-01-01T12:00:00Z".into()),
    })?;

    let mut github = connect(&state, "github")
        .arg("sample-owner/private-test")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    github
        .stdin
        .take()
        .ok_or_else(|| std::io::Error::other("missing pipe"))?
        .write_all(b"synthetic-token\n")?;
    let observed = github.wait_with_output()?;
    assert!(!observed.status.success());
    assert_eq!(
        observed.stderr,
        b"route_mismatch (bound: folder, requested: github)\n"
    );

    assert!(disconnect(&state)?.status.success());
    assert!(disconnect(&state)?.status.success());
    let status = store.snapshot()?;
    assert!(status.route.is_none());
    assert!(status.checkpoint.is_none());
    assert!(status.last_sync_at.is_none());
    // What the device last shared stays, so an unsent deletion is not undone on reconnecting.
    assert!(!status.bases.is_empty());
    assert_eq!(status.device_id, DEVICE);
    assert_eq!(fs::read(root.join(MARKER))?, original_marker);
    assert_eq!(fs::read(root.join("Sample/note.md"))?, original_note);
    assert!(
        connect(&state, "folder")
            .arg(&root)
            .output()?
            .status
            .success()
    );
    assert_eq!(store.snapshot()?.route.as_deref(), Some("folder"));
    Ok(())
}

#[test]
fn refuses_unknown_workspace_private_state_location_and_pending_recovery()
-> Result<(), Box<dyn std::error::Error>> {
    let scratch = tempfile::tempdir()?;
    let root = scratch.path().join("workspace");
    let other = scratch.path().join("other workspace");
    let state = scratch.path().join("device.sqlite");
    workspace(&root, WORKSPACE)?;
    workspace(&other, OTHER_WORKSPACE)?;
    let missing = scratch.path().join("missing.sqlite");
    assert!(!disconnect(&missing)?.status.success());
    assert!(!missing.exists());

    let bad_path = root.join("unsafe.sqlite");
    let output = connect(&bad_path, "folder").arg(&root).output()?;
    assert_eq!(output.stderr, b"state_inside_workspace\n");
    assert!(!bad_path.exists());
    assert!(
        connect(&state, "folder")
            .arg(&root)
            .output()?
            .status
            .success()
    );
    let output = connect(&state, "folder").arg(&other).output()?;
    assert_eq!(output.stderr, b"wrong_scope\n");

    let mut store = open(&state)?;
    let mut session = store.try_sync()?;
    let output = disconnect(&state)?;
    assert_eq!(output.stderr, b"sync_in_progress\n");
    let copy = session.stage_conflict_copy(
        &NewConflictCopy {
            path: "note.md",
            first_path: "note copy.md",
            copy_path: "note copy.md",
            suffix: 1,
            content_hash: "synthetic-hash",
            outgoing: true,
        },
        b"unsent edit",
    )?;
    drop(session);
    let before = store.snapshot()?;
    let output = disconnect(&state)?;
    assert_eq!(output.stderr, b"pending_recovery\n");
    assert_eq!(store.snapshot()?, before);
    assert_eq!(
        store.try_sync()?.staged_conflict_bytes(&copy)?,
        b"unsent edit"
    );
    Ok(())
}
