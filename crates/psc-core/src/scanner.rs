//! Read-only local scanning and conservative rename detection.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
#[cfg(unix)]
use std::fs::File;
use std::io;
#[cfg(unix)]
use std::io::Read;
use std::path::Path;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use psc_state::IndexEntry;
#[cfg(unix)]
use rustix::fd::{AsFd, BorrowedFd};
#[cfg(unix)]
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat, fstat, open, openat, statat};
#[cfg(unix)]
use rustix::io::Errno;
use sha2::{Digest, Sha256};

use crate::config::{SHA256_ALGORITHM, Settings, valid_extra_file_path, valid_extra_folder_path};
use crate::sync::is_conflict_copy;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{index_local_path, scan_local};

const HASH_READ_BUFFER_BYTES: usize = 8192;
#[cfg(unix)]
const NANOS_PER_SECOND: i128 = 1_000_000_000;
#[cfg(unix)]
const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

/// Why the scanner could not produce a complete observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanError {
    /// The configured ignore globs or hash algorithm are invalid.
    InvalidConfig(&'static str),
    /// Reading the local folder or file metadata failed.
    Storage,
    /// A file changed while it was being scanned. Discard this scan and retry.
    SourceChanged,
}

impl fmt::Display for ScanError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = match self {
            Self::InvalidConfig(_) => "invalid_config",
            Self::Storage => "storage_error",
            Self::SourceChanged => "source_changed",
        };
        output.write_str(code)
    }
}

impl std::error::Error for ScanError {}

impl From<io::Error> for ScanError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::WouldBlock => Self::SourceChanged,
            _ => Self::Storage,
        }
    }
}

#[cfg(unix)]
impl From<Errno> for ScanError {
    fn from(error: Errno) -> Self {
        io::Error::from(error).into()
    }
}

/// A unique pair of paths with identical bytes, eligible for a guarded move.
#[derive(Debug, PartialEq, Eq)]
pub struct RenameCandidate {
    /// Previously indexed path now absent.
    pub from: String,
    /// Newly observed path with the same hash.
    pub to: String,
}

/// Observations from one scan of the app's local folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    /// Observed eligible files and their new index entries.
    pub index: BTreeMap<String, IndexEntry>,
    /// Eligible files absent from the previous index.
    pub added: Vec<String>,
    /// Previously indexed files with a different content hash.
    pub modified: Vec<String>,
    /// Previously indexed eligible paths absent from this scan.
    ///
    /// The sync engine still needs to classify these against the common base
    /// and remote state before taking any action.
    pub missing: Vec<String>,
    /// Previously indexed paths excluded from this scan. Preserve their state.
    pub deferred: Vec<String>,
    /// Unambiguous rename candidates, also listed in added and missing.
    pub renames: Vec<RenameCandidate>,
    /// Regular file paths with extensions outside the allowlist.
    pub unsupported: Vec<String>,
    /// Count of links, special files, and entries with nonportable names.
    pub skipped_entries: usize,
}

/// Scan the host-selected app folder using the configured file rules.
///
/// The scan neither writes files nor advances the persisted index. An I/O
/// failure produces no partial result. Symlinks inside the root are skipped.
#[cfg(unix)]
pub fn scan_local(
    root: &Path,
    previous: &BTreeMap<String, IndexEntry>,
    settings: &Settings,
) -> Result<ScanResult, ScanError> {
    let policy = ScanPolicy::new(settings)?;
    let root = open(root, DIRECTORY_FLAGS, Mode::empty()).map_err(|_| ScanError::Storage)?;
    let mut directories = vec![Directory {
        path: String::new(),
        entries: Dir::new(root)?,
    }];
    let mut result = ScanResult::default();
    let mut excluded = BTreeSet::new();

    while let Some(directory) = directories.last_mut() {
        let Some(entry) = directory.entries.next() else {
            directories.pop();
            continue;
        };
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let Ok(name) = name.to_str() else {
            result.skipped_entries += 1;
            continue;
        };
        if !portable_name(name) {
            result.skipped_entries += 1;
            continue;
        };
        let path = if directory.path.is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", directory.path)
        };
        if policy.ignored.is_match(name) {
            excluded.insert(path);
            continue;
        }
        let parent = directory.entries.fd()?;
        let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let kind = FileType::from_raw_mode(stat.st_mode);
        if kind.is_dir() {
            let entries = open_child(parent, name)?;
            directories.push(Directory { path, entries });
        } else if !kind.is_file() {
            excluded.insert(path);
            result.skipped_entries += 1;
        } else if !policy.supports(&path) {
            excluded.insert(path.clone());
            result.unsupported.push(path);
        } else {
            let prior = previous.get(&path);
            let observed = index_file(parent, name, stat, prior)?;
            record_file(&mut result, path, prior, observed);
        }
    }

    classify_absent(&mut result, previous, &policy, &excluded);
    result.added.sort_unstable();
    result.modified.sort_unstable();
    result.unsupported.sort_unstable();
    result.renames = rename_candidates(&result.added, &result.missing, &result.index, previous);
    Ok(result)
}

