//! Device-local journal for interrupted file operations.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{StateError, SyncSession};

/// Progress recorded for a folder deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeletionStage {
    /// The intended move was recorded before modifying the destination.
    Planned,
    /// Staging was verified and made durable.
    Staged,
}

/// A device-local record retained until its file operation has completed safely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PendingFileOperation {
    /// A guarded removal and the data needed to finish it after a restart.
    Deletion {
        /// App-relative content path.
        path: String,
        /// Observed revision of the file to remove.
        expected_revision: String,
        /// Hash of the expected bytes.
        content_hash: String,
        /// Unique location of the recoverable staged file.
        staging_path: String,
        /// Timestamp of the original deletion record.
        deleted_at: String,
        /// Whether this is an outgoing removal that publishes a tombstone.
        publish_tombstone: bool,
        /// Verified progress of the deletion.
        stage: DeletionStage,
    },
    /// A conflict copy and its recoverable incoming bytes.
    Conflict {
        /// App-relative original content path.
        path: String,
        /// Chosen conflict-copy path, reused across retries.
        copy_path: String,
        /// Device-local staging location for the incoming bytes.
        staging_path: String,
        /// Hash of the incoming bytes.
        content_hash: String,
    },
}

impl SyncSession<'_> {
    /// Load the pending journal after restart.
    pub fn pending_operations(&self) -> Result<BTreeMap<String, PendingFileOperation>, StateError> {
        let mut statement = self
            .state
            .connection
            .prepare("SELECT id, record FROM pending_operation")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (id, record) = row?;
            let operation = serde_json::from_str(&record).map_err(|_| StateError::Storage)?;
            Ok((id, operation))
        })
        .collect()
    }

    /// Durably record an intention before touching the affected file.
    ///
    /// Repeating the same operation and ID succeeds. A conflicting record remains intact.
    pub fn record_pending(
        &mut self,
        id: &str,
        operation: &PendingFileOperation,
    ) -> Result<(), StateError> {
        let record = serialize(operation)?;
        let transaction = self.state.connection.transaction()?;
        let inserted = transaction.execute(
            "INSERT INTO pending_operation (id, record) VALUES (?1, ?2) ON CONFLICT(id) DO NOTHING",
            params![id, record],
        )?;
        if inserted == 0 {
            let prior: Option<String> = transaction
                .query_row(
                    "SELECT record FROM pending_operation WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            if prior.as_deref() != Some(record.as_str()) {
                return Err(StateError::PendingOperationChanged);
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Replace the record if its contents still match the observed operation.
    pub fn replace_pending(
        &mut self,
        id: &str,
        expected: &PendingFileOperation,
        updated: &PendingFileOperation,
    ) -> Result<(), StateError> {
        let changed = self.state.connection.execute(
            "UPDATE pending_operation SET record = ?3 WHERE id = ?1 AND record = ?2",
            params![id, serialize(expected)?, serialize(updated)?],
        )?;
        if changed == 0 {
            return Err(StateError::PendingOperationChanged);
        }
        Ok(())
    }

    /// Retire a matching record after its corresponding file action is durable.
    pub fn retire_pending(
        &mut self,
        id: &str,
        expected: &PendingFileOperation,
    ) -> Result<(), StateError> {
        let changed = self.state.connection.execute(
            "DELETE FROM pending_operation WHERE id = ?1 AND record = ?2",
            params![id, serialize(expected)?],
        )?;
        if changed == 0 {
            return Err(StateError::PendingOperationChanged);
        }
        Ok(())
    }
}

fn serialize(record: &PendingFileOperation) -> Result<String, StateError> {
    serde_json::to_string(record).map_err(|_| StateError::Storage)
}
