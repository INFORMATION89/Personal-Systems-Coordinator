//! User-selected folder storage adapter.

#![forbid(unsafe_code)]

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
mod folder;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
mod rooted;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
pub use folder::{FolderAdapter, FolderConfig, FolderPlatform, Uncoordinated};

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
mod device;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
pub use device::DeviceFolder;
