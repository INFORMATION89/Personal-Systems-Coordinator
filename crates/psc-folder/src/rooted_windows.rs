//! Handle-relative operations for a selected folder on Windows.
//!
//! This mirrors `rooted.rs` (Unix). Directory handles come from `cap-std`, which
//! resolves every component relative to an open parent and refuses to leave the
//! root. Symlinks, junctions and mount points are never followed. Revisions use
//! the open handle's volume serial number, file index, size and write time.
//!
//! Differences from Unix, kept explicit rather than hidden:
//! - Windows finds a file under any capitalisation. Reads and lookups report a file
//!   only under the spelling on disk, so `a.md` and `A.md` stay distinct paths.
//! - Create-only installs use a hard link (atomic, fails if the name exists),
//!   then drop the scratch name. Volumes without hard links (FAT, exFAT) fail
//!   closed with a storage error; nothing is ever overwritten.
//! - Windows cannot flush a directory, so renames and removals are not
//!   directory-synced. File contents are flushed before they are installed.
//! - Windows exposes no change time, so a revision cannot see a metadata-only
//!   change. Content, size and write-time changes, and file replacement, change it.
//! - Staging a removal cannot rename without replacing, so it links the recovery
//!   copy first and only deletes the original name after confirming what it holds.
//! - cap-std renames and links resolve both parents by handle but perform the
//!   final operation by path, so the last step is not fully descriptor-relative.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, File, MetadataExt, OpenOptions, ReadDir};
use psc_adapter::{AdapterError, StoredFile};

const PRIVATE_TEMP_PREFIX: &str = "psc-write";
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
/// Offline, recall-on-open and recall-on-data-access: content lives only in the cloud.
const FILE_ATTRIBUTE_CLOUD_ONLY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
const QUOTA_ERRORS: [i32; 4] = [39, 112, 1295, 1816];
const ERROR_DIRECTORY: i32 = 267;
const ERROR_CANT_ACCESS_FILE: i32 = 1920;
const RESERVED_DEVICE_NAMES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
const NUMBERED_DEVICE_NAMES: [&str; 2] = ["COM", "LPT"];
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Rooted {
    root: Dir,
    path: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File,
    Other,
}

/// What one handle-relative observation of a directory entry reports.
pub(crate) struct Stat {
    kind: Kind,
    size: u64,
    attributes: u32,
    revision: String,
}

pub(crate) struct Entry {
    pub(crate) path: String,
    pub(crate) stat: Stat,
}

/// Entry kind with the same predicates the Unix implementation exposes.
pub(crate) struct EntryKind(Kind);

impl EntryKind {
    pub(crate) fn is_dir(&self) -> bool {
        self.0 == Kind::Directory
    }

    pub(crate) fn is_file(&self) -> bool {
        self.0 == Kind::File
    }
}

pub(crate) fn kind(stat: &Stat) -> EntryKind {
    EntryKind(stat.kind)
}

impl Rooted {
    pub(crate) fn open(path: &Path) -> Result<Self, AdapterError> {
        Ok(Self {
            root: Dir::open_ambient_dir(path, ambient_authority()).map_err(io_error)?,
            path: path.into(),
        })
    }

    pub(crate) fn directory(&self, path: &str, create: bool) -> Result<Option<Dir>, AdapterError> {
        let path = if path.is_empty() {
            None
        } else {
            Some(RelativePath::parse(path)?)
        };
        let access = if create {
            DirectoryAccess::Create
        } else {
            DirectoryAccess::Existing
        };
        self.open_directory(path, access)
    }

    fn open_directory(
        &self,
        path: Option<RelativePath<'_>>,
        access: DirectoryAccess,
    ) -> Result<Option<Dir>, AdapterError> {
        let mut parent = self.root.try_clone().map_err(io_error)?;
        let Some(path) = path else {
            return Ok(Some(parent));
        };
        for name in path.0.split('/') {
            match stat(&parent, name)? {
                Some(entry) if is_dataless(&entry) => return Err(AdapterError::Unavailable),
                // A symlink, junction or file where a directory is expected.
                Some(entry) if entry.kind != Kind::Directory => {
                    return Err(AdapterError::PermissionDenied);
                }
                _ => {}
            }
            parent = match open_dir(&parent, name) {
                Ok(child) => child,
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        && matches!(access, DirectoryAccess::Create) =>
                {
                    match parent.create_dir(name) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(io_error(error)),
                    }
                    open_dir(&parent, name).map_err(io_error)?
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(io_error(error)),
            };
        }
        Ok(Some(parent))
    }

