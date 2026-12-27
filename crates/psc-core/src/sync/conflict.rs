//! Durable recovery of outgoing and incoming conflict copies.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use psc_adapter::{AdapterError, Applied, Change, StorageAdapter, WriteGuard};
use psc_state::{BaseEntry, ConflictCopy, IndexEntry, NewConflictCopy, SyncSession};
use time::{OffsetDateTime, UtcOffset};

use super::report::{BatchProgress, Control};
use super::{LocalFiles, ObservedRemote, SyncError, SyncReport, check_size, content_hash};
use crate::config::{CONFLICT_TIMESTAMP_FORMAT, Settings};
use crate::error::PscError;
use crate::scanner::ScanPolicy;

/// Host information used to name new conflict copies.
#[derive(Clone, Copy)]
pub struct ConflictContext<'a> {
    /// Human-readable label of this device.
    pub device_label: &'a str,
    /// Current time from the host clock. Only new names use it.
    pub now: OffsetDateTime,
}

pub(super) struct Cycle<'a, 'state, L, R> {
    pub(super) session: &'a mut SyncSession<'state>,
    pub(super) local: &'a mut L,
    pub(super) remote: &'a mut R,
    pub(super) settings: &'a Settings,
    pub(super) context: ConflictContext<'a>,
    pub(super) control: &'a Control<'a>,
    pub(super) report: &'a mut SyncReport,
    pub(super) batch: Option<&'a mut BatchProgress>,
    /// Set when something left out can succeed in a later cycle.
    pub(super) retry_later: &'a mut bool,
}

impl<L: LocalFiles, R: StorageAdapter> Cycle<'_, '_, L, R> {
    pub(super) fn check(&self) -> Result<(), SyncError> {
        self.control.check()
    }

    pub(super) async fn recover(&mut self) -> Result<Vec<ConflictCopy>, SyncError> {
        let mut conflicts = self.session.list_conflicts()?;
        // An outgoing retry can also record a guarded download. Process existing
        // incoming records first so the outgoing retry can reuse them safely.
        conflicts.sort_by_key(|entry| entry.outgoing);
        let policy = ScanPolicy::new(self.settings)?;
        for mut entry in conflicts {
            self.check()?;
            // A copy of a file these settings no longer sync waits, staged, until
            // they do again. Trying it now would fail every sync.
            if !entry.staged || !policy.accepts(&entry.path) || !policy.accepts(&entry.copy_path) {
                continue;
            }
            let bytes = self.session.staged_conflict_bytes(&entry)?;
            if content_hash(&bytes) != entry.content_hash {
                return Err(SyncError::ContentMismatch);
            }
            if entry.outgoing {
                self.publish_outgoing(&mut entry, &bytes).await?;
            } else {
                self.install_copy(&mut entry, &bytes).await?;
            }
        }
        Ok(self.session.list_conflicts()?)
    }

    pub(super) async fn outgoing(
        &mut self,
        path: &str,
        local: &IndexEntry,
    ) -> Result<Option<(IndexEntry, BaseEntry)>, SyncError> {
        self.check()?;
        let bytes = self.local.read(path)?.ok_or(SyncError::LocalChanged)?;
        if content_hash(&bytes) != local.content_hash {
            return Err(SyncError::LocalChanged);
        }
        let mut conflict = self.stage(path, &bytes, &local.content_hash, true)?;
        self.publish_outgoing(&mut conflict, &bytes).await
    }

