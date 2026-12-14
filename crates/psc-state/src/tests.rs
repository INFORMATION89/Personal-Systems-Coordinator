//! Device-local persistence and real process interruption tests.

use std::env;
use std::path::Path;
use std::process::{self, Command, Stdio};

use tempfile::tempdir;

use super::*;

const WORKSPACE_ID: &str = "925798eb-7640-42cf-8b1e-f7f127dcff41";
const DEVICE_ID: &str = "09f95648-e4d3-4a47-ba11-e19c9e062184";
const OTHER_DEVICE: &str = "e82a9f44-b2c8-4320-b891-e19667de310b";
const PATH: &str = "notes/a.md";
const OPERATION_ID: &str = "delete-a";
const CRASH_EXIT: i32 = 73;
const CRASH_STEP: &str = "PSC_STATE_TEST_CRASH_STEP";
const CRASH_DATABASE: &str = "PSC_STATE_TEST_CRASH_DATABASE";

fn scope() -> Scope<'static> {
    Scope {
        workspace_id: WORKSPACE_ID,
        app_id: "commonplace",
    }
}

fn progress(revision: &str, size_bytes: u64) -> Progress {
    Progress {
        index: vec![PathChange::Set {
            path: PATH.into(),
            entry: IndexEntry {
                size_bytes,
                modified_at_ns: 42,
                content_hash: format!("hash:{revision}"),
            },
        }],
        bases: vec![PathChange::Set {
            path: PATH.into(),
            entry: BaseEntry {
                content_hash: format!("hash:{revision}"),
                revision: revision.into(),
            },
        }],
        checkpoint: Some(revision.into()),
        last_sync_at: None,
    }
}

fn deletion(stage: DeletionStage) -> PendingFileOperation {
    PendingFileOperation::Deletion {
        path: PATH.into(),
        expected_revision: "old".into(),
        content_hash: "hash:old".into(),
        staging_path: "recoverable/delete-a".into(),
        deleted_at: "2026-01-01T12:00:00Z".into(),
        publish_tombstone: true,
        stage,
    }
}

#[test]
fn creation_and_reopen_keep_identity_route_and_scope() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    {
        let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
        let mut sync = state.try_sync()?;
        sync.bind_route("folder")?;
        sync.bind_route("folder")?;
        assert_eq!(
            sync.bind_route("github"),
            Err(StateError::RouteMismatch {
                expected_route: "folder".into(),
                requested_route: "github".into()
            }),
        );
    }
    let mut state = StateStore::open(&path, scope(), OTHER_DEVICE)?;
    let snapshot = state.snapshot()?;
    assert_eq!(snapshot.device_id, DEVICE_ID);
    assert_eq!(snapshot.route.as_deref(), Some("folder"));
    let wrong_scope = Scope {
        workspace_id: WORKSPACE_ID,
        app_id: "solstice",
    };
    assert!(matches!(
        StateStore::open(&path, wrong_scope, DEVICE_ID),
        Err(StateError::WrongScope)
    ));
    Ok(())
}

#[test]
fn a_second_connection_cannot_sync_until_the_lock_is_released()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut first = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut second = StateStore::open(&path, scope(), DEVICE_ID)?;
    {
        let mut guard = first.try_sync()?;
        assert!(matches!(second.try_sync(), Err(StateError::SyncInProgress)));
        guard.commit_progress(&progress("r1", 1))?;
        assert!(matches!(second.try_sync(), Err(StateError::SyncInProgress)));
    }
    let mut guard = second.try_sync()?;
    assert_eq!(guard.snapshot()?.checkpoint.as_deref(), Some("r1"));
    Ok(())
}

