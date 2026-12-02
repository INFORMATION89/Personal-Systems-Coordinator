//! Device-state inspection for the standalone command-line tool.

use std::path::Path;

use psc_state::{StateError, StateInspection};
use serde_json::{Value, json};

/// Return persisted route and last completed sync time.
pub fn status(path: &Path) -> Result<Value, StateError> {
    let status = StateInspection::open(path)?.status()?;
    Ok(json!({
        "route": status.route,
        "last_sync_at": status.last_sync_at,
    }))
}

/// Return original and copy paths for recorded conflicts.
pub fn conflicts(path: &Path) -> Result<Value, StateError> {
    let conflicts = StateInspection::open(path)?.conflicts()?;
    Ok(Value::Array(
        conflicts
            .into_iter()
            .map(|conflict| {
                json!({
                    "path": conflict.path,
                    "copy_path": conflict.copy_path,
                    "pending": conflict.staged,
                })
            })
            .collect(),
    ))
}
