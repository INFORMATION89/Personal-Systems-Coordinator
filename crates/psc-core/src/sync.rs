//! Provider-neutral file reconciliation and conflict preservation.

mod conflict;

pub use conflict::ConflictContext;

use conflict::Cycle;

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use psc_adapter::{AdapterError, StorageAdapter, StoredFile, WriteGuard};
use psc_state::{
    BaseEntry, ConflictCopy, IndexEntry, PathChange, Progress, StateError, SyncSession,
};
use sha2::{Digest, Sha256};

use crate::config::Settings;
use crate::error::PscError;
use crate::scanner::{ScanError, ScanPolicy, ScanResult, format_hash};

/// Failures before a sync cycle can publish progress.
#[derive(Debug, PartialEq, Eq)]
pub enum SyncError {
    /// Read or write failed on the selected remote route.
    Adapter(AdapterError),
    /// Device-local progress could not be read or committed.
    State(StateError),
    /// The app folder could not be observed.
    Scan(ScanError),
    /// A local file changed after the scan or a guarded install was unavailable.
    LocalChanged,
    /// An observed listing could not be used to reconcile paths safely.
    IncompleteListing,
    /// The installed content does not match the observed remote content.
    ContentMismatch,
    /// A configured transfer policy rejected the file.
    Rejected(PscError),
}

impl From<AdapterError> for SyncError {
    fn from(error: AdapterError) -> Self {
        Self::Adapter(error)
    }
}

impl From<StateError> for SyncError {
    fn from(error: StateError) -> Self {
        Self::State(error)
    }
}

impl From<ScanError> for SyncError {
    fn from(error: ScanError) -> Self {
        Self::Scan(error)
    }
}

/// Device-local content operations supplied by the host or offline runner.
pub trait LocalFiles {
    /// Observe the current eligible paths using the previous index.
    fn scan(
        &mut self,
        previous: &BTreeMap<String, IndexEntry>,
        settings: &Settings,
    ) -> Result<ScanResult, SyncError>;

    /// Read the current bytes of an eligible path, if present.
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, SyncError>;

    /// Verify the staged bytes against their incoming hash before publishing them.
    ///
    /// Require the expected destination hash (or absence) through durable installation.
    /// If the guard cannot be enforced or fails, preserve the destination and return
    /// an error. The engine publishes progress only after this operation succeeds.
    fn install(
        &mut self,
        path: &str,
        expected: Option<&str>,
        bytes: &[u8],
        incoming_hash: &str,
    ) -> Result<IndexEntry, SyncError>;
}

/// Calculate the portable content hash of user bytes.
pub fn content_hash(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format_hash(hasher)
}

/// Reconcile files with the sync lock held and commit their common progress.
///
/// The adapter is scoped to a single app folder. The cycle uses complete listings and
/// commits a checkpoint supplied by the adapter only after the file operations succeed.
pub async fn sync(
    session: &mut SyncSession<'_>,
    local: &mut impl LocalFiles,
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    context: ConflictContext<'_>,
) -> Result<(), SyncError> {
    let progress = reconcile(session, local, remote, settings, context).await?;
    session.commit_progress(&progress)?;
    Ok(())
}

