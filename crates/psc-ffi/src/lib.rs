//! Foreign-language bindings for consuming applications.

#[cfg(all(
    feature = "developer-demo",
    any(target_os = "macos", target_os = "linux")
))]
#[doc(hidden)]
pub mod developer_demo;