#[cfg(unix)]
fn open_child(parent: impl std::os::fd::AsFd, name: &str) -> Result<Dir, ScanError> {
    let flags = DIRECTORY_FLAGS | OFlags::NOFOLLOW;
    let child = openat(parent, name, flags, Mode::empty())?;
    Ok(Dir::new(child)?)
}

fn record_file(
    result: &mut ScanResult,
    path: String,
    prior: Option<&IndexEntry>,
    observed: IndexEntry,
) {
    if let Some(prior) = prior {
        if prior.content_hash != observed.content_hash {
            result.modified.push(path.clone());
        }
    } else {
        result.added.push(path.clone());
    }
    result.index.insert(path, observed);
}

/// Separate previously indexed paths that disappeared from those merely excluded now.
fn classify_absent(
    result: &mut ScanResult,
    previous: &BTreeMap<String, IndexEntry>,
    policy: &ScanPolicy<'_>,
    excluded: &BTreeSet<String>,
) {
    for path in previous
        .keys()
        .filter(|path| !result.index.contains_key(*path))
    {
        if policy.accepts(path) && !is_excluded(path, excluded) {
            result.missing.push(path.clone());
        } else {
            result.deferred.push(path.clone());
        }
    }
}

#[cfg(unix)]
struct Directory {
    path: String,
    entries: Dir,
}

/// Read the index entry of one eligible app-relative file without following symlinks.
#[cfg(unix)]
pub fn index_local_path(
    root: &Path,
    path: &str,
    settings: &Settings,
) -> Result<IndexEntry, ScanError> {
    if !ScanPolicy::new(settings)?.accepts(path) {
        return Err(ScanError::SourceChanged);
    }
    let mut parent = open(root, DIRECTORY_FLAGS | OFlags::NOFOLLOW, Mode::empty())?;
    let mut components = path.split('/').peekable();
    while let Some(name) = components.next() {
        if components.peek().is_none() {
            let stat = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
            return index_file(parent.as_fd(), name, stat, None);
        }
        parent = openat(
            &parent,
            name,
            DIRECTORY_FLAGS | OFlags::NOFOLLOW,
            Mode::empty(),
        )?;
    }
    Err(ScanError::SourceChanged)
}

pub(crate) struct ScanPolicy<'a> {
    ignored: GlobSet,
    extensions: &'a [String],
    extra: Option<&'a str>,
    settings: &'a Settings,
}

impl<'a> ScanPolicy<'a> {
    pub(crate) fn new(settings: &'a Settings) -> Result<Self, ScanError> {
        if settings.hash_algorithm != SHA256_ALGORITHM {
            return Err(ScanError::InvalidConfig("hash_algorithm"));
        }
        let mut globs = GlobSetBuilder::new();
        for pattern in &settings.ignored_names {
            let glob = GlobBuilder::new(pattern)
                .literal_separator(true)
                .backslash_escape(true)
                .build()
                .map_err(|_| ScanError::InvalidConfig("ignored_names"))?;
            globs.add(glob);
        }
        if settings
            .extra_folder_path
            .as_deref()
            .is_some_and(|path| !valid_extra_folder_path(path))
        {
            return Err(ScanError::InvalidConfig("extra_folder_path"));
        }
        Ok(Self {
            settings,
            ignored: globs
                .build()
                .map_err(|_| ScanError::InvalidConfig("ignored_names"))?,
            extensions: &settings.allowed_extensions,
            extra: match settings.extra_file_path.as_deref() {
                Some(path) if !valid_extra_file_path(path) => {
                    return Err(ScanError::InvalidConfig("extra_file_path"));
                }
                path => path,
            },
        })
    }

    /// Whether the app-relative path is of a kind this app syncs.
    fn supports(&self, path: &str) -> bool {
        self.extra
            .is_some_and(|extra| path == extra || is_conflict_copy(path, extra))
            || self.settings.in_extra_folder(path)
            || self.allows_extension(path)
    }

    fn allows_extension(&self, path: &str) -> bool {
        let Some(extension) = Path::new(path)
            .extension()
            .and_then(|extension| extension.to_str())
        else {
            return false;
        };
        self.extensions.iter().any(|allowed| {
            allowed
                .strip_prefix('.')
                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
        })
    }

