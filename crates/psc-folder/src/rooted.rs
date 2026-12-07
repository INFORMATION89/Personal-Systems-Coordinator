//! Descriptor-relative operations for a selected folder.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use psc_adapter::{AdapterError, StoredFile};
use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, Stat, fstat, fsync, mkdirat, open, openat,
    renameat, renameat_with, statat, unlinkat,
};
use rustix::io::Errno;

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW);
const PRIVATE_DIRECTORY: Mode = Mode::RUSR.union(Mode::WUSR).union(Mode::XUSR);
const TEMPORARY_FILE: OFlags = OFlags::WRONLY
    .union(OFlags::CREATE)
    .union(OFlags::EXCL)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_MODE: Mode = Mode::RUSR.union(Mode::WUSR);
const PRIVATE_TEMP_PREFIX: &str = "psc-write";
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Rooted {
    root: OwnedFd,
}

pub(crate) struct Entry {
    pub(crate) path: String,
    pub(crate) stat: Stat,
}

impl Rooted {
    pub(crate) fn open(path: &Path) -> Result<Self, AdapterError> {
        Ok(Self {
            root: open(path, DIRECTORY, Mode::empty()).map_err(errno)?,
        })
    }

    pub(crate) fn directory(
        &self,
        path: &str,
        create: bool,
    ) -> Result<Option<OwnedFd>, AdapterError> {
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
    ) -> Result<Option<OwnedFd>, AdapterError> {
        let mut parent = openat(&self.root, ".", DIRECTORY, Mode::empty()).map_err(errno)?;
        let Some(path) = path else {
            return Ok(Some(parent));
        };
        for name in path.0.split('/') {
            if stat(&parent, name)?.is_some_and(|entry| is_dataless(&entry)) {
                return Err(AdapterError::Unavailable);
            }
            parent = match openat(&parent, name, DIRECTORY, Mode::empty()) {
                Ok(child) => child,
                Err(Errno::NOENT) if matches!(access, DirectoryAccess::Create) => {
                    match mkdirat(&parent, name, PRIVATE_DIRECTORY) {
                        Ok(()) => fsync(&parent).map_err(errno)?,
                        Err(Errno::EXIST) => {}
                        Err(error) => return Err(errno(error)),
                    }
                    openat(&parent, name, DIRECTORY, Mode::empty()).map_err(errno)?
                }
                Err(Errno::NOENT) => return Ok(None),
                Err(error) => return Err(errno(error)),
            };
        }
        Ok(Some(parent))
    }

