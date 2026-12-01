//! Offline scenario loading and deterministic test infrastructure.

#![forbid(unsafe_code)]

mod fixtures;

pub use fixtures::{InitialState, Scenario, load_scenarios};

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
    /// The runner prepared the fixture and has no engine to execute it yet.
    NotImplemented,
}

/// Prepare the scenario and report its current execution state.
pub fn run_scenario(scenario: &Scenario) -> Result<Outcome, Parse> {
    let _environment = scenario.prepare()?;
    Ok(Outcome::NotImplemented)
}