#[test]
fn journal_updates_are_durable_and_cannot_overwrite_a_changed_record()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    let planned = deletion(DeletionStage::Planned);
    let staged = deletion(DeletionStage::Staged);
    {
        let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
        let mut sync = state.try_sync()?;
        sync.record_pending(OPERATION_ID, &planned)?;
        sync.record_pending(OPERATION_ID, &planned)?;
        assert_eq!(
            sync.record_pending(OPERATION_ID, &staged),
            Err(StateError::PendingOperationChanged)
        );
        sync.replace_pending(OPERATION_ID, &planned, &staged)?;
        assert_eq!(
            sync.retire_pending(OPERATION_ID, &planned),
            Err(StateError::PendingOperationChanged)
        );
        sync.commit_progress(&progress("unrelated-checkpoint", 3))?;
    }
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    assert_eq!(sync.pending_operations()?.get(OPERATION_ID), Some(&staged));
    sync.retire_pending(OPERATION_ID, &staged)?;
    assert!(sync.pending_operations()?.is_empty());
    Ok(())
}

#[test]
fn progress_can_remove_paths_and_reset_a_checkpoint() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    sync.commit_progress(&progress("r1", 1))?;
    sync.commit_progress(&Progress {
        index: vec![PathChange::Remove(PATH.into())],
        bases: vec![PathChange::Remove(PATH.into())],
        checkpoint: None,
        last_sync_at: None,
    })?;
    let snapshot = sync.snapshot()?;
    assert_eq!(snapshot.checkpoint, None);
    assert!(snapshot.index.is_empty() && snapshot.bases.is_empty());
    Ok(())
}

#[test]
fn conflict_copy_migration_preserves_prior_state_and_reopens_staged_bytes()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    seed_previous_schema(&path)?;

    let first_name = "notes/a (conflict Mac 2026-01-01 1200).md";
    let next_name = "notes/a (conflict Mac 2026-01-01 1200 2).md";
    let bytes = b"private test bytes";
    let id = stage_over_previous_state(&path, [first_name, next_name], bytes)?;
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut session = state.try_sync()?;
    let entries = session.list_conflicts()?;
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.id, id);
    assert_eq!(entry.first_path, first_name);
    assert_eq!(entry.copy_path, next_name);
    assert!(entry.staged);
    assert_eq!(session.staged_conflict_bytes(entry)?, bytes);
    assert_conflict_copy_finishes(&mut session, entry, next_name)
}

/// A database written by the first schema, with one record of each kind.
fn seed_previous_schema(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut previous = Connection::open(path)?;
    Migrations::new(vec![M::up(INITIAL_SCHEMA)]).to_latest(&mut previous)?;
    let scope = scope();
    previous.execute(
        "INSERT INTO scope (slot, workspace_id, app_id, device_id, checkpoint)
         VALUES (1, ?1, ?2, ?3, ?4)",
        params![scope.workspace_id, scope.app_id, DEVICE_ID, "previous"],
    )?;
    previous.execute(
        "INSERT INTO common_base (path, content_hash, revision) VALUES (?1, ?2, ?3)",
        params![PATH, "previous-hash", "previous-revision"],
    )?;
    previous.execute(
        "INSERT INTO pending_operation (id, record) VALUES (?1, ?2)",
        params![
            OPERATION_ID,
            serde_json::to_string(&deletion(DeletionStage::Staged))?,
        ],
    )?;
    Ok(())
}

/// Checks the migrated records, then stages and renames a conflict copy.
fn stage_over_previous_state(
    path: &Path,
    [first_name, next_name]: [&str; 2],
    bytes: &[u8],
) -> Result<i64, Box<dyn std::error::Error>> {
    let mut state = StateStore::open(path, scope(), DEVICE_ID)?;
    let mut session = state.try_sync()?;
    let prior = session.snapshot()?;
    assert_eq!(prior.checkpoint.as_deref(), Some("previous"));
    assert_eq!(prior.bases[PATH].revision, "previous-revision");
    assert_eq!(
        session.pending_operations()?.get(OPERATION_ID),
        Some(&deletion(DeletionStage::Staged))
    );
    let mut entry = session.stage_conflict_copy(
        &NewConflictCopy {
            path: PATH,
            first_path: first_name,
            copy_path: first_name,
            suffix: 1,
            content_hash: "staged-test-hash",
            outgoing: true,
        },
        bytes,
    )?;
    session.rename_staged_conflict(&mut entry, next_name.into(), 2)?;
    Ok(entry.id)
}