    pub(crate) fn lookup(&self, path: &str) -> Result<Option<Stat>, AdapterError> {
        let (directory, name) = RelativePath::parse(path)?.split();
        let Some(parent) = self.open_directory(directory, DirectoryAccess::Existing)? else {
            return Ok(None);
        };
        stat(&parent, name)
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
        regular_and_local(&initial)?;
        let size = u64::try_from(initial.st_size).map_err(|_| AdapterError::Storage)?;
        if size > max_bytes {
            return Err(AdapterError::FileTooLarge {
                path: path.into(),
                size_bytes: size,
                max_bytes,
            });
        }

        let handle = openat(
            &parent,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .map_err(errno)?;
        let opened = fstat(&handle).map_err(errno)?;
        regular_and_local(&opened)?;
        let version = revision(&initial);
        if revision(&opened) != version {
            return Err(AdapterError::PreconditionFailed);
        }

        let mut bytes = Vec::new();
        let mut file = File::from(handle);
        (&mut file)
            .take(size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(io_error)?;
        let final_stat = fstat(&file).map_err(errno)?;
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
        let mut stack = vec![(path.to_owned(), Dir::new(root).map_err(errno)?)];
        while let Some((parent, dir)) = stack.last_mut() {
            let Some(entry) = dir.next() else {
                stack.pop();
                continue;
            };
            let entry = entry.map_err(errno)?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !component(name) {
                continue;
            }
            let child = if parent.is_empty() {
                name.into()
            } else {
                format!("{parent}/{name}")
            };
            let Some(stat) = stat(&dir.fd().map_err(errno)?, name)? else {
                return Err(AdapterError::PreconditionFailed);
            };
            let directory = FileType::from_raw_mode(stat.st_mode).is_dir();
            if visit(Entry {
                path: child.clone(),
                stat,
            })? && directory
            {
                let opened = openat(dir.fd().map_err(errno)?, name, DIRECTORY, Mode::empty())
                    .map_err(errno)?;
                stack.push((child, Dir::new(opened).map_err(errno)?));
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
        Ok(fstat(&self.root).map_err(errno)?.st_dev == fstat(&other.root).map_err(errno)?.st_dev)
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
            renameat(&scratch, temporary.name.as_str(), &dest, name).map_err(errno)?;
        } else {
            renameat_with(
                &scratch,
                temporary.name.as_str(),
                &dest,
                name,
                RenameFlags::NOREPLACE,
            )
            .map_err(errno)?;
        }
        temporary.published = true;
        fsync(&dest).map_err(errno)?;
        fsync(&scratch).map_err(errno)?;
        let installed = fstat(&temporary.file).map_err(errno)?;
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
        let file = openat(
            &source,
            source_name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(errno)?;
        let opened = fstat(&file).map_err(errno)?;
        regular_and_local(&opened)?;
        if revision(&opened) != expected {
            return Err(AdapterError::PreconditionFailed);
        }
        fsync(&file).map_err(errno)?;
        renameat_with(
            &source,
            source_name,
            &destination,
            destination_name,
            RenameFlags::NOREPLACE,
        )
        .map_err(errno)?;
        fsync(&destination).map_err(errno)?;
        fsync(&source).map_err(errno)?;
        Ok(())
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
        unlinkat(&parent, name, AtFlags::empty()).map_err(errno)?;
        fsync(&parent).map_err(errno)
    }
}

pub(crate) fn component(name: &str) -> bool {
    !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', ':', '\0'])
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

fn stat(parent: &impl rustix::fd::AsFd, path: &str) -> Result<Option<Stat>, AdapterError> {
    match statat(parent, path, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => Ok(Some(stat)),
        Err(Errno::NOENT) => Ok(None),
        Err(error) => Err(errno(error)),
    }
}

pub(crate) fn revision(stat: &Stat) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        stat.st_dev,
        stat.st_ino,
        stat.st_size,
        stat.st_mtime,
        stat.st_mtime_nsec,
        stat.st_ctime,
        stat.st_ctime_nsec
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn is_dataless(stat: &Stat) -> bool {
    // Darwin's read-only SF_DATALESS flag from bsd/sys/stat.h.
    const SF_DATALESS: u32 = 0x4000_0000;
    stat.st_flags & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn is_dataless(_: &Stat) -> bool {
    false
}

pub(crate) fn kind(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

pub(crate) fn regular_and_local(stat: &Stat) -> Result<(), AdapterError> {
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(AdapterError::PermissionDenied);
    }
    if is_dataless(stat) {
        return Err(AdapterError::Unavailable);
    }
    Ok(())
}

fn errno(error: Errno) -> AdapterError {
    match error {
        Errno::NOSPC | Errno::DQUOT => AdapterError::QuotaExceeded,
        Errno::PERM | Errno::ACCESS | Errno::LOOP | Errno::NOTDIR => AdapterError::PermissionDenied,
        Errno::NOENT | Errno::EXIST => AdapterError::PreconditionFailed,
        _ => AdapterError::Storage,
    }
}

fn io_error(error: io::Error) -> AdapterError {
    match error.raw_os_error() {
        Some(code) => errno(Errno::from_raw_os_error(code)),
        None => AdapterError::Storage,
    }
}

struct Scratch<'a> {
    parent: &'a OwnedFd,
    file: File,
    name: String,
    published: bool,
}

impl<'a> Scratch<'a> {
    fn create(parent: &'a OwnedFd) -> Result<Self, AdapterError> {
        loop {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let name = format!("{PRIVATE_TEMP_PREFIX}-{}-{id}", std::process::id());
            match openat(parent, name.as_str(), TEMPORARY_FILE, FILE_MODE) {
                Ok(file) => {
                    return Ok(Self {
                        parent,
                        file: File::from(file),
                        name,
                        published: false,
                    });
                }
                Err(Errno::EXIST) => {}
                Err(error) => return Err(errno(error)),
            }
        }
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        if !self.published {
            let _ = unlinkat(self.parent, self.name.as_str(), AtFlags::empty());
        }
    }
}
