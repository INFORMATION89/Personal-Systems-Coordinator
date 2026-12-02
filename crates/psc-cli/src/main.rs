//! Developer command-line tool and standalone sample consumer.

#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "Usage: psc-cli demo | status <state.sqlite> | conflicts <state.sqlite>";

enum Inspection {
    Status,
    Conflicts,
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    let argument = args.next();
    match (command.as_deref(), argument.as_deref(), args.next()) {
        (Some(command), Some(path), None) if command == OsStr::new("status") => {
            inspect(Inspection::Status, Path::new(path))
        }
        (Some(command), Some(path), None) if command == OsStr::new("conflicts") => {
            inspect(Inspection::Conflicts, Path::new(path))
        }
        (Some(command), None, None) if command == OsStr::new("demo") => demo(),
        (None, None, None) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        (Some(command), None, None)
            if command == OsStr::new("--help") || command == OsStr::new("-h") =>
        {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn demo() -> ExitCode {
    match psc_ffi::developer_demo::run() {
        Ok(result) => {
            println!("First device uploaded {} file(s).", result.initial_uploads);
            println!(
                "Second device downloaded {} file(s).",
                result.initial_downloads
            );
            println!("First device received {} edit(s).", result.returned_edits);
            println!(
                "Both devices kept both versions of {} conflict(s).",
                result.preserved_conflicts
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Folder demo failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn demo() -> ExitCode {
    eprintln!("The folder demo requires macOS or Linux.");
    ExitCode::FAILURE
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn inspect(command: Inspection, path: &Path) -> ExitCode {
    let result = match command {
        Inspection::Status => psc_ffi::developer_state::status(path),
        Inspection::Conflicts => psc_ffi::developer_state::conflicts(path),
    };
    match result {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn inspect(_command: Inspection, _path: &Path) -> ExitCode {
    eprintln!("Inspecting state requires macOS or Linux.");
    ExitCode::FAILURE
}
