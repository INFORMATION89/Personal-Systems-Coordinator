//! User-selected folder storage adapter.

#![forbid(unsafe_code)]

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
mod folder;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
mod rooted;
#[cfg(target_os = "windows")]
#[path = "rooted_windows.rs"]
mod rooted;

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
pub use folder::{FolderAdapter, FolderConfig, FolderPlatform, Uncoordinated};

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
mod device;
#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
pub use device::{DeviceFolder, RemovalRecord};
