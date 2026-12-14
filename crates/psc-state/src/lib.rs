//! SQLite state for one app and workspace on the current device.

#![forbid(unsafe_code)]

mod conflict;
mod inspection;
mod journal;

pub use conflict::{ConflictCopy, NewConflictCopy};
pub use inspection::{StateInspection, StoredStatus};
pub use journal::{DeletionStage, PendingFileOperation};

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior, params};
use rusqlite_migration::{M, Migrations};

const INITIAL_SCHEMA: &str = include_str!("../migrations/001_state.sql");
const CONFLICT_SCHEMA: &str = include_str!("../migrations/002_conflict_copies.sql");
const DELETION_SCHEMA: &str = include_str!("../migrations/003_deletion_approval.sql");
const DISCONNECT_SCHEMA: &str = include_str!("../migrations/004_disconnect_base.sql");
const SCHEMA: [&str; 4] = [
    INITIAL_SCHEMA,
    CONFLICT_SCHEMA,
    DELETION_SCHEMA,
    DISCONNECT_SCHEMA,
];

/// Milliseconds a connection waits for another connection's lock before reporting a storage
/// error. Hosts override it through `Settings::state_busy_timeout_ms`.
pub const DEFAULT_BUSY_TIMEOUT_MS: u64 = 5_000;

/// Machine-readable state failures. Underlying storage details may contain private paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// SQLite or the local filesystem could not complete an operation.
    Storage,
    /// Another process or connection holds the sync lock for this scope.
    SyncInProgress,
    /// This state file belongs to a different app or workspace.
    WrongScope,
    /// The requested route differs from the route already recorded for this scope.
    RouteMismatch {
        /// Bound route identifier.
        expected_route: String,
        /// Requested route identifier.
        requested_route: String,
    },
    /// A pending operation with the same ID has different contents.
    PendingOperationChanged,
    /// A route still has recoverable work that must be completed before disconnecting.
    PendingRecovery,
    /// The deletion batch the caller approved is no longer the one awaiting approval.
    StaleDeletionBatch,
}

impl fmt::Display for StateError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(match self {
            Self::Storage => "storage_error",
            Self::SyncInProgress => "sync_in_progress",
            Self::WrongScope => "wrong_scope",
            Self::RouteMismatch { .. } => "route_mismatch",
            Self::PendingOperationChanged => "pending_operation_changed",
            Self::PendingRecovery => "pending_recovery",
            Self::StaleDeletionBatch => "stale_deletion_batch",
        })
    }
}

impl std::error::Error for StateError {}

impl From<rusqlite::Error> for StateError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

/// Identifiers of the app and workspace that own a state file.
pub struct Scope<'a> {
    /// Workspace UUID as recorded in its metadata.
    pub workspace_id: &'a str,
    /// App ID as recorded in its registry entry.
    pub app_id: &'a str,
}

/// Last scan result for a local user-content path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    /// Byte length of the indexed file.
    pub size_bytes: u64,
    /// Modification time in nanoseconds relative to the Unix epoch.
    pub modified_at_ns: i64,
    /// Hash of the observed content.
    pub content_hash: String,
}

/// Last common version of a local and remote path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseEntry {
    /// Hash of the common content.
    pub content_hash: String,
    /// Opaque revision observed on the remote route.
    pub revision: String,
}

/// Insert, update, or remove one indexed path.
pub enum PathChange<T> {
    /// Insert or replace the value at the given path.
    Set {
        /// Portable app-relative path.
        path: String,
        /// New entry.
        entry: T,
    },
    /// Remove the entry at the given app-relative path.
    Remove(String),
}

/// Changes to publish once their corresponding file operations are durable.
pub struct Progress {
    /// Local index changes.
    pub index: Vec<PathChange<IndexEntry>>,
    /// Last common state changes.
    pub bases: Vec<PathChange<BaseEntry>>,
    /// Replacement checkpoint. None clears it for a full reconcile.
    pub checkpoint: Option<String>,
    /// Time of a completed full sync, or None to preserve the previous time.
    pub last_sync_at: Option<String>,
}

/// Coherent persisted view of one app and workspace.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Workspace identity bound to this state file.
    pub workspace_id: String,
    /// Application identity bound to this state file.
    pub app_id: String,
    /// Stable device UUID supplied at initial creation.
    pub device_id: String,
    /// Bound route identifier, if a route has been chosen.
    pub route: Option<String>,
    /// Last durably committed provider checkpoint.
    pub checkpoint: Option<String>,
    /// Time of the last completed full sync.
    pub last_sync_at: Option<String>,
    /// Local scan results by app-relative path.
    pub index: BTreeMap<String, IndexEntry>,
    /// Common states by app-relative path.
    pub bases: BTreeMap<String, BaseEntry>,
}

