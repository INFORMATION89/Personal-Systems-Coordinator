//! Foreign-language bindings for consuming applications.

uniffi::setup_scaffolding!();

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
mod api;

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    target_os = "android",
    target_os = "windows"
))]
pub use api::*;

/// Settings mappings shared with the developer command-line tool. Not part of the SDK.
#[cfg(all(
    feature = "developer-tools",
    any(target_os = "macos", target_os = "linux")
))]
#[doc(hidden)]
pub mod developer {
    pub use crate::api::config::{http_settings, repository_config};
}