fn assert_conflict_copy_finishes(
    session: &mut SyncSession<'_>,
    entry: &ConflictCopy,
    next_name: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    session.finish_conflict_copy(entry, Some("copy-revision"))?;
    let records = session.list_conflicts()?;
    assert!(!records[0].staged);
    assert_eq!(records[0].copy_path, next_name);
    assert_eq!(records[0].copy_revision.as_deref(), Some("copy-revision"));
    assert_eq!(session.snapshot()?.checkpoint.as_deref(), Some("previous"));

    session.commit_progress(&Progress {
        index: Vec::new(),
        bases: vec![PathChange::Set {
            path: next_name.into(),
            entry: BaseEntry {
                content_hash: entry.content_hash.clone(),
                revision: "copy-revision".into(),
            },
        }],
        checkpoint: Some("next".into()),
        last_sync_at: None,
    })?;
    let records = session.list_conflicts()?;
    assert_eq!(records[0].copy_revision, None);
    assert_eq!(
        session.snapshot()?.bases[next_name].revision,
        "copy-revision"
    );
    Ok(())
}

#[test]
fn deletion_confirmation_survives_restart_and_is_bound_to_one_batch()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    {
        let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
        let mut session = state.try_sync()?;
        assert!(!session.deletion_batch_approved("first batch")?);
        assert_eq!(
            session.pending_deletion_batch()?.as_deref(),
            Some("first batch")
        );
        session.confirm_pending_deletions("first batch")?;
    }
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut session = state.try_sync()?;
    assert!(session.deletion_batch_approved("first batch")?);
    assert!(!session.deletion_batch_approved("different batch")?);
    assert!(!session.deletion_batch_approved("first batch")?);
    session.confirm_pending_deletions("first batch")?;
    let mut progress = progress("r1", 1);
    progress.last_sync_at = Some("2026-01-01T12:00:00Z".into());
    session.commit_progress(&progress)?;
    assert!(!session.deletion_batch_approved("first batch")?);
    Ok(())
}

#[test]
fn confirming_a_replaced_deletion_batch_is_refused() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let mut state = StateStore::open(&directory.path().join("state.sqlite"), scope(), DEVICE_ID)?;
    let mut session = state.try_sync()?;
    assert_eq!(
        session.confirm_pending_deletions("anything"),
        Err(StateError::StaleDeletionBatch),
        "no batch is awaiting approval"
    );
    assert!(!session.deletion_batch_approved("batch A")?);
    // A later sync proposed a different batch: the user only saw A.
    assert!(!session.deletion_batch_approved("batch B")?);
    assert_eq!(
        session.confirm_pending_deletions("batch A"),
        Err(StateError::StaleDeletionBatch)
    );
    assert!(!session.deletion_batch_approved("batch B")?);
    session.confirm_pending_deletions("batch B")?;
    assert!(session.deletion_batch_approved("batch B")?);
    Ok(())
}

#[test]
fn a_reader_holding_a_snapshot_does_not_block_a_commit() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?
        .with_busy_timeout(Duration::from_millis(50))?;
    let journal_mode: String =
        state
            .connection
            .pragma_query_value(None, "journal_mode", |row| row.get(0))?;
    assert_eq!(journal_mode, "wal");
    // A host status check that is still reading when the sync commits.
    let reader = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    reader.execute_batch("BEGIN")?;
    reader.query_row("SELECT checkpoint FROM scope WHERE slot = 1", [], |row| {
        row.get::<_, Option<String>>(0)
    })?;
    let mut sync = state.try_sync()?;
    sync.commit_progress(&progress("r1", 1))?;
    // The reader still sees its own snapshot; the commit is durable for new readers.
    assert_eq!(
        StateInspection::open(&path)?.status()?.route,
        None,
        "inspection works while committed"
    );
    assert_eq!(sync.snapshot()?.checkpoint.as_deref(), Some("r1"));
    Ok(())
}

