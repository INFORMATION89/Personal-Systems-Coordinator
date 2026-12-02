//! Offline scenario loading and deterministic test infrastructure.

#![forbid(unsafe_code)]

mod fixtures;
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
    /// The scenario depends on work after the current sync cycle.
    NotImplemented,
}

/// Run supported offline scenarios or prepare fixtures for later engine steps.
pub fn run_scenario(scenario: &Scenario) -> io::Result<Outcome> {
    let environment = scenario.prepare().map_err(io::Error::other)?;
    #[cfg(unix)]
    if runner::supports(&scenario.id) {
        runner::run(scenario, environment)?;
        return Ok(Outcome::Passed);
    }
    let _ = environment;
    Ok(Outcome::NotImplemented)
}
