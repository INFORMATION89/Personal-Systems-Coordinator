//! Command-line entry point for the offline scenario runner.

#![forbid(unsafe_code)]

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use psc_testkit::{Outcome, load_scenarios, run_scenario};

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let directory = args
        .next()
        .map_or_else(|| PathBuf::from("fixtures"), PathBuf::from);
    if args.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: psc-testkit [fixture-directory]",
        )
        .into());
    }
    let scenarios = load_scenarios(&directory)?;
    let mut stdout = io::stdout().lock();
    for scenario in &scenarios {
        match run_scenario(scenario).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {error}", scenario.id),
            )
        })? {
            Outcome::Passed => writeln!(stdout, "{}: passed", scenario.id)?,
            Outcome::NotImplemented => writeln!(stdout, "{}: not implemented", scenario.id)?,
        }
    }
    writeln!(stdout, "{} scenarios loaded", scenarios.len())?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "{error}");
            ExitCode::FAILURE
        }
    }
}
