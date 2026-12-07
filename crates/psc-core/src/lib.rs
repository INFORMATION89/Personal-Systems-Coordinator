//! Provider-neutral domain types and synchronization engine.

#![forbid(unsafe_code)]

pub mod config;
pub mod error;
pub mod metadata;
#[cfg(any(unix, windows))]
pub mod scanner;
#[cfg(any(unix, windows))]
pub mod sync;
#[cfg(any(unix, windows))]
pub mod workspace;