    pub(crate) fn accepts(&self, path: &str) -> bool {
        path.split('/')
            .all(|name| portable_name(name) && !self.ignored.is_match(name))
            && self.supports(path)
    }
}

fn portable_name(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['\\', ':', '\0'])
}

pub(crate) fn is_excluded(path: &str, excluded: &BTreeSet<String>) -> bool {
    excluded.contains(path)
        || path
            .match_indices('/')
            .any(|(index, _)| excluded.contains(&path[..index]))
}

#[cfg(unix)]
#[derive(PartialEq, Eq)]
struct FileStamp {
    size: u64,
    modified_at_ns: i64,
    device: i128,
    inode: u64,
}

#[cfg(unix)]
impl FileStamp {
    fn from_stat(stat: Stat) -> Result<Self, ScanError> {
        if !FileType::from_raw_mode(stat.st_mode).is_file() {
            return Err(ScanError::SourceChanged);
        }
        let nanos = i128::from(stat.st_mtime) * NANOS_PER_SECOND + i128::from(stat.st_mtime_nsec);
        Ok(Self {
            size: u64::try_from(stat.st_size).map_err(|_| ScanError::Storage)?,
            modified_at_ns: i64::try_from(nanos).map_err(|_| ScanError::Storage)?,
            device: stat.st_dev.into(),
            inode: stat.st_ino,
        })
    }

    fn matches(&self, entry: &IndexEntry) -> bool {
        self.size == entry.size_bytes && self.modified_at_ns == entry.modified_at_ns
    }
}

#[cfg(unix)]
fn index_file(
    parent: BorrowedFd<'_>,
    name: &str,
    stat: Stat,
    prior: Option<&IndexEntry>,
) -> Result<IndexEntry, ScanError> {
    let observed = FileStamp::from_stat(stat)?;
    if let Some(cached) = prior.filter(|cached| observed.matches(cached)) {
        return Ok(cached.clone());
    }

    let opened = openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    if FileStamp::from_stat(fstat(&opened)?)? != observed {
        return Err(ScanError::SourceChanged);
    }
    let mut file = File::from(opened);
    let mut content = (&mut file).take(observed.size.saturating_add(1));
    let mut hasher = Sha256::new();
    let mut buffer = [0; HASH_READ_BUFFER_BYTES];
    let mut remaining = observed.size;
    loop {
        let count = content.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(count as u64)
            .ok_or(ScanError::SourceChanged)?;
        hasher.update(&buffer[..count]);
    }
    if remaining != 0
        || FileStamp::from_stat(fstat(&file)?)? != observed
        || FileStamp::from_stat(statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?)? != observed
    {
        return Err(ScanError::SourceChanged);
    }
    Ok(IndexEntry {
        size_bytes: observed.size,
        modified_at_ns: observed.modified_at_ns,
        content_hash: ContentHash::from_hasher(hasher).into_string(),
    })
}

pub(crate) struct ContentHash(String);

impl ContentHash {
    pub(crate) fn from_hasher(hasher: Sha256) -> Self {
        let mut hash = format!("{SHA256_ALGORITHM}:");
        for byte in hasher.finalize().as_slice() {
            // Formatting into a String cannot fail.
            let _ = write!(hash, "{byte:02x}");
        }
        Self(hash)
    }

    pub(crate) fn of(bytes: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        Self::from_hasher(hasher)
    }

    pub(crate) fn matches(&self, expected: &str) -> bool {
        self.0 == expected
    }

    pub(crate) fn into_string(self) -> String {
        self.0
    }
}

/// Match one new path to one missing path only when the observed hash is unique.
pub fn rename_candidates(
    added: &[String],
    missing: &[String],
    current: &BTreeMap<String, IndexEntry>,
    previous: &BTreeMap<String, IndexEntry>,
) -> Vec<RenameCandidate> {
    let additions = paths_by_hash(added, current);
    let removals = paths_by_hash(missing, previous);
    let mut matches = Vec::new();
    for (hash, old_paths) in removals {
        if let ([from], Some([to])) = (old_paths.as_slice(), additions.get(hash).map(Vec::as_slice))
        {
            matches.push(RenameCandidate {
                from: (*from).into(),
                to: (*to).into(),
            });
        }
    }
    matches.sort_unstable_by(|left, right| left.from.cmp(&right.from));
    matches
}

fn paths_by_hash<'a>(
    paths: &'a [String],
    entries: &'a BTreeMap<String, IndexEntry>,
) -> BTreeMap<&'a str, Vec<&'a str>> {
    let mut grouped: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in paths {
        if let Some(entry) = entries.get(path) {
            grouped
                .entry(entry.content_hash.as_str())
                .or_default()
                .push(path);
        }
    }
    grouped
}

#[cfg(test)]
mod tests;
