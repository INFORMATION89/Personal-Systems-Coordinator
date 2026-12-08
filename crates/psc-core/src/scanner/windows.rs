//! Windows local scan: handle-relative, never follows symlinks, junctions or mount points.
//!
//! Directory handles come from `cap-std`, which resolves each path component
//! relative to an open parent and refuses to leave the root. Entries that
//! Windows reports as symlinks or mount points (junctions) are excluded and
//! counted as skipped, matching the Unix scanner. File identity comes from the
//! open handle, so a swap between the check and the read is detected.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, OpenOptions, ReadDir};
use psc_state::IndexEntry;
use sha2::{Digest, Sha256};

use super::{
    ContentHash, HASH_READ_BUFFER_BYTES, ScanError, ScanPolicy, ScanResult, classify_absent,
    portable_name, record_file, rename_candidates,
};
use crate::config::Settings;

/// 100-nanosecond intervals between 1601-01-01 (FILETIME) and 1970-01-01 (Unix).
const FILETIME_UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
const NANOS_PER_FILETIME_TICK: i128 = 100;
const FILE_ATTRIBUTE_DIRECTORY: u64 = 0x10;

struct Directory {
    path: String,
    dir: Dir,
    entries: ReadDir,
}

/// Scan the host-selected app folder using the configured file rules.
///
/// The scan neither writes files nor advances the persisted index. An I/O
/// failure produces no partial result. Symlinks, junctions and mount points
/// inside the root are skipped.
pub fn scan_local(
    root: &Path,
    previous: &BTreeMap<String, IndexEntry>,
    settings: &Settings,
) -> Result<ScanResult, ScanError> {
    let policy = ScanPolicy::new(settings)?;
    let root = Dir::open_ambient_dir(root, ambient_authority()).map_err(|_| ScanError::Storage)?;
    let mut directories = vec![Directory {
        path: String::new(),
        entries: root.entries()?,
        dir: root,
    }];
    let mut result = ScanResult::default();
    let mut excluded = BTreeSet::new();

    while let Some(directory) = directories.last_mut() {
        let Some(entry) = directory.entries.next() else {
            directories.pop();
            continue;
        };
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            result.skipped_entries += 1;
            continue;
        };
        if !portable_name(&name) {
            result.skipped_entries += 1;
            continue;
        }
        let path = if directory.path.is_empty() {
            name.clone()
        } else {
            format!("{}/{name}", directory.path)
        };
        if policy.ignored.is_match(&name) {
            excluded.insert(path);
            continue;
        }
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            excluded.insert(path);
            result.skipped_entries += 1;
        } else if file_type.is_dir() {
            let child = directory.dir.open_dir_nofollow(&name)?;
            directories.push(Directory {
                path,
                entries: child.entries()?,
                dir: child,
            });
        } else if !file_type.is_file() {
            excluded.insert(path);
            result.skipped_entries += 1;
        } else if !policy.supports(&name) {
            excluded.insert(path.clone());
            result.unsupported.push(path);
        } else {
            let prior = previous.get(&path);
            let observed = index_file(&directory.dir, &name, prior)?;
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

/// Read the index entry of one eligible app-relative file without following links.
pub fn index_local_path(
    root: &Path,
    path: &str,
    settings: &Settings,
) -> Result<IndexEntry, ScanError> {
    if !ScanPolicy::new(settings)?.accepts(path) {
        return Err(ScanError::SourceChanged);
    }
    let mut parent =
        Dir::open_ambient_dir(root, ambient_authority()).map_err(|_| ScanError::Storage)?;
    let mut components = path.split('/').peekable();
    while let Some(name) = components.next() {
        if components.peek().is_none() {
            return index_file(&parent, name, None);
        }
        parent = parent.open_dir_nofollow(name)?;
    }
    Err(ScanError::SourceChanged)
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    size: u64,
    modified_at_ns: i64,
    volume: u64,
    index: u64,
}

impl FileStamp {
    fn from_file(file: &File) -> Result<Self, ScanError> {
        if file.metadata()?.is_symlink() {
            return Err(ScanError::SourceChanged);
        }
        let info = winapi_util::file::information(&file.try_clone()?.into_std())?;
        if info.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Err(ScanError::SourceChanged);
        }
        let ticks = info.last_write_time().ok_or(ScanError::Storage)?;
        let nanos = (i128::from(ticks) - FILETIME_UNIX_EPOCH_TICKS) * NANOS_PER_FILETIME_TICK;
        Ok(Self {
            size: info.file_size(),
            modified_at_ns: i64::try_from(nanos).map_err(|_| ScanError::Storage)?,
            volume: info.volume_serial_number(),
            index: info.file_index(),
        })
    }

    fn matches(&self, entry: &IndexEntry) -> bool {
        self.size == entry.size_bytes && self.modified_at_ns == entry.modified_at_ns
    }
}

fn open_nofollow(parent: &Dir, name: &str) -> Result<File, ScanError> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    Ok(parent.open_with(name, &options)?)
}

fn index_file(
    parent: &Dir,
    name: &str,
    prior: Option<&IndexEntry>,
) -> Result<IndexEntry, ScanError> {
    let mut file = open_nofollow(parent, name)?;
    let observed = FileStamp::from_file(&file)?;
    if let Some(cached) = prior.filter(|cached| observed.matches(cached)) {
        return Ok(cached.clone());
    }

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
        || FileStamp::from_file(&file)? != observed
        || FileStamp::from_file(&open_nofollow(parent, name)?)? != observed
    {
        return Err(ScanError::SourceChanged);
    }
    Ok(IndexEntry {
        size_bytes: observed.size,
        modified_at_ns: observed.modified_at_ns,
        content_hash: ContentHash::from_hasher(hasher).into_string(),
    })
}
