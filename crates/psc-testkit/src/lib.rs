//! Offline scenario loading and deterministic test infrastructure.

#![forbid(unsafe_code)]

mod fixtures;
#[cfg(unix)]
#[doc(hidden)]
pub mod model;
#[cfg(unix)]
mod runner;

pub use fixtures::{InitialState, Scenario, load_scenarios};

use std::io;

use psc_adapter::memory::MemoryAdapter;
use time::{OffsetDateTime, SignedDuration, error::Parse, format_description::well_known::Rfc3339};

/// A clock advanced only by a scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FakeClock {
    now: OffsetDateTime,
}

impl FakeClock {
    /// Start from an RFC 3339 fixture timestamp.
    pub fn from_rfc3339(origin: &str) -> Result<Self, Parse> {
        Ok(Self {
            now: OffsetDateTime::parse(origin, &Rfc3339)?,
        })
    }

    /// Get the current scenario time.
    pub fn now(&self) -> OffsetDateTime {
        self.now
    }

    /// Advance by the specified duration. On overflow, keep the prior time.
    pub fn advance(&mut self, duration: SignedDuration) -> Option<OffsetDateTime> {
        let now = self.now.checked_add(duration)?;
        self.now = now;
        Some(now)
    }
}

/// Fresh clock and remote storage initialized from a scenario.
pub struct ScenarioEnvironment {
    /// Clock seeded from the fixture.
    pub clock: FakeClock,
    /// Remote storage with the initial files and scheduled faults.
    pub remote: MemoryAdapter,
}

/// Execution state reported by the runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The runner executed the scenario and checked its outcomes.
    Passed,
    /// The engine runner is unavailable on this platform.
    NotImplemented,
}

/// Execute and check a scenario on the supported offline engine platforms.
pub fn run_scenario(scenario: &Scenario) -> io::Result<Outcome> {
    let environment = scenario.prepare().map_err(io::Error::other)?;
    #[cfg(unix)]
    {
        runner::run(scenario, environment)?;
        Ok(Outcome::Passed)
    }
    #[cfg(not(unix))]
    {
        let _ = environment;
        Ok(Outcome::NotImplemented)
    }
}