/// A handle to a device-local database dedicated to one app and workspace.
pub struct StateStore {
    connection: Connection,
    lock_path: PathBuf,
}

impl StateStore {
    /// Open or migrate the state file. A previously persisted device ID takes precedence.
    ///
    /// The caller supplies a stable path inside the host's device-local data directory,
    /// dedicated to the provided scope. The caller also supplies a device UUID for creation.
    pub fn open(
        path: &Path,
        scope: Scope<'_>,
        initial_device_id: &str,
    ) -> Result<Self, StateError> {
        let mut connection = Connection::open(path)?;
        Self::prepare_connection(&mut connection)?;

        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "INSERT INTO scope (slot, workspace_id, app_id, device_id)
             VALUES (1, ?1, ?2, ?3) ON CONFLICT(slot) DO NOTHING",
            params![scope.workspace_id, scope.app_id, initial_device_id],
        )?;
        let correct_scope: bool = transaction.query_row(
            "SELECT workspace_id = ?1 AND app_id = ?2 FROM scope WHERE slot = 1",
            params![scope.workspace_id, scope.app_id],
            |row| row.get(0),
        )?;
        if !correct_scope {
            return Err(StateError::WrongScope);
        }
        transaction.commit()?;

        Self::with_connection(path, connection)
    }

    /// Open state already owned by an app and workspace, without creating a database.
    pub fn open_existing(path: &Path) -> Result<Self, StateError> {
        let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let valid: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM scope WHERE slot = 1)",
            [],
            |row| row.get(0),
        )?;
        if !valid {
            return Err(StateError::WrongScope);
        }
        Self::prepare_connection(&mut connection)?;
        Self::with_connection(path, connection)
    }

    /// Wait up to `timeout` for another connection's lock on this database.
    pub fn with_busy_timeout(self, timeout: Duration) -> Result<Self, StateError> {
        self.connection.busy_timeout(timeout)?;
        Ok(self)
    }

    fn prepare_connection(connection: &mut Connection) -> Result<(), StateError> {
        connection.busy_timeout(Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS))?;
        // Write-ahead logging lets a host read status while a commit is in progress.
        // Every commit still waits for a full sync to disk, so a committed checkpoint
        // survives a crash exactly as it did with the rollback journal.
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |_| Ok(()))?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        Migrations::new(SCHEMA.into_iter().map(M::up).collect())
            .to_latest(connection)
            .map_err(|_| StateError::Storage)
    }

    fn with_connection(path: &Path, connection: Connection) -> Result<Self, StateError> {
        let canonical = std::fs::canonicalize(path).map_err(|_| StateError::Storage)?;
        let mut lock_path = canonical.into_os_string();
        lock_path.push(".sync-lock");
        Ok(Self {
            connection,
            lock_path: lock_path.into(),
        })
    }

    /// Read the checkpoint, index, and common states from the same SQLite snapshot.
    pub fn snapshot(&mut self) -> Result<Snapshot, StateError> {
        let transaction = self.connection.transaction()?;
        let (workspace_id, app_id, device_id, route, checkpoint, last_sync_at) = transaction
            .query_row(
                "SELECT workspace_id, app_id, device_id, route, checkpoint, last_sync_at
                 FROM scope WHERE slot = 1",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )?;
        let index = transaction
            .prepare("SELECT path, size_bytes, modified_at_ns, content_hash FROM local_index")?
            .query_map([], |row| {
                let size: i64 = row.get(1)?;
                let size_bytes = u64::try_from(size)
                    .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(1, size))?;
                Ok((
                    row.get(0)?,
                    IndexEntry {
                        size_bytes,
                        modified_at_ns: row.get(2)?,
                        content_hash: row.get(3)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let bases = transaction
            .prepare("SELECT path, content_hash, revision FROM common_base")?
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    BaseEntry {
                        content_hash: row.get(1)?,
                        revision: row.get(2)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        transaction.commit()?;
        Ok(Snapshot {
            workspace_id,
            app_id,
            device_id,
            route,
            checkpoint,
            last_sync_at,
            index,
            bases,
        })
    }

    /// Take the process-safe lock for this state file without waiting.
    ///
    /// The lock database is separate so holding the lock does not prevent a
    /// pending operation from being committed before a filesystem change.
    pub fn try_sync(&mut self) -> Result<SyncSession<'_>, StateError> {
        let lock = Connection::open(&self.lock_path)?;
        lock.busy_timeout(Duration::ZERO)?;
        match lock.execute_batch("BEGIN IMMEDIATE") {
            Ok(()) => Ok(SyncSession {
                state: self,
                _lock: lock,
            }),
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                Err(StateError::SyncInProgress)
            }
            Err(error) => Err(error.into()),
        }
    }
}

/// Holds the SQLite sync lock until dropped or the process exits.
pub struct SyncSession<'a> {
    state: &'a mut StateStore,
    _lock: Connection,
}

impl SyncSession<'_> {
    /// Read persisted state while retaining the scope's sync lock.
    pub fn snapshot(&mut self) -> Result<Snapshot, StateError> {
        self.state.snapshot()
    }

    /// Bind the first selected route, or verify the previously bound route.
    pub fn bind_route(&mut self, requested: &str) -> Result<(), StateError> {
        self.bind_route_at(requested, None)
    }

    /// Bind the route like [`Self::bind_route`], recording where it points (for example
    /// repository and branch). A base kept at disconnect is reused only for the same route
    /// and the same place.
    pub fn bind_route_at(&mut self, requested: &str, site: Option<&str>) -> Result<(), StateError> {
        let transaction = self
            .state
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (bound, bound_site, retained, retained_site): (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        ) = transaction.query_row(
            "SELECT route, site, base_route, base_site FROM scope WHERE slot = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
        match bound {
            Some(expected_route) if expected_route != requested => {
                return Err(StateError::RouteMismatch {
                    expected_route,
                    requested_route: requested.into(),
                });
            }
            Some(expected_route) => {
                // Another place while still connected: the base here describes the old one.
                // The place itself is left out of the error on purpose.
                if matches!((bound_site.as_deref(), site), (Some(stored), Some(wanted)) if stored != wanted)
                {
                    return Err(StateError::RouteMismatch {
                        expected_route,
                        requested_route: requested.into(),
                    });
                }
                // A device connected before sites were recorded learns its place on the next
                // bind, so a later disconnect can keep its base for that place.
                if let (None, Some(requested_site)) = (bound_site.as_deref(), site) {
                    transaction.execute(
                        "UPDATE scope SET site = ?1 WHERE slot = 1 AND site IS NULL",
                        [requested_site],
                    )?;
                }
            }
            None => {
                // A base kept at disconnect describes the common state on its own route only.
                // Another route's revisions mean nothing here, so start that route from scratch.
                if retained.is_some()
                    && (retained.as_deref() != Some(requested) || retained_site.as_deref() != site)
                {
                    transaction.execute("DELETE FROM local_index", [])?;
                    transaction.execute("DELETE FROM common_base", [])?;
                }
                transaction.execute(
                    "UPDATE scope SET route = ?1, site = ?2, base_route = NULL, base_site = NULL
                     WHERE slot = 1",
                    rusqlite::params![requested, site],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Reject disconnection when interrupted file operations still need recovery.
    pub fn check_disconnect_recovery(&self) -> Result<(), StateError> {
        let pending: bool = self.state.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pending_operation)
                 OR EXISTS(SELECT 1 FROM conflict_copy
                           WHERE staged IS NOT NULL OR copy_revision IS NOT NULL)",
            [],
            |row| row.get(0),
        )?;
        if pending {
            return Err(StateError::PendingRecovery);
        }
        Ok(())
    }

    /// Release the route while retaining files, conflict records and what the device last
    /// shared with that route.
    ///
    /// The local index and common base stay, tagged with their route, so a note deleted but
    /// not yet sent is still recognised as deleted, not as new on the remote, when the same
    /// route is connected again. Binding a different route discards them. The checkpoint is
    /// cleared so the next sync reconciles in full.
    ///
    /// Recovery from an interrupted operation still needs the original route.
    pub fn disconnect_route(&mut self) -> Result<(), StateError> {
        let route: Option<String> = self.state.connection.query_row(
            "SELECT route FROM scope WHERE slot = 1",
            [],
            |row| row.get(0),
        )?;
        if route.is_some() {
            self.check_disconnect_recovery()?;
        }
        let transaction = self
            .state
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(
            "UPDATE scope SET base_route = route, base_site = site, route = NULL, site = NULL,
                              checkpoint = NULL,
                              last_sync_at = NULL, deletion_batch = NULL, deletion_confirmed = 0
             WHERE slot = 1 AND route IS NOT NULL",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Forget what the device last shared, for when the host removes the local files too.
    ///
    /// Reconnecting then sees every remote file as new and downloads it, instead of reading
    /// the missing local files as deletions.
    pub fn discard_base(&mut self) -> Result<(), StateError> {
        let transaction = self
            .state
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute("DELETE FROM local_index", [])?;
        transaction.execute("DELETE FROM common_base", [])?;
        transaction.execute(
            "UPDATE scope SET base_route = NULL, base_site = NULL WHERE slot = 1",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Record an exact batch of proposed removals and check whether it was approved.
    pub fn deletion_batch_approved(&mut self, fingerprint: &str) -> Result<bool, StateError> {
        let transaction = self.state.connection.transaction()?;
        transaction.execute(
            "UPDATE scope SET deletion_batch = ?1, deletion_confirmed = 0
             WHERE slot = 1 AND deletion_batch IS NOT ?1",
            [fingerprint],
        )?;
        let approved = transaction.query_row(
            "SELECT deletion_confirmed FROM scope WHERE slot = 1",
            [],
            |row| row.get(0),
        )?;
        transaction.commit()?;
        Ok(approved)
    }

    /// The identifier of the deletion batch currently awaiting approval, if any.
    pub fn pending_deletion_batch(&mut self) -> Result<Option<String>, StateError> {
        Ok(self.state.connection.query_row(
            "SELECT deletion_batch FROM scope WHERE slot = 1",
            [],
            |row| row.get(0),
        )?)
    }

    /// Approve the deletion batch with this identifier.
    ///
    /// Fails with [`StateError::StaleDeletionBatch`] when a later sync proposed a different
    /// batch, so an approval can never cover removals the user was not shown.
    pub fn confirm_pending_deletions(&mut self, batch_id: &str) -> Result<(), StateError> {
        let changed = self.state.connection.execute(
            "UPDATE scope SET deletion_confirmed = 1 WHERE slot = 1 AND deletion_batch = ?1",
            [batch_id],
        )?;
        if changed == 0 {
            return Err(StateError::StaleDeletionBatch);
        }
        Ok(())
    }

    /// Commit the index, bases and checkpoint as one atomic update.
    ///
    /// The engine calls this only after the corresponding file operations are durable.
    pub fn commit_progress(&mut self, progress: &Progress) -> Result<(), StateError> {
        let transaction = self
            .state
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for change in &progress.index {
            apply_index(&transaction, change)?;
            #[cfg(test)]
            tests::crash_at("index");
        }
        for change in &progress.bases {
            apply_base(&transaction, change)?;
            #[cfg(test)]
            tests::crash_at("base");
        }
        transaction.execute(
            "UPDATE scope SET checkpoint = ?1, last_sync_at = COALESCE(?2, last_sync_at),
                    deletion_batch = CASE WHEN ?2 IS NULL THEN deletion_batch END,
                    deletion_confirmed = CASE WHEN ?2 IS NULL THEN deletion_confirmed ELSE 0 END
             WHERE slot = 1",
            params![progress.checkpoint, progress.last_sync_at],
        )?;
        #[cfg(test)]
        tests::crash_at("checkpoint");
        transaction.commit()?;
        #[cfg(test)]
        tests::crash_at("committed");
        Ok(())
    }
}

fn apply_index(
    transaction: &Transaction<'_>,
    change: &PathChange<IndexEntry>,
) -> Result<(), StateError> {
    match change {
        PathChange::Set { path, entry } => {
            let size = i64::try_from(entry.size_bytes).map_err(|_| StateError::Storage)?;
            transaction.execute(
                "INSERT INTO local_index (path, size_bytes, modified_at_ns, content_hash)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET size_bytes = excluded.size_bytes,
                 modified_at_ns = excluded.modified_at_ns, content_hash = excluded.content_hash",
                params![path, size, entry.modified_at_ns, entry.content_hash],
            )?;
        }
        PathChange::Remove(path) => {
            transaction.execute("DELETE FROM local_index WHERE path = ?1", [path])?;
        }
    }
    Ok(())
}

fn apply_base(
    transaction: &Transaction<'_>,
    change: &PathChange<BaseEntry>,
) -> Result<(), StateError> {
    match change {
        PathChange::Set { path, entry } => {
            transaction.execute(
                "INSERT INTO common_base (path, content_hash, revision) VALUES (?1, ?2, ?3)
                 ON CONFLICT(path) DO UPDATE SET content_hash = excluded.content_hash,
                 revision = excluded.revision",
                params![path, entry.content_hash, entry.revision],
            )?;
            // A base write consumes the recovery revision in the same transaction
            // as the checkpoint. An interrupted commit leaves the revision available.
            transaction.execute(
                "UPDATE conflict_copy SET copy_revision = NULL
                 WHERE copy_path = ?1 AND copy_revision IS NOT NULL",
                [path],
            )?;
        }
        PathChange::Remove(path) => {
            transaction.execute("DELETE FROM common_base WHERE path = ?1", [path])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
