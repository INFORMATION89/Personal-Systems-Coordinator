//! Provider-neutral domain types and synchronization engine.

#![forbid(unsafe_code)]

pub mod config;
pub mod error;
pub mod metadata;
#[cfg(unix)]
pub mod scanner;
#[cfg(unix)]
pub mod sync;
#[cfg(unix)]
pub mod workspace;
