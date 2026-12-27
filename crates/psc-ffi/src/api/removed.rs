//! The list of notes a sync removed from this device.

use psc_adapter::AdapterError;
use psc_core::sync::content_hash;
use psc_folder::{DeviceFolder, FolderPlatform, RemovalRecord};

use super::PscError;

/// A note a sync removed from this device, whose bytes PSC still keeps.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RemovedNote {
    /// Opaque handle for reading or forgetting this note.
    pub id: String,
    /// App-relative path the note had.
    pub path: String,
    /// UTC removal time in RFC 3339 format.
    pub removed_at: String,
    /// Device that removed it.
    pub device_id: String,
}

pub(super) fn list<P: FolderPlatform>(
    store: &DeviceFolder<P>,
) -> Result<Vec<RemovedNote>, PscError> {
    let mut notes = Vec::new();
    for (id, record) in store.removal_records()? {
        if kept(store, &id, &record)?.is_some() {
            notes.push(RemovedNote {
                id,
                path: record.path,
                removed_at: record.removed_at,
                device_id: record.device_id,
            });
        }
    }
    notes.sort_by(|a, b| (&b.removed_at, &a.path, &a.id).cmp(&(&a.removed_at, &b.path, &b.id)));
    Ok(notes)
}

pub(super) fn read<P: FolderPlatform>(
    store: &DeviceFolder<P>,
    id: &str,
) -> Result<Option<Vec<u8>>, PscError> {
    match store
        .removal_records()?
        .iter()
        .find(|(known, _)| known == id)
    {
        Some((id, record)) => kept(store, id, record),
        None => Ok(None),
    }
}

/// The kept bytes, unless they are gone, changed, or still in place.
fn kept<P: FolderPlatform>(
    store: &DeviceFolder<P>,
    id: &str,
    record: &RemovalRecord,
) -> Result<Option<Vec<u8>>, PscError> {
    let matches = |bytes: &[u8]| content_hash(bytes) == record.content_hash;
    let Some(copy) = store.removed_copy(id)?.filter(|copy| matches(&copy.bytes)) else {
        return Ok(None);
    };
    // An interrupted removal or a restore can leave the same bytes at the path.
    let in_place = match store.read(&record.path) {
        Ok(file) => file.is_some_and(|file| matches(&file.bytes)),
        Err(
            AdapterError::FileTooLarge { .. }
            | AdapterError::PermissionDenied
            | AdapterError::Unavailable
            | AdapterError::PreconditionFailed,
        ) => false,
        Err(error) => return Err(error.into()),
    };
    Ok((!in_place).then_some(copy.bytes))
}