    pub(crate) fn lookup(&self, path: &str) -> Result<Option<Stat>, AdapterError> {
        let (directory, name) = RelativePath::parse(path)?.split();
        let Some(parent) = self.open_directory(directory, DirectoryAccess::Existing)? else {
            return Ok(None);
        };
        Ok(stat(&parent, name)?
            .filter(|found| found.kind != Kind::File || self.spelled_as_on_disk(path)))
    }

    /// Whether the file at `path` is stored with this capitalisation. This only compares
    /// names; every operation stays handle-relative. Unanswerable counts as a match.
    fn spelled_as_on_disk(&self, path: &str) -> bool {
        let full = path
            .split('/')
            .fold(self.path.clone(), |full, name| full.join(name));
        std::fs::canonicalize(&full).map_or(true, |found| found.file_name() == full.file_name())
    }

    pub(crate) fn read(
        &self,
        path: &str,
        max_bytes: u64,
    ) -> Result<Option<StoredFile>, AdapterError> {
        let (directory, name) = RelativePath::parse(path)?.split();
        let Some(parent) = self.open_directory(directory, DirectoryAccess::Existing)? else {
            return Ok(None);
        };
        let Some(initial) = stat(&parent, name)? else {
            return Ok(None);
        };
        if initial.kind == Kind::File && !self.spelled_as_on_disk(path) {
            return Ok(None);
        }
        regular_and_local(&initial)?;
        let size = initial.size;
        if size > max_bytes {
            return Err(AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes: size,
                max_bytes,
            });
        }

        let mut file = open_file(&parent, name).map_err(io_error)?;
        let opened = stat_of_file(&file)?;
        regular_and_local(&opened)?;
        let version = revision(&initial);
        if revision(&opened) != version {
            return Err(AdapterError::PreconditionFailed);
        }

        let mut bytes = Vec::new();
        (&mut file)
            .take(size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        let final_stat = stat_of_file(&file)?;
        regular_and_local(&final_stat)?;
        if bytes.len() as u64 != size
            || revision(&final_stat) != version
            || stat(&parent, name)?.is_none_or(|current| revision(&current) != version)
        {
            return Err(AdapterError::PreconditionFailed);
        }
        Ok(Some(StoredFile {
            bytes,
            revision: version,
        }))
    }

    pub(crate) fn walk(
        &self,
        path: &str,
        mut visit: impl FnMut(Entry) -> Result<bool, AdapterError>,
    ) -> Result<(), AdapterError> {
        let Some(root) = self.directory(path, false)? else {
            return Ok(());
        };
        let entries = root.entries().map_err(io_error)?;
        let mut stack: Vec<(String, Dir, ReadDir)> = vec![(path.to_owned(), root, entries)];
        while let Some((parent, dir, entries)) = stack.last_mut() {
            let Some(entry) = entries.next() else {
                stack.pop();
                continue;
            };
            let entry = entry.map_err(io_error)?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !component(&name) {
                continue;
            }
            let child = if parent.is_empty() {
                name.clone()
            } else {
                format!("{parent}/{name}")
            };
            let Some(stat) = stat(dir, &name)? else {
                return Err(AdapterError::PreconditionFailed);
            };
            let directory = stat.kind == Kind::Directory;
            if visit(Entry {
                path: child.clone(),
                stat,
            })? && directory
            {
                let opened = open_dir(dir, &name).map_err(io_error)?;
                let nested = opened.entries().map_err(io_error)?;
                stack.push((child, opened, nested));
            }
        }
        Ok(())
    }

    pub(crate) fn publish(
        &self,
        path: &str,
        scratch: &str,
        bytes: &[u8],
        replace: bool,
    ) -> Result<String, AdapterError> {
        self.publish_from(self, path, scratch, bytes, replace)
    }

    pub(crate) fn same_device(&self, other: &Self) -> Result<bool, AdapterError> {
        Ok(volume(&self.root)? == volume(&other.root)?)
    }

