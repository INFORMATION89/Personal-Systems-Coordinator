//! Foreign-language bindings for consuming applications.

uniffi::setup_scaffolding!();

#[cfg(all(
    feature = "developer-tools",
    any(target_os = "macos", target_os = "linux")
))]
#[doc(hidden)]
pub mod developer_demo;

#[cfg(all(
    feature = "developer-tools",
    any(target_os = "macos", target_os = "linux")
))]
#[doc(hidden)]
pub mod developer_state;

#[cfg(all(
    feature = "developer-tools",
    any(target_os = "macos", target_os = "linux")
))]
#[doc(hidden)]
pub mod developer_connection;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
mod api;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
pub use api::*;
