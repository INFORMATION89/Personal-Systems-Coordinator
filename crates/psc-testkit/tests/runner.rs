//! Exercise the CLI against the checked-in fixture corpus.

#![forbid(unsafe_code)]

use std::io;
use std::path::Path;
use std::process::Command;

use psc_testkit::{FakeClock, Outcome, load_scenarios, run_scenario};
use time::SignedDuration;

#[test]
fn loads_and_reports_every_checked_in_scenario() -> Result<(), Box<dyn std::error::Error>> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let scenarios = load_scenarios(&directory)?;
    let json_count = std::fs::read_dir(&directory)?
        .collect::<io::Result<Vec<_>>>()?
        .iter()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .count();
    assert!(json_count > 0);
    assert_eq!(scenarios.len(), json_count);
    let outcomes = scenarios
        .iter()
        .map(run_scenario)
        .collect::<io::Result<Vec<_>>>()?;
    #[cfg(unix)]
    assert_eq!(
        outcomes
            .iter()
            .filter(|&&outcome| outcome == Outcome::Passed)
            .count(),
        13
    );

    let output = Command::new(env!("CARGO_BIN_EXE_psc-testkit"))
        .arg(directory)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let mut expected = scenarios
        .iter()
        .zip(outcomes)
        .map(|(scenario, outcome)| {
            let status = match outcome {
                Outcome::Passed => "passed",
                Outcome::NotImplemented => "not implemented",
            };
            format!("{}: {status}", scenario.id)
        })
        .collect::<Vec<_>>();
    expected.push(format!("{json_count} scenarios loaded"));
    assert_eq!(stdout.lines().collect::<Vec<_>>(), expected);
    Ok(())
}

#[test]
fn clock_uses_the_fixture_time_and_only_changes_when_advanced() -> Result<(), time::error::Parse> {
    let mut clock = FakeClock::from_rfc3339("2026-01-01T12:00:00Z")?;
    let before = clock.now();
    let elapsed = SignedDuration::days(91) + SignedDuration::seconds(60);
    assert_eq!(clock.advance(elapsed), before.checked_add(elapsed));
    assert_eq!(clock.now() - before, elapsed);
    Ok(())
}