#[test]
fn concurrent_opens_of_one_state_file_all_succeed() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    // Creation and migration happen once, in one place; later opens may overlap.
    drop(StateStore::open(&path, scope(), DEVICE_ID)?);
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
                state.try_sync().map(|_| ()).or_else(|error| {
                    // Another opener may hold the sync lock; opening itself must work.
                    (error == StateError::SyncInProgress)
                        .then_some(())
                        .ok_or(error)
                })
            })
        })
        .collect();
    for handle in handles {
        handle.join().map_err(|_| "thread panicked")??;
    }
    Ok(())
}

#[test]
fn migration_failure_rolls_back_schema_and_version() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    state.try_sync()?.commit_progress(&progress("r1", 1))?;
    let before = state.snapshot()?;
    let broken = Migrations::new(vec![
        M::up(INITIAL_SCHEMA),
        M::up(CONFLICT_SCHEMA),
        M::up(DELETION_SCHEMA),
        M::up(DISCONNECT_SCHEMA),
        M::up(
            "CREATE TABLE partial_migration(value TEXT); INSERT INTO missing_table VALUES ('x');",
        ),
    ]);
    assert!(broken.to_latest(&mut state.connection).is_err());
    let version: i64 = state
        .connection
        .pragma_query_value(None, "user_version", |row| row.get(0))?;
    assert_eq!(version, 4);
    let table_count: i64 = state.connection.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE name = 'partial_migration'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(table_count, 0);
    assert_eq!(state.snapshot()?, before);
    drop(state);
    assert_eq!(
        StateStore::open(&path, scope(), DEVICE_ID)?.snapshot()?,
        before
    );
    Ok(())
}

#[test]
fn a_future_schema_is_not_rewritten() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    {
        let state = StateStore::open(&path, scope(), DEVICE_ID)?;
        state.connection.pragma_update(None, "user_version", 5)?;
    }
    assert!(matches!(
        StateStore::open(&path, scope(), DEVICE_ID),
        Err(StateError::Storage)
    ));
    let current = Connection::open(path)?;
    let version: i64 = current.pragma_query_value(None, "user_version", |row| row.get(0))?;
    assert_eq!(version, 5);
    Ok(())
}

pub(super) fn crash_at(step: &str) {
    if env::var(CRASH_STEP).as_deref() == Ok(step) {
        process::exit(CRASH_EXIT);
    }
}

#[test]
fn crash_worker() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = env::var_os(CRASH_DATABASE) else {
        return Ok(());
    };
    let mut state = StateStore::open(Path::new(&path), scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    crash_at("locked");
    let planned = deletion(DeletionStage::Planned);
    let staged = deletion(DeletionStage::Staged);
    sync.record_pending(OPERATION_ID, &planned)?;
    crash_at("planned");
    sync.replace_pending(OPERATION_ID, &planned, &staged)?;
    crash_at("staged");
    sync.commit_progress(&progress("new", 2))?;
    sync.retire_pending(OPERATION_ID, &staged)?;
    crash_at("retired");
    Ok(())
}

#[test]
fn abrupt_process_exit_recovers_each_durability_boundary() -> Result<(), Box<dyn std::error::Error>>
{
    for step in [
        "locked",
        "planned",
        "staged",
        "index",
        "base",
        "checkpoint",
        "committed",
        "retired",
    ] {
        let directory = tempdir()?;
        let path = directory.path().join("state.sqlite");
        {
            let mut seed = StateStore::open(&path, scope(), DEVICE_ID)?;
            seed.try_sync()?.commit_progress(&progress("old", 1))?;
        }
        let child = Command::new(env::current_exe()?)
            .args(["--exact", "tests::crash_worker"])
            .env(CRASH_DATABASE, &path)
            .env(CRASH_STEP, step)
            .stdout(Stdio::null())
            .status()?;
        assert_eq!(child.code(), Some(CRASH_EXIT), "crash stage: {step}");

        let mut reopened = StateStore::open(&path, scope(), DEVICE_ID)?;
        let mut sync = reopened.try_sync()?;
        let snapshot = sync.snapshot()?;
        let (revision, size_bytes) = match step {
            "committed" | "retired" => ("new", 2),
            _ => ("old", 1),
        };
        assert_eq!(snapshot.checkpoint.as_deref(), Some(revision), "{step}");
        assert_eq!(snapshot.bases[PATH].revision, revision, "{step}");
        assert_eq!(snapshot.index[PATH].size_bytes, size_bytes, "{step}");
        let expected = match step {
            "locked" | "retired" => None,
            "planned" => Some(deletion(DeletionStage::Planned)),
            _ => Some(deletion(DeletionStage::Staged)),
        };
        assert_eq!(
            sync.pending_operations()?.remove(OPERATION_ID),
            expected,
            "{step}"
        );
    }
    Ok(())
}