/// Apply guarded file operations and prepare the progress to commit with the same lock.
///
/// The offline runner uses this boundary to simulate interruption before the state commit.
pub async fn reconcile(
    session: &mut SyncSession<'_>,
    local: &mut impl LocalFiles,
    remote: &mut impl StorageAdapter,
    settings: &Settings,
    context: ConflictContext<'_>,
) -> Result<Progress, SyncError> {
    let mut previous = session.snapshot()?;
    let policy = ScanPolicy::new(settings)?;
    let mut cycle = Cycle {
        session,
        local,
        remote,
        settings,
        context,
    };
    let recovered = cycle.recover().await?;
    let blocked: BTreeSet<_> = recovered
        .iter()
        .filter(|entry| !entry.outgoing || entry.staged)
        .flat_map(|entry| [entry.path.as_str(), entry.copy_path.as_str()])
        .collect();
    let recovered_bases = recover_copy_bases(&recovered, &mut previous.bases);
    let observed = cycle.local.scan(&previous.index, settings)?;
    let listed = cycle.remote.list().await?;
    if !listed.complete {
        return Err(SyncError::IncompleteListing);
    }

    let mut revisions = BTreeMap::new();
    for file in &listed.files {
        if policy.accepts(&file.path)
            && revisions
                .insert(file.path.as_str(), file.revision.as_str())
                .is_some_and(|prior| prior != file.revision)
        {
            return Err(SyncError::IncompleteListing);
        }
    }
    let deferred: BTreeSet<_> = observed.deferred.iter().map(String::as_str).collect();
    let paths: BTreeSet<_> = observed
        .index
        .keys()
        .map(String::as_str)
        .chain(revisions.keys().copied())
        .filter(|path| policy.accepts(path) && !deferred.contains(path) && !blocked.contains(*path))
        .collect();
    let mut progress = Progress {
        index: Vec::new(),
        bases: recovered_bases,
        checkpoint: listed.checkpoint.or(previous.checkpoint),
    };
    let mut uploads = Vec::new();
    let mut downloads = Vec::new();
    let mut conflicts = Vec::new();
    for path in paths {
        let local_entry = observed.index.get(path);
        let base = previous.bases.get(path);
        let remote_file = match (revisions.get(path), base) {
            (None, _) => None,
            (Some(&revision), Some(base)) if revision == base.revision => Some(ObservedRemote {
                entry: base.clone(),
                bytes: None,
            }),
            (Some(_), _) => cycle.remote.get(path).await?.map(ObservedRemote::from),
        };
        match classify(local_entry, remote_file, base) {
            Change::Common(local, remote) => record(&mut progress, path, local, remote),
            Change::Download { expected, file } => downloads.push((path, expected, file)),
            Change::Upload { local, revision } => {
                check_size(path, local.size_bytes, settings.max_file_size_bytes)?;
                uploads.push(Upload {
                    path,
                    entry: local,
                    revision,
                    base,
                });
            }
            Change::Conflict(entry) => conflicts.push((path, entry)),
            Change::Deferred => {}
        }
    }

    for (path, expected, file) in downloads {
        if let Some((local, remote)) = cycle.download(path, expected, file).await? {
            record(&mut progress, path, &local, remote);
        }
    }
    for (path, entry) in conflicts {
        if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
            record(&mut progress, path, &local, remote);
        }
    }
    for pending in uploads {
        upload(&mut cycle, &mut progress, pending).await?;
    }
    // Copies published in this cycle were absent from the scan. Record their
    // shared versions too, with any newer per-path changes taking precedence.
    let mut new_copy_bases =
        recover_copy_bases(&cycle.session.list_conflicts()?, &mut previous.bases);
    new_copy_bases.append(&mut progress.bases);
    progress.bases = new_copy_bases;
    Ok(progress)
}

fn recover_copy_bases(
    conflicts: &[ConflictCopy],
    known: &mut BTreeMap<String, BaseEntry>,
) -> Vec<PathChange<BaseEntry>> {
    let mut changes = Vec::new();
    for conflict in conflicts {
        if let Some(revision) = &conflict.copy_revision
            && let Entry::Vacant(slot) = known.entry(conflict.copy_path.clone())
        {
            let entry = BaseEntry {
                content_hash: conflict.content_hash.clone(),
                revision: revision.clone(),
            };
            slot.insert(entry.clone());
            changes.push(PathChange::Set {
                path: conflict.copy_path.clone(),
                entry,
            });
        }
    }
    changes
}

struct ObservedRemote {
    entry: BaseEntry,
    bytes: Option<Vec<u8>>,
}

impl From<StoredFile> for ObservedRemote {
    fn from(file: StoredFile) -> Self {
        Self {
            entry: BaseEntry {
                content_hash: content_hash(&file.bytes),
                revision: file.revision,
            },
            bytes: Some(file.bytes),
        }
    }
}

