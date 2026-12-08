//! Windows-specific folder guarantees: reparse points, name collisions and scratch cleanup.

#![cfg(target_os = "windows")]
#![forbid(unsafe_code)]

use std::fs;
use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::pin;
use std::process::{Command, Stdio};
use std::task::{Context, Poll, Waker};

use psc_adapter::{AdapterError, Change, StorageAdapter, WriteGuard};
use psc_folder::{FolderAdapter, FolderConfig, FolderPlatform};
use tempfile::tempdir;

struct Coordinated;

impl FolderPlatform for Coordinated {
    fn coordinates_all_writers(&self) -> bool {
        true
    }

    fn coordinated<T>(
        &self,
        operation: impl FnOnce() -> Result<T, AdapterError>,
    ) -> Result<T, AdapterError> {
        operation()
    }
}

fn config() -> FolderConfig<'static> {
    FolderConfig {
        app_id: "commonplace",
        app_folder: "Commonplace",
        metadata_folder: "PSC",
        max_file_size_bytes: 2048,
    }
}

fn ready<T>(future: impl Future<Output = T>) -> io::Result<T> {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => Ok(result),
        Poll::Pending => Err(io::Error::other("operation unexpectedly yielded")),
    }
}

fn junction(link: &Path, target: &Path) -> io::Result<()> {
    let status = Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdout(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other("mklink /J failed"))
    }
}

fn put(
    folder: &mut FolderAdapter<Coordinated>,
    path: &str,
    bytes: &[u8],
) -> io::Result<Result<(), AdapterError>> {
    ready(folder.apply(Change::put(path, bytes.to_vec(), WriteGuard::Missing)))
        .map(|result| result.map(|_| ()))
}

#[test]
fn names_that_differ_only_by_case_never_overwrite_each_other() -> io::Result<()> {
    let workspace = tempdir()?;
    let mut folder = FolderAdapter::open(workspace.path(), config(), Coordinated)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(put(&mut folder, "notes/Idea.md", b"first")?, Ok(()));
    assert_eq!(
        put(&mut folder, "notes/idea.md", b"second")?,
        Err(AdapterError::PreconditionFailed)
    );
    assert_eq!(
        fs::read(workspace.path().join("Commonplace/notes/Idea.md"))?,
        b"first"
    );
    let listed = ready(folder.list())?.map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(listed.files.len(), 1);
    assert_eq!(listed.files[0].path, "notes/Idea.md");
    Ok(())
}

#[test]
fn names_windows_would_treat_as_devices_or_streams_are_refused() -> io::Result<()> {
    let workspace = tempdir()?;
    let mut folder = FolderAdapter::open(workspace.path(), config(), Coordinated)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    for path in [
        "con.md",
        "NUL.txt",
        "notes/com1.md",
        "LPT9",
        "CONIN$",
        "conout$.md",
        "com\u{b9}.md",
        "trailing.",
        "space ",
        "a?b.md",
        "a*b.md",
        "stream.md:hidden",
    ] {
        assert_eq!(
            put(&mut folder, path, b"x")?,
            Err(AdapterError::PermissionDenied),
            "{path}"
        );
    }
    let separator = format!("back{}slash.md", char::from(92_u8));
    assert_eq!(
        put(&mut folder, &separator, b"x")?,
        Err(AdapterError::PermissionDenied)
    );
    assert_eq!(put(&mut folder, "com10.md", b"x")?, Ok(()));
    assert_eq!(put(&mut folder, "console.md", b"x")?, Ok(()));
    Ok(())
}

#[test]
fn junctions_in_content_and_metadata_are_refused_and_nothing_leaves_the_root() -> io::Result<()> {
    let workspace = tempdir()?;
    let outside = tempdir()?;
    fs::write(outside.path().join("secret.md"), b"outside")?;
    let mut folder = FolderAdapter::open(workspace.path(), config(), Coordinated)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(put(&mut folder, "seed.md", b"x")?, Ok(()));
    junction(
        &workspace.path().join("Commonplace").join("jump"),
        outside.path(),
    )?;
    assert_eq!(
        put(&mut folder, "jump/planted.md", b"x")?,
        Err(AdapterError::PermissionDenied)
    );
    assert_eq!(
        ready(folder.get("jump/secret.md"))?,
        Err(AdapterError::PermissionDenied)
    );
    assert!(!outside.path().join("planted.md").exists());

    junction(&workspace.path().join("PSC").join("jump"), outside.path())?;
    assert!(ready(folder.metadata())?.is_err());
    assert_eq!(fs::read(outside.path().join("secret.md"))?, b"outside");
    Ok(())
}

#[test]
fn installs_leave_no_scratch_files_behind() -> io::Result<()> {
    let workspace = tempdir()?;
    let mut folder = FolderAdapter::open(workspace.path(), config(), Coordinated)
        .map_err(|error| io::Error::other(format!("{error:?}")))?;
    assert_eq!(put(&mut folder, "a.md", b"one")?, Ok(()));
    assert_eq!(
        put(&mut folder, "a.md", b"two")?,
        Err(AdapterError::PreconditionFailed)
    );
    let scratch = workspace.path().join("PSC/staging/commonplace/incoming");
    assert_eq!(fs::read_dir(scratch)?.count(), 0);
    Ok(())
}