#[test]
fn inspection_reads_older_state_and_rejects_unknown_versions_without_migrating()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("legacy.sqlite");
    let mut connection = Connection::open(&path)?;
    Migrations::new(vec![M::up(INITIAL_SCHEMA)]).to_latest(&mut connection)?;
    connection.execute(
        "INSERT INTO scope (slot, workspace_id, app_id, device_id, route)
         VALUES (1, ?1, ?2, ?3, 'folder')",
        params![WORKSPACE_ID, scope().app_id, DEVICE_ID],
    )?;
    let previous = std::fs::read(&path)?;
    let mut reader = StateInspection::open(&path)?;
    assert_eq!(
        reader.status()?,
        StoredStatus {
            route: Some("folder".into()),
            last_sync_at: None,
        }
    );
    assert!(reader.conflicts()?.is_empty());
    assert_eq!(std::fs::read(&path)?, previous);
    drop(reader);

    connection.pragma_update(None, "user_version", SCHEMA.len() as i64 + 1)?;
    let previous = std::fs::read(&path)?;
    let mut reader = StateInspection::open(&path)?;
    assert_eq!(reader.status(), Err(StateError::Storage));
    assert_eq!(reader.conflicts(), Err(StateError::Storage));
    assert_eq!(std::fs::read(&path)?, previous);
    Ok(())
}

#[test]
fn inspection_reads_a_closed_database_that_has_no_wal_files()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.db");
    drop(StateStore::open(&path, scope(), DEVICE_ID)?);
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.clone().into_os_string();
        sidecar.push(suffix);
        assert!(!Path::new(&sidecar).try_exists()?, "{suffix} remains");
    }
    let before = std::fs::read(&path)?;
    let status = StateInspection::open(&path)?.status()?;
    assert_eq!(status.last_sync_at, None);
    assert_eq!(std::fs::read(&path)?, before);
    Ok(())
}

#[test]
fn disconnecting_keeps_the_base_for_its_own_route_only() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut state = StateStore::open(
        &path,
        Scope {
            workspace_id: WORKSPACE_ID,
            app_id: "commonplace",
        },
        DEVICE_ID,
    )?;
    let mut sync = state.try_sync()?;
    sync.bind_route("folder")?;
    sync.commit_progress(&Progress {
        index: vec![PathChange::Set {
            path: "a.md".into(),
            entry: IndexEntry {
                size_bytes: 1,
                modified_at_ns: 1,
                content_hash: "h".into(),
            },
        }],
        bases: vec![PathChange::Set {
            path: "a.md".into(),
            entry: BaseEntry {
                content_hash: "h".into(),
                revision: "r".into(),
            },
        }],
        checkpoint: Some("c".into()),
        last_sync_at: Some("2026-01-01T00:00:00Z".into()),
    })?;
    sync.disconnect_route()?;
    let kept = sync.snapshot()?;
    assert_eq!(
        (kept.route, kept.checkpoint, kept.last_sync_at),
        (None, None, None)
    );
    assert_eq!((kept.index.len(), kept.bases.len()), (1, 1));

    sync.bind_route("folder")?;
    assert_eq!(sync.snapshot()?.bases.len(), 1);

    sync.disconnect_route()?;
    sync.bind_route("github")?;
    let other = sync.snapshot()?;
    assert_eq!(other.route.as_deref(), Some("github"));
    assert!(other.index.is_empty() && other.bases.is_empty());
    Ok(())
}