    pub(crate) fn publish_from(
        &self,
        staging: &Self,
        path: &str,
        scratch: &str,
        bytes: &[u8],
        replace: bool,
    ) -> Result<String, AdapterError> {
        let (directory, name) = RelativePath::parse(path)?.split();
        let dest = self
            .open_directory(directory, DirectoryAccess::Create)?
            .ok_or(AdapterError::Storage)?;
        let scratch = staging
            .directory(scratch, true)?
            .ok_or(AdapterError::Storage)?;
        let mut temporary = Scratch::create(&scratch)?;
        temporary.file.write_all(bytes).map_err(io_error)?;
        temporary.file.sync_all().map_err(io_error)?;
        if replace {
            scratch
                .rename(temporary.name.as_str(), &dest, name)
                .map_err(io_error)?;
            temporary.published = true;
        } else {
            // A hard link is created atomically and fails if the name exists.
            scratch
                .hard_link(temporary.name.as_str(), &dest, name)
                .map_err(io_error)?;
        }
        let installed = stat_of_file(&temporary.file)?;
        if stat(&dest, name)?.is_none_or(|current| revision(&current) != revision(&installed)) {
            return Err(AdapterError::PreconditionFailed);
        }
        Ok(revision(&installed))
    }

    pub(crate) fn move_guarded(
        &self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(), AdapterError> {
        self.move_guarded_to(self, from, to, expected)
    }

    pub(crate) fn move_guarded_to(
        &self,
        staging: &Self,
        from: &str,
        to: &str,
        expected: &str,
    ) -> Result<(), AdapterError> {
        let (source_dir, source_name) = RelativePath::parse(from)?.split();
        let (destination_dir, destination_name) = RelativePath::parse(to)?.split();
        let source = self
            .open_directory(source_dir, DirectoryAccess::Existing)?
            .ok_or(AdapterError::PreconditionFailed)?;
        let destination = staging
            .open_directory(destination_dir, DirectoryAccess::Create)?
            .ok_or(AdapterError::Storage)?;
        let current = stat(&source, source_name)?.ok_or(AdapterError::PreconditionFailed)?;
        regular_and_local(&current)?;
        if revision(&current) != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        let file = open_file(&source, source_name).map_err(io_error)?;
        let opened = stat_of_file(&file)?;
        regular_and_local(&opened)?;
        if revision(&opened) != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        flush(&source, source_name)?;
        // Link first so an existing recovery copy is never replaced.
        source
            .hard_link(source_name, &destination, destination_name)
            .map_err(io_error)?;
        drop(file);
        Staged {
            source: &source,
            name: source_name,
            destination: &destination,
            copy: destination_name,
        }
        .retire(expected)
    }

    pub(crate) fn remove_guarded(&self, path: &str, expected: &str) -> Result<(), AdapterError> {
        let (directory, name) = RelativePath::parse(path)?.split();
        let parent = self
            .open_directory(directory, DirectoryAccess::Existing)?
            .ok_or(AdapterError::PreconditionFailed)?;
        let current = stat(&parent, name)?.ok_or(AdapterError::PreconditionFailed)?;
        regular_and_local(&current)?;
        if revision(&current) != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        parent.remove_file(name).map_err(io_error)
    }
}

/// A file already linked into recovery whose original name still has to go.
struct Staged<'a> {
    source: &'a Dir,
    name: &'a str,
    destination: &'a Dir,
    copy: &'a str,
}

impl Staged<'_> {
    /// Remove the original name without ever deleting a file another writer put there.
    ///
    /// Whatever holds the name is first moved into recovery. It is deleted only if it
    /// is the observed file; anything else is given its name back.
    fn retire(&self, expected: &str) -> Result<(), AdapterError> {
        let aside = match self.set_aside() {
            Ok(aside) => aside,
            Err(error) => {
                let _ = self.destination.remove_file(self.copy);
                return Err(error);
            }
        };
        let observed = stat(self.destination, &aside);
        if observed
            .ok()
            .flatten()
            .is_some_and(|current| revision(&current) == expected)
        {
            // A second name of the recovery copy; leaving it behind loses nothing.
            let _ = self.destination.remove_file(aside.as_str());
            return Ok(());
        }
        // Never overwrites: if the name was taken again, the file stays in recovery.
        if self
            .destination
            .hard_link(aside.as_str(), self.source, self.name)
            .is_ok()
        {
            let _ = self.destination.remove_file(aside.as_str());
        }
        let _ = self.destination.remove_file(self.copy);
        Err(AdapterError::PreconditionFailed)
    }

    /// Move the file at the original name to an unused name in the recovery directory.
    ///
    /// The name must not exist: renaming over a file lets NTFS give the moved file
    /// that file's creation time, which would change its revision.
    fn set_aside(&self) -> Result<String, AdapterError> {
        let aside = loop {
            let name = temporary_name();
            if stat(self.destination, &name)?.is_none() {
                break name;
            }
        };
        self.source
            .rename(self.name, self.destination, aside.as_str())
            .map_err(io_error)?;
        Ok(aside)
    }
}