enum Change<'a> {
    Common(&'a IndexEntry, BaseEntry),
    Download {
        expected: Option<&'a str>,
        file: ObservedRemote,
    },
    Upload {
        local: &'a IndexEntry,
        revision: Option<String>,
    },
    Conflict(&'a IndexEntry),
    Deferred,
}

fn classify<'a>(
    local: Option<&'a IndexEntry>,
    remote: Option<ObservedRemote>,
    base: Option<&BaseEntry>,
) -> Change<'a> {
    match (local, remote, base) {
        (Some(local), Some(remote), _) if local.content_hash == remote.entry.content_hash => {
            Change::Common(local, remote.entry)
        }
        (Some(local), Some(file), Some(base)) if local.content_hash == base.content_hash => {
            Change::Download {
                expected: Some(&local.content_hash),
                file,
            }
        }
        (Some(local), Some(remote), Some(base))
            if remote.entry.content_hash == base.content_hash =>
        {
            Change::Upload {
                local,
                revision: Some(remote.entry.revision),
            }
        }
        (Some(local), Some(_), _) => Change::Conflict(local),
        (None, Some(file), None) => Change::Download {
            expected: None,
            file,
        },
        (Some(local), None, None) => Change::Upload {
            local,
            revision: None,
        },
        _ => Change::Deferred,
    }
}

struct Upload<'a> {
    path: &'a str,
    entry: &'a IndexEntry,
    revision: Option<String>,
    base: Option<&'a BaseEntry>,
}

async fn upload(
    cycle: &mut Cycle<'_, '_, impl LocalFiles, impl StorageAdapter>,
    progress: &mut Progress,
    pending: Upload<'_>,
) -> Result<(), SyncError> {
    let Upload {
        path,
        entry,
        mut revision,
        base,
    } = pending;
    if !cycle.remote.capabilities().conditional_write {
        return Err(AdapterError::PreconditionFailed.into());
    }
    let mut retries = cycle.settings.max_retries;
    loop {
        let bytes = cycle.local.read(path)?.ok_or(SyncError::LocalChanged)?;
        check_size(path, bytes.len() as u64, cycle.settings.max_file_size_bytes)?;
        if content_hash(&bytes) != entry.content_hash {
            return Err(SyncError::LocalChanged);
        }
        let guard = revision
            .as_deref()
            .map_or(WriteGuard::Missing, WriteGuard::Match);
        match cycle.remote.put(path, bytes, guard).await {
            Ok(revision) => {
                record(
                    progress,
                    path,
                    entry,
                    BaseEntry {
                        content_hash: entry.content_hash.clone(),
                        revision,
                    },
                );
                return Ok(());
            }
            Err(AdapterError::PreconditionFailed) => {}
            Err(other) => return Err(other.into()),
        }
        let fresh = cycle.remote.get(path).await?.map(ObservedRemote::from);
        match classify(Some(entry), fresh, base) {
            Change::Common(local, remote) => {
                record(progress, path, local, remote);
                return Ok(());
            }
            Change::Download { expected, file } => {
                if let Some((local, remote)) = cycle.download(path, expected, file).await? {
                    record(progress, path, &local, remote);
                }
                return Ok(());
            }
            Change::Conflict(entry) => {
                if let Some((local, remote)) = cycle.outgoing(path, entry).await? {
                    record(progress, path, &local, remote);
                }
                return Ok(());
            }
            Change::Upload {
                revision: fresh, ..
            } if retries > 0 => {
                retries -= 1;
                revision = fresh;
            }
            _ => return Err(AdapterError::PreconditionFailed.into()),
        }
    }
}

fn check_size(path: &str, size_bytes: u64, max_bytes: u64) -> Result<(), SyncError> {
    if size_bytes > max_bytes {
        return Err(SyncError::Rejected(PscError::FileTooLarge {
            path: path.into(),
            size_bytes,
            max_bytes,
        }));
    }
    Ok(())
}

fn record(progress: &mut Progress, path: &str, local: &IndexEntry, remote: BaseEntry) {
    progress.index.push(PathChange::Set {
        path: path.into(),
        entry: local.clone(),
    });
    progress.bases.push(PathChange::Set {
        path: path.into(),
        entry: remote,
    });
}