    pub(super) async fn download(
        &mut self,
        path: &str,
        expected: Option<&str>,
        file: ObservedRemote,
    ) -> Result<Option<(IndexEntry, BaseEntry)>, SyncError> {
        self.check()?;
        let bytes = file.bytes.ok_or(SyncError::ContentMismatch)?;
        check_size(path, bytes.len() as u64, self.settings.max_file_size_bytes)?;
        let hash = &file.entry.content_hash;
        match self.local.install(path, expected, &bytes, hash) {
            Ok(installed) if installed.content_hash == *hash => {
                self.report.downloaded += 1;
                Ok(Some((installed, file.entry)))
            }
            Ok(_) => Err(SyncError::ContentMismatch),
            // Windows also refuses a new file whose name differs from an existing one
            // only in capitalisation.
            Err(error)
                if matches!(error, SyncError::LocalChanged)
                    || (cfg!(windows)
                        && matches!(
                            error,
                            SyncError::Adapter(AdapterError::PreconditionFailed)
                        )) =>
            {
                let mut conflict = self.stage(path, &bytes, hash, false)?;
                self.install_copy(&mut conflict, &bytes).await?;
                *self.retry_later = true;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn stage(
        &mut self,
        path: &str,
        bytes: &[u8],
        hash: &str,
        outgoing: bool,
    ) -> Result<ConflictCopy, SyncError> {
        check_size(path, bytes.len() as u64, self.settings.max_file_size_bytes)?;
        if let Some(existing) = self.session.list_conflicts()?.into_iter().find(|entry| {
            entry.path == path
                && entry.content_hash == hash
                && entry.outgoing == outgoing
                && (entry.staged || !entry.outgoing)
        }) {
            return Ok(existing);
        }
        let first = first_name(path, self.settings, self.context)?;
        // Persist the bytes and a candidate before probing either destination.
        // Even an unavailable provider or local folder leaves a recoverable edit.
        let (copy_path, suffix) = self.unreserved_name(&first, 1)?;
        Ok(self.session.stage_conflict_copy(
            &NewConflictCopy {
                path,
                first_path: &first,
                copy_path: &copy_path,
                suffix,
                content_hash: hash,
                outgoing,
            },
            bytes,
        )?)
    }

    fn unreserved_name(&self, first: &str, mut suffix: u32) -> Result<(String, u32), SyncError> {
        let reserved: BTreeSet<_> = self
            .session
            .list_conflicts()?
            .into_iter()
            .map(|entry| entry.copy_path)
            .collect();
        loop {
            let path = numbered_name(first, suffix)?;
            if !reserved.contains(&path) {
                return Ok((path, suffix));
            }
            suffix = next_suffix(suffix)?;
        }
    }

    fn choose_another_name(&mut self, entry: &mut ConflictCopy) -> Result<(), SyncError> {
        let (path, suffix) = self.unreserved_name(&entry.first_path, next_suffix(entry.suffix)?)?;
        self.session.rename_staged_conflict(entry, path, suffix)?;
        Ok(())
    }

    async fn publish_outgoing(
        &mut self,
        entry: &mut ConflictCopy,
        bytes: &[u8],
    ) -> Result<Option<(IndexEntry, BaseEntry)>, SyncError> {
        check_size(
            &entry.path,
            bytes.len() as u64,
            self.settings.max_file_size_bytes,
        )?;
        let mut retries = self.settings.max_retries;
        let copy_revision = loop {
            self.check()?;
            let Some(revision) = self.share_copy(entry, bytes, &mut retries).await? else {
                continue;
            };
            match self.write_local_copy(entry, bytes)? {
                CopyState::Present => break revision,
                CopyState::Occupied => self.choose_another_name(entry)?,
                CopyState::Staged => {
                    *self.retry_later = true;
                    return Ok(None);
                }
            }
        };

        // The outgoing version is now available locally and remotely.
        let original = self.refresh_original(entry).await?;
        if let Some(batch) = &mut self.batch {
            entry.copy_revision = Some(copy_revision);
            batch.outgoing_conflicts.push(entry.clone());
        } else {
            self.session
                .finish_conflict_copy(entry, Some(&copy_revision))?;
        }
        Ok(original)
    }

    /// Make the outgoing bytes available remotely under the reserved name.
    /// `None` means try again, possibly under a new name.
    async fn share_copy(
        &mut self,
        entry: &mut ConflictCopy,
        bytes: &[u8],
        retries: &mut u32,
    ) -> Result<Option<String>, SyncError> {
        let existing = self.local.read(&entry.copy_path)?;
        if existing
            .as_ref()
            .is_some_and(|bytes| content_hash(bytes) != entry.content_hash)
        {
            self.choose_another_name(entry)?;
            return Ok(None);
        }
        let has_staged_local_copy = self.batch.is_some() && existing.is_some();
        let occupant = if let Some(occupant) = self.remote.get(&entry.copy_path).await? {
            occupant
        } else {
            self.check()?;
            let change = Change::put(&entry.copy_path, bytes.to_vec(), WriteGuard::Missing);
            match self.remote.apply(change).await.and_then(Applied::revision) {
                Ok(revision) => {
                    self.report.uploaded += 1;
                    return Ok(Some(revision));
                }
                Err(AdapterError::PreconditionFailed) => {}
                Err(error) => return Err(error.into()),
            }
            match self.remote.get(&entry.copy_path).await? {
                Some(occupant) => occupant,
                None if *retries > 0 => {
                    *retries -= 1;
                    return Ok(None);
                }
                None => return Err(AdapterError::PreconditionFailed.into()),
            }
        };
        if content_hash(&occupant.bytes) == entry.content_hash {
            return Ok(Some(occupant.revision));
        }
        if has_staged_local_copy {
            self.restore_occupied_copy(entry, occupant).await?;
        }
        self.choose_another_name(entry)?;
        Ok(None)
    }

    /// Re-read the original so a later workspace edit is not replaced by a stale download.
    async fn refresh_original(
        &mut self,
        entry: &ConflictCopy,
    ) -> Result<Option<(IndexEntry, BaseEntry)>, SyncError> {
        let Some(remote) = self.remote.get(&entry.path).await? else {
            return Ok(None);
        };
        let file = ObservedRemote::from(remote);
        if file.entry.content_hash == entry.content_hash {
            return Ok(None);
        }
        let current = self.local.read(&entry.path)?;
        let hash = current.as_deref().map(content_hash);
        if hash.as_deref() == Some(file.entry.content_hash.as_str()) {
            return Ok(None);
        }
        self.download(&entry.path, Some(&entry.content_hash), file)
            .await
    }

    async fn restore_occupied_copy(
        &mut self,
        entry: &ConflictCopy,
        remote: psc_adapter::StoredFile,
    ) -> Result<(), SyncError> {
        // A rejected batch can leave this attempt's copy installed locally. The outgoing
        // bytes are still in SQLite. Restore the winner under the byte guard before
        // reserving another name, so a restart cannot mistake the old copy for a new edit.
        self.download(
            &entry.copy_path,
            Some(&entry.content_hash),
            ObservedRemote::from(remote),
        )
        .await?;
        Ok(())
    }

    async fn install_copy(
        &mut self,
        entry: &mut ConflictCopy,
        bytes: &[u8],
    ) -> Result<(), SyncError> {
        if !entry.staged {
            return Ok(());
        }
        check_size(
            &entry.path,
            bytes.len() as u64,
            self.settings.max_file_size_bytes,
        )?;
        loop {
            self.check()?;
            if self.local.read(&entry.copy_path)?.is_none()
                && self.remote.get(&entry.copy_path).await?.is_some()
            {
                self.choose_another_name(entry)?;
                continue;
            }
            match self.write_local_copy(entry, bytes)? {
                CopyState::Present => {
                    self.session.finish_conflict_copy(entry, None)?;
                    return Ok(());
                }
                CopyState::Occupied => self.choose_another_name(entry)?,
                CopyState::Staged => {
                    *self.retry_later = true;
                    return Ok(());
                }
            }
        }
    }

    fn write_local_copy(
        &mut self,
        entry: &ConflictCopy,
        bytes: &[u8],
    ) -> Result<CopyState, SyncError> {
        self.check()?;
        if let Some(existing) = self.local.read(&entry.copy_path)? {
            return Ok(copy_state(&existing, &entry.content_hash));
        }
        match self
            .local
            .install(&entry.copy_path, None, bytes, &entry.content_hash)
        {
            Ok(installed) if installed.content_hash == entry.content_hash => Ok(CopyState::Present),
            Ok(_) => Err(SyncError::ContentMismatch),
            Err(SyncError::LocalChanged) => Ok(self
                .local
                .read(&entry.copy_path)?
                .map_or(CopyState::Staged, |existing| {
                    copy_state(&existing, &entry.content_hash)
                })),
            Err(error) => Err(error),
        }
    }
}

enum CopyState {
    Present,
    Occupied,
    Staged,
}

fn copy_state(bytes: &[u8], hash: &str) -> CopyState {
    if content_hash(bytes) == hash {
        CopyState::Present
    } else {
        CopyState::Occupied
    }
}

fn first_name(
    path: &str,
    settings: &Settings,
    context: ConflictContext<'_>,
) -> Result<String, SyncError> {
    if settings.conflict_timestamp_format != CONFLICT_TIMESTAMP_FORMAT {
        return Err(SyncError::Rejected(PscError::InvalidConfig {
            field: String::from("conflict_timestamp_format"),
        }));
    }
    let (stem, extension) = path.rsplit_once('.').ok_or(AdapterError::Storage)?;
    let label = escaped_label(context.device_label);
    let utc = context.now.to_offset(UtcOffset::UTC);
    let stamp = format!(
        "{:04}-{:02}-{:02} {:02}{:02}",
        utc.year(),
        u8::from(utc.month()),
        utc.day(),
        utc.hour(),
        utc.minute(),
    );
    Ok(copy_name(stem, &label, &stamp, extension))
}

fn copy_name(stem: &str, label: &str, stamp: &str, extension: &str) -> String {
    format!("{stem} (conflict {label} {stamp}).{extension}")
}

/// Whether PSC could have named `path` as a conflict copy of `original`,
/// or as a copy of such a copy.
pub(crate) fn is_conflict_copy(path: &str, original: &str) -> bool {
    let Some((stem, extension)) = original.rsplit_once('.') else {
        return false;
    };
    path.rsplit_once('.')
        .filter(|(_, found)| *found == extension)
        .is_some_and(|(copy, _)| names_copy(copy, stem, extension))
}

fn names_copy(copy: &str, stem: &str, extension: &str) -> bool {
    copy.match_indices(" (conflict ").any(|(at, marker)| {
        let base = &copy[..at];
        (base == stem || names_copy(base, stem, extension))
            && copy[at + marker.len()..]
                .strip_suffix(')')
                .is_some_and(|inner| rebuilds(copy, base, inner, extension))
    })
}

/// Read the label, time and number out of `inner`, then ask the naming functions
/// whether they produce this exact name from them.
fn rebuilds(copy: &str, base: &str, inner: &str, extension: &str) -> bool {
    let (inner, suffix) = match inner.rsplit_once(' ') {
        Some((rest, last)) if ends_with_date_and_time(rest) => match last.parse() {
            Ok(number) if number > 1 => (rest, number),
            _ => return false,
        },
        _ => (inner, 1),
    };
    let Some((label, stamp)) = split_stamp(inner) else {
        return false;
    };
    let plain = escaped_label(&label.replace('%', "")) == label.replace('%', "");
    let first = copy_name(base, label, stamp, extension);
    plain && numbered_name(&first, suffix).is_ok_and(|name| name == format!("{copy}.{extension}"))
}

fn ends_with_date_and_time(text: &str) -> bool {
    split_stamp(text).is_some()
}

/// Split "label YYYY-MM-DD HHMM" into the label and the time.
fn split_stamp(text: &str) -> Option<(&str, &str)> {
    let at = text.len().checked_sub(CONFLICT_TIMESTAMP_FORMAT.len())?;
    let (head, stamp) = (text.get(..at)?, text.get(at..)?);
    let shaped = stamp
        .bytes()
        .zip(CONFLICT_TIMESTAMP_FORMAT.bytes())
        .all(|(found, expected)| match expected {
            b'-' | b' ' => found == expected,
            _ => found.is_ascii_digit(),
        });
    head.strip_suffix(' ')
        .filter(|label| shaped && !label.is_empty())
        .map(|label| (label, stamp))
}

fn escaped_label(label: &str) -> String {
    let mut escaped = String::with_capacity(label.len());
    for character in label.chars() {
        if character.is_ascii_control()
            || matches!(
                character,
                '%' | '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            )
        {
            // Formatting into a String is infallible.
            let _ = write!(escaped, "%{:02X}", u32::from(character));
        } else {
            escaped.push(character);
        }
    }
    escaped
}

fn numbered_name(first: &str, suffix: u32) -> Result<String, SyncError> {
    if suffix == 1 {
        return Ok(first.into());
    }
    let (stem, extension) = first.rsplit_once(").").ok_or(AdapterError::Storage)?;
    Ok(format!("{stem} {suffix}).{extension}"))
}

fn next_suffix(suffix: u32) -> Result<u32, SyncError> {
    suffix.checked_add(1).ok_or(AdapterError::Storage.into())
}