/// Flush a file before it is staged. A read-only file cannot be flushed by another
/// process, and moving it is still safe.
fn flush(parent: &Dir, name: &str) -> Result<(), AdapterError> {
    let mut options = OpenOptions::new();
    options.write(true).follow(FollowSymlinks::No);
    match parent.open_with(name, &options) {
        Ok(file) => file.sync_all().map_err(io_error),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(error) => Err(io_error(error)),
    }
}

/// A name that is safe on Windows: no separators, streams, device names or trailing dots.
pub(crate) fn component(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0', '<', '>', '"', '|', '?', '*'])
        && !name.chars().any(char::is_control)
        && !name.ends_with(['.', ' '])
        && !reserved_device_name(name)
}

/// `CON`, `NUL`, `COM1`, `LPT1` and similar, with or without an extension, any case.
fn reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    RESERVED_DEVICE_NAMES.contains(&upper.as_str())
        || NUMBERED_DEVICE_NAMES.iter().any(|prefix| {
            upper.strip_prefix(prefix).is_some_and(|digit| {
                // Windows also reserves the superscript digits one to three.
                matches!(
                    digit.chars().next(),
                    Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')
                ) && digit.chars().count() == 1
            })
        })
}

#[derive(Clone, Copy)]
enum DirectoryAccess {
    Existing,
    Create,
}

#[derive(Clone, Copy)]
struct RelativePath<'a>(&'a str);

impl<'a> RelativePath<'a> {
    fn parse(path: &'a str) -> Result<Self, AdapterError> {
        if path.split('/').all(component) {
            Ok(Self(path))
        } else {
            Err(AdapterError::PermissionDenied)
        }
    }

    fn split(self) -> (Option<Self>, &'a str) {
        self.0
            .rsplit_once('/')
            .map_or((None, self.0), |(parent, name)| (Some(Self(parent)), name))
    }
}

/// Open a child directory without following a symlink, junction or mount point.
fn open_dir(parent: &Dir, name: &str) -> io::Result<Dir> {
    let child = parent.open_dir_nofollow(name)?;
    if child.dir_metadata()?.is_symlink() {
        return Err(io::Error::from_raw_os_error(ERROR_CANT_ACCESS_FILE));
    }
    Ok(child)
}

/// Open a file for reading without following a link, sharing it with other users.
fn open_file(parent: &Dir, name: &str) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    let file = parent.open_with(name, &options)?;
    if file.metadata()?.is_symlink() {
        return Err(io::Error::from_raw_os_error(ERROR_CANT_ACCESS_FILE));
    }
    Ok(file)
}

fn stat(parent: &Dir, name: &str) -> Result<Option<Stat>, AdapterError> {
    let metadata = match parent.symlink_metadata(name) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(error)),
    };
    let attributes = metadata.file_attributes();
    if metadata.is_symlink() {
        return Ok(Some(Stat::other(attributes)));
    }
    if metadata.is_dir() {
        return Ok(Some(Stat {
            kind: Kind::Directory,
            size: 0,
            attributes,
            revision: "directory".into(),
        }));
    }
    if !metadata.is_file() {
        return Ok(Some(Stat::other(attributes)));
    }
    if attributes & FILE_ATTRIBUTE_CLOUD_ONLY != 0 {
        // Opening would download the content. Report it without touching the handle.
        return Ok(Some(Stat {
            kind: Kind::File,
            size: metadata.file_size(),
            attributes,
            revision: format!(
                "cloud:{}:{}",
                metadata.file_size(),
                metadata.last_write_time()
            ),
        }));
    }
    match open_file(parent, name) {
        Ok(file) => stat_of_file(&file).map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(error)),
    }
}

fn stat_of_file(file: &File) -> Result<Stat, AdapterError> {
    let info = winapi_util::file::information(&file.try_clone().map_err(io_error)?.into_std())
        .map_err(io_error)?;
    let attributes = u32::try_from(info.file_attributes()).map_err(|_| AdapterError::Storage)?;
    let kind = if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        Kind::Directory
    } else {
        Kind::File
    };
    Ok(Stat {
        kind,
        size: info.file_size(),
        attributes,
        revision: format!(
            "{}:{}:{}:{}:{}",
            info.volume_serial_number(),
            info.file_index(),
            info.file_size(),
            info.last_write_time().unwrap_or_default(),
            info.creation_time().unwrap_or_default()
        ),
    })
}

