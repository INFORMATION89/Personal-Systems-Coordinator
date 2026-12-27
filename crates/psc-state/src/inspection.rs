//! Read-only inspection of persisted device state.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, Transaction};

use crate::{ConflictCopy, SCHEMA, StateError, conflict};

const CONFLICT_SCHEMA_VERSION: usize = 2;
const SYNC_TIME_SCHEMA_VERSION: usize = 3;

/// Last committed synchronization status.
#[derive(Debug, PartialEq, Eq)]
pub struct StoredStatus {
    /// Route bound to this state, if any.
    pub route: Option<String>,
    /// Time of the last completed sync, if recorded.
    pub last_sync_at: Option<String>,
}

/// Inspects a device's existing state without creating or migrating its database.
pub struct StateInspection {
    connection: Connection,
}

impl StateInspection {
    /// Open an existing database in read-only mode.
    pub fn open(path: &Path) -> Result<Self, StateError> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.busy_timeout(Duration::from_millis(crate::DEFAULT_BUSY_TIMEOUT_MS))?;
        Ok(Self { connection })
    }

    /// Wait up to `timeout` for a writer's lock instead of the default.
    pub fn with_busy_timeout(self, timeout: Duration) -> Result<Self, StateError> {
        self.connection.busy_timeout(timeout)?;
        Ok(self)
    }

    /// Read only the last committed route and sync time.
    pub fn status(&mut self) -> Result<StoredStatus, StateError> {
        let transaction = self.connection.transaction()?;
        let version = schema_version(&transaction)?;
        let status = if version >= SYNC_TIME_SCHEMA_VERSION {
            transaction.query_row(
                "SELECT route, last_sync_at FROM scope WHERE slot = 1",
                [],
                |row| {
                    Ok(StoredStatus {
                        route: row.get(0)?,
                        last_sync_at: row.get(1)?,
                    })
                },
            )?
        } else {
            transaction.query_row("SELECT route FROM scope WHERE slot = 1", [], |row| {
                Ok(StoredStatus {
                    route: row.get(0)?,
                    last_sync_at: None,
                })
            })?
        };
        transaction.commit()?;
        Ok(status)
    }

    /// Read the remote checkpoint of the last completed sync, if any.
    pub fn checkpoint(&mut self) -> Result<Option<String>, StateError> {
        let transaction = self.connection.transaction()?;
        schema_version(&transaction)?;
        let checkpoint =
            transaction.query_row("SELECT checkpoint FROM scope WHERE slot = 1", [], |row| {
                row.get(0)
            })?;
        transaction.commit()?;
        Ok(checkpoint)
    }

    /// Read recorded conflict paths and their recovery state without reading staged bytes.
    pub fn conflicts(&mut self) -> Result<Vec<ConflictCopy>, StateError> {
        let transaction = self.connection.transaction()?;
        let version = schema_version(&transaction)?;
        transaction.query_row("SELECT 1 FROM scope WHERE slot = 1", [], |_| Ok(()))?;
        let conflicts = if version >= CONFLICT_SCHEMA_VERSION {
            conflict::list_conflicts(&transaction)?
        } else {
            Vec::new()
        };
        transaction.commit()?;
        Ok(conflicts)
    }
}

fn schema_version(transaction: &Transaction<'_>) -> Result<usize, StateError> {
    let version: i64 = transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let version = usize::try_from(version).map_err(|_| StateError::Storage)?;
    if (1..=SCHEMA.len()).contains(&version) {
        Ok(version)
    } else {
        Err(StateError::Storage)
    }
}
