//! Developer command-line tool and standalone sample consumer.

#![forbid(unsafe_code)]

use std::process::ExitCode;

const USAGE: &str = "Usage: psc-cli demo";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (
        args.next().as_deref().and_then(|value| value.to_str()),
        args.next(),
    ) {
        (Some("demo"), None) => demo(),
        (Some("--help") | Some("-h") | None, None) => {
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