fn volume(directory: &Dir) -> Result<u64, AdapterError> {
    let handle = directory.try_clone().map_err(io_error)?.into_std_file();
    Ok(winapi_util::file::information(&handle)
        .map_err(io_error)?
        .volume_serial_number())
}

impl Stat {
    fn other(attributes: u32) -> Self {
        Self {
            kind: Kind::Other,
            size: 0,
            attributes,
            revision: "other".into(),
        }
    }
}

pub(crate) fn revision(stat: &Stat) -> String {
    stat.revision.clone()
}

/// Files whose content is only in the cloud are never opened, so they are not downloaded.
pub(crate) fn is_dataless(stat: &Stat) -> bool {
    stat.attributes & FILE_ATTRIBUTE_CLOUD_ONLY != 0
}

pub(crate) fn regular_and_local(stat: &Stat) -> Result<(), AdapterError> {
    if stat.kind != Kind::File {
        return Err(AdapterError::PermissionDenied);
    }
    if is_dataless(stat) {
        return Err(AdapterError::Unavailable);
    }
    Ok(())
}

fn io_error(error: io::Error) -> AdapterError {
    match error.raw_os_error() {
        Some(code) if QUOTA_ERRORS.contains(&code) => AdapterError::QuotaExceeded,
        Some(ERROR_DIRECTORY | ERROR_CANT_ACCESS_FILE) => AdapterError::PermissionDenied,
        _ => match error.kind() {
            io::ErrorKind::PermissionDenied => AdapterError::PermissionDenied,
            io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists => {
                AdapterError::PreconditionFailed
            }
            _ => AdapterError::Storage,
        },
    }
}

/// A process-unique name for a private temporary file.
fn temporary_name() -> String {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    format!("{PRIVATE_TEMP_PREFIX}-{}-{id}", std::process::id())
}

struct Scratch<'a> {
    parent: &'a Dir,
    file: File,
    name: String,
    published: bool,
}

impl<'a> Scratch<'a> {
    fn create(parent: &'a Dir) -> Result<Self, AdapterError> {
        loop {
            let name = temporary_name();
            let mut options = OpenOptions::new();
            options
                .write(true)
                .create_new(true)
                .follow(FollowSymlinks::No);
            match parent.open_with(name.as_str(), &options) {
                Ok(file) => {
                    return Ok(Self {
                        parent,
                        file,
                        name,
                        published: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io_error(error)),
            }
        }
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if !self.published {
            let _ = self.parent.remove_file(self.name.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// Stage `note.md`, let `interfere` act between the link and the removal, then finish.
    fn staging_race(interfere: impl FnOnce(&Path) -> io::Result<()>) -> TestResult {
        let root = tempfile::tempdir()?;
        let content = root.path().join("content");
        let recovery = root.path().join("recovery");
        std::fs::create_dir(&content)?;
        std::fs::create_dir(&recovery)?;
        std::fs::write(content.join("note.md"), b"observed")?;
        let source = Dir::open_ambient_dir(&content, ambient_authority())?;
        let destination = Dir::open_ambient_dir(&recovery, ambient_authority())?;
        let expected = stat(&source, "note.md")
            .ok()
            .flatten()
            .map(|current| revision(&current))
            .ok_or("missing note")?;
        source.hard_link("note.md", &destination, "copy")?;
        interfere(&content)?;

        let result = Staged {
            source: &source,
            name: "note.md",
            destination: &destination,
            copy: "copy",
        }
        .retire(&expected);

        assert_eq!(result, Err(AdapterError::PreconditionFailed));
        assert_eq!(std::fs::read(content.join("note.md"))?, b"newer version");
        assert_eq!(std::fs::read_dir(&recovery)?.count(), 0);
        Ok(())
    }

    #[test]
    fn a_file_replaced_while_staging_keeps_its_name() -> TestResult {
        staging_race(|content| {
            std::fs::write(content.join("incoming"), b"newer version")?;
            std::fs::rename(content.join("incoming"), content.join("note.md"))
        })
    }

    #[test]
    fn a_file_rewritten_while_staging_keeps_its_name() -> TestResult {
        staging_race(|content| std::fs::write(content.join("note.md"), b"newer version"))
    }
}