#[test]
fn a_kept_base_needs_the_same_place_as_well_as_the_same_route()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("state.sqlite");
    let mut state = StateStore::open(
        &path,
        Scope {
            workspace_id: WORKSPACE_ID,
            app_id: "commonplace",
        },
        DEVICE_ID,
    )?;
    let mut sync = state.try_sync()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    sync.commit_progress(&Progress {
        index: Vec::new(),
        bases: vec![PathChange::Set {
            path: "a.md".into(),
            entry: BaseEntry {
                content_hash: "h".into(),
                revision: "r".into(),
            },
        }],
        checkpoint: None,
        last_sync_at: None,
    })?;
    sync.disconnect_route()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    assert_eq!(sync.snapshot()?.bases.len(), 1);

    sync.disconnect_route()?;
    sync.bind_route_at("github", Some("owner/fork@main"))?;
    assert!(sync.snapshot()?.bases.is_empty());

    sync.disconnect_route()?;
    sync.discard_base()?;
    sync.bind_route_at("github", Some("owner/fork@main"))?;
    assert!(sync.snapshot()?.bases.is_empty());
    Ok(())
}

fn base_progress() -> Progress {
    Progress {
        index: Vec::new(),
        bases: vec![PathChange::Set {
            path: "a.md".into(),
            entry: BaseEntry {
                content_hash: "h".into(),
                revision: "r".into(),
            },
        }],
        checkpoint: None,
        last_sync_at: None,
    }
}

#[test]
fn a_device_bound_before_sites_were_recorded_keeps_its_base_after_the_upgrade()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let mut state = StateStore::open(&directory.path().join("state.sqlite"), scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    sync.bind_route("github")?;
    sync.commit_progress(&base_progress())?;
    // First launch after the upgrade: the app now passes the place.
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    sync.disconnect_route()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    assert_eq!(
        sync.snapshot()?.bases.len(),
        1,
        "base discarded after upgrade"
    );
    Ok(())
}

#[test]
fn a_version_3_database_bound_with_a_checkpoint_keeps_its_base_after_migration()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempdir()?;
    let path = directory.path().join("state.sqlite");
    {
        let mut old = Connection::open(&path)?;
        Migrations::new(vec![
            M::up(INITIAL_SCHEMA),
            M::up(CONFLICT_SCHEMA),
            M::up(DELETION_SCHEMA),
        ])
        .to_latest(&mut old)?;
        let scope = scope();
        old.execute(
            "INSERT INTO scope (slot, workspace_id, app_id, device_id, route, checkpoint)
             VALUES (1, ?1, ?2, ?3, 'github', 'cp')",
            params![scope.workspace_id, scope.app_id, DEVICE_ID],
        )?;
        old.execute(
            "INSERT INTO common_base (path, content_hash, revision) VALUES (?1, 'h', 'r')",
            params![PATH],
        )?;
    }
    let mut state = StateStore::open(&path, scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    sync.disconnect_route()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    assert_eq!(
        sync.snapshot()?.bases.len(),
        1,
        "base lost across the upgrade"
    );
    Ok(())
}

#[test]
fn binding_to_another_place_while_connected_is_refused_and_changes_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let mut state = StateStore::open(&directory.path().join("state.sqlite"), scope(), DEVICE_ID)?;
    let mut sync = state.try_sync()?;
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    sync.commit_progress(&base_progress())?;
    let before = sync.snapshot()?;
    let refused = sync.bind_route_at("github", Some("owner/fork@main"));
    assert!(matches!(refused, Err(StateError::RouteMismatch { .. })));
    assert_eq!(sync.snapshot()?, before);
    // The same place, or no place given, is still fine while connected.
    sync.bind_route_at("github", Some("owner/notes@main"))?;
    sync.bind_route("github")?;
    assert_eq!(sync.snapshot()?, before);
    Ok(())
}
