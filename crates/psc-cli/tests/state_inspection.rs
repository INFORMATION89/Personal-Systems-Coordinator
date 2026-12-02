//! Inspect a synthetic device database through the CLI.

#![cfg(any(target_os = "macos", target_os = "linux"))]
#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use psc_state::{NewConflictCopy, Progress, Scope, StateStore};
use serde_json::{Value, json};

fn command(name: &str, path: &Path) -> std::io::Result<Output> {
    Command::new(env!("CARGO_BIN_EXE_psc-cli"))
        .arg(name)
        .arg(path)
        .output()
}

#[test]
fn status_and_conflicts_read_committed_state_while_sync_holds_the_lock()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("device state.sqlite");
    let mut state = StateStore::open(
        &path,
        Scope {
            workspace_id: "0b4d4131-008c-4463-aaf3-deb5a61676b2",
            app_id: "psc-demo",
        },
        "b0a720df-e7a2-4fb2-b500-db3a96cf2a6c",
    )?;
    let mut session = state.try_sync()?;
    session.bind_route("folder")?;
    let sync_time = "2026-01-01T12:00:00Z";
    session.commit_progress(&Progress {
        index: Vec::new(),
        bases: Vec::new(),
        checkpoint: None,
        last_sync_at: Some(sync_time.into()),
    })?;
    let copy_path = "notes/example (conflict).md";
    session.stage_conflict_copy(
        &NewConflictCopy {
            path: "notes/example.md",
            first_path: copy_path,
            copy_path,
            suffix: 1,
            content_hash: "synthetic-hash",
            outgoing: true,
        },
        b"sample staged bytes",
    )?;
    let original = fs::read(&path)?;

    let status = command("status", &path)?;
    assert!(status.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&status.stdout)?,
        json!({"last_sync_at": sync_time, "route": "folder"})
    );
    let conflicts = command("conflicts", &path)?;
    assert!(conflicts.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&conflicts.stdout)?,
        json!([{"copy_path": copy_path, "path": "notes/example.md", "pending": true}])
    );
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(session.list_conflicts()?.len(), 1);
    Ok(())
}

#[test]
fn inspection_does_not_create_a_missing_database() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("missing.sqlite");
    for name in ["status", "conflicts"] {
        let output = command(name, &path)?;
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, b"storage_error\n");
    }
    assert!(fs::read_dir(directory.path())?.next().is_none());
    Ok(())
}
