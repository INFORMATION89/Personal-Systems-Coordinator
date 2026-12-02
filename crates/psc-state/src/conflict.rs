//! Device-local recovery and reporting for conflict copies.

use rusqlite::{Connection, params};

use crate::{StateError, SyncSession};

/// A durably chosen name for a conflict copy.
pub struct NewConflictCopy<'a> {
    /// Original app-relative path.
    pub path: &'a str,
    /// First candidate, including the original timestamp and extension.
    pub first_path: &'a str,
    /// Chosen app-relative path.
    pub copy_path: &'a str,
    /// Chosen numeric suffix, or one for an unnumbered name.
    pub suffix: u32,
    /// Hash of the staged version.
    pub content_hash: &'a str,
    /// Whether the copy must also be published remotely.
    pub outgoing: bool,
}

/// A conflict copy and its current recovery status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictCopy {
    /// Device-local database identifier.
    pub id: i64,
    /// Original app-relative path.
    pub path: String,
    /// First candidate, including the original timestamp and extension.
    pub first_path: String,
    /// Chosen app-relative path.
    pub copy_path: String,
    /// Chosen numeric suffix, or one for an unnumbered name.
    pub suffix: u32,
    /// Hash of the staged version.
    pub content_hash: String,
    /// Whether the copy must also be published remotely.
    pub outgoing: bool,
    /// Whether the bytes still await a durable copy.
    pub staged: bool,
    /// Remote revision of the durable copy awaiting its first common-base commit.
    pub copy_revision: Option<String>,
}

pub(crate) fn list_conflicts(connection: &Connection) -> Result<Vec<ConflictCopy>, StateError> {
    let mut statement = connection.prepare(
        "SELECT id, path, first_path, copy_path, suffix, content_hash, outgoing,
                    staged IS NOT NULL, copy_revision
             FROM conflict_copy ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(ConflictCopy {
            id: row.get(0)?,
            path: row.get(1)?,
            first_path: row.get(2)?,
            copy_path: row.get(3)?,
            suffix: row.get(4)?,
            content_hash: row.get(5)?,
            outgoing: row.get(6)?,
            staged: row.get(7)?,
            copy_revision: row.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl SyncSession<'_> {
    /// Return conflict records without loading the staged file contents.
    pub fn list_conflicts(&self) -> Result<Vec<ConflictCopy>, StateError> {
        list_conflicts(&self.state.connection)
    }

    /// Persist the name and bytes together before any destination is modified.
    pub fn stage_conflict_copy(
        &mut self,
        conflict: &NewConflictCopy<'_>,
        bytes: &[u8],
    ) -> Result<ConflictCopy, StateError> {
        self.state.connection.execute(
            "INSERT INTO conflict_copy (path, first_path, copy_path, suffix, content_hash, outgoing, staged)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                conflict.path,
                conflict.first_path,
                conflict.copy_path,
                conflict.suffix,
                conflict.content_hash,
                conflict.outgoing,
                bytes
            ],
        )?;
        Ok(ConflictCopy {
            id: self.state.connection.last_insert_rowid(),
            path: conflict.path.into(),
            first_path: conflict.first_path.into(),
            copy_path: conflict.copy_path.into(),
            suffix: conflict.suffix,
            content_hash: conflict.content_hash.into(),
            outgoing: conflict.outgoing,
            staged: true,
            copy_revision: None,
        })
    }

    /// Load the recoverable content for a pending conflict.
    pub fn staged_conflict_bytes(&self, conflict: &ConflictCopy) -> Result<Vec<u8>, StateError> {
        Ok(self.state.connection.query_row(
            "SELECT staged FROM conflict_copy WHERE id = ?1 AND copy_path = ?2",
            params![conflict.id, conflict.copy_path],
            |row| row.get(0),
        )?)
    }

    /// Persist a new candidate when another file took the recorded name.
    pub fn rename_staged_conflict(
        &mut self,
        conflict: &mut ConflictCopy,
        path: String,
        suffix: u32,
    ) -> Result<(), StateError> {
        let changed = self.state.connection.execute(
            "UPDATE conflict_copy SET copy_path = ?3, suffix = ?4
             WHERE id = ?1 AND copy_path = ?2 AND staged IS NOT NULL",
            params![conflict.id, conflict.copy_path, path, suffix],
        )?;
        if changed != 1 {
            return Err(StateError::PendingOperationChanged);
        }
        conflict.copy_path = path;
        conflict.suffix = suffix;
        Ok(())
    }

    /// Release a redundant payload and retain its shared revision through checkpoint recovery.
    pub fn finish_conflict_copy(
        &mut self,
        conflict: &ConflictCopy,
        copy_revision: Option<&str>,
    ) -> Result<(), StateError> {
        if conflict.outgoing != copy_revision.is_some() {
            return Err(StateError::PendingOperationChanged);
        }
        let changed = self.state.connection.execute(
            "UPDATE conflict_copy SET staged = NULL, copy_revision = ?3
             WHERE id = ?1 AND copy_path = ?2 AND staged IS NOT NULL",
            params![conflict.id, conflict.copy_path, copy_revision],
        )?;
        if changed != 1 {
            return Err(StateError::PendingOperationChanged);
        }
        Ok(())
    }
}
