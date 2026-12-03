//! Developer command-line tool and standalone sample consumer.

#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "Usage:
  psc-cli demo
  psc-cli status <state.sqlite>
  psc-cli conflicts <state.sqlite>
  psc-cli connect <state.sqlite> <app-id> <app-folder> <device-uuid> folder <root>
  psc-cli connect <state.sqlite> <app-id> <app-folder> <device-uuid> github <owner/repo> [branch] [--bootstrap <workspace-uuid>]
  psc-cli disconnect <state.sqlite>

For GitHub, set PSC_GITHUB_CLIENT_ID for device sign-in or pipe a test access token to standard input.";

enum Inspection {
    Status,
    Conflicts,
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    if command.as_deref() == Some(OsStr::new("connect")) {
        return connect(&args.collect::<Vec<_>>());
    }
    let argument = args.next();
    match (command.as_deref(), argument.as_deref(), args.next()) {
        (Some(command), Some(path), None) if command == OsStr::new("status") => {
            inspect(Inspection::Status, Path::new(path))
        }
        (Some(command), Some(path), None) if command == OsStr::new("conflicts") => {
            inspect(Inspection::Conflicts, Path::new(path))
        }
        (Some(command), Some(path), None) if command == OsStr::new("disconnect") => {
            disconnect(Path::new(path))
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn connect(args: &[std::ffi::OsString]) -> ExitCode {
    use psc_ffi::developer_connection::{
        Connection, GitHubAuthorization, connect_folder, connect_github,
    };

    let usage_error = || {
        eprintln!("{USAGE}");
        ExitCode::from(2)
    };
    let [
        state,
        app_id,
        app_folder,
        device_id,
        route,
        target,
        options @ ..,
    ] = args
    else {
        return usage_error();
    };
    let (Some(app_id), Some(app_folder), Some(device_id)) =
        (app_id.to_str(), app_folder.to_str(), device_id.to_str())
    else {
        return usage_error();
    };
    let connection = Connection {
        state: Path::new(state),
        app_id,
        app_folder,
        device_id,
    };
    let result = match (route.to_str(), options) {
        (Some("folder"), []) => connect_folder(&connection, Path::new(target)),
        (Some("github"), _) => {
            let Some((owner, repo)) = target.to_str().and_then(|name| name.split_once('/')) else {
                return usage_error();
            };
            let (branch, bootstrap) = match options {
                [] => (None, None),
                [branch] if branch != "--bootstrap" => match branch.to_str() {
                    Some(branch) => (Some(branch), None),
                    None => return usage_error(),
                },
                [flag, id] if flag == "--bootstrap" => match id.to_str() {
                    Some(id) => (None, Some(id)),
                    None => return usage_error(),
                },
                [branch, flag, id] if flag == "--bootstrap" => match (branch.to_str(), id.to_str())
                {
                    (Some(branch), Some(id)) => (Some(branch), Some(id)),
                    _ => return usage_error(),
                },
                _ => return usage_error(),
            };
            match std::env::var("PSC_GITHUB_CLIENT_ID") {
                Ok(client_id) if !client_id.is_empty() => connect_github(
                    &connection,
                    owner,
                    repo,
                    branch,
                    bootstrap,
                    GitHubAuthorization::Device {
                        client_id: &client_id,
                        show_code: &|url, code| {
                            eprintln!("Open {url} in your browser and enter {code}.")
                        },
                    },
                ),
                Ok(_) | Err(std::env::VarError::NotUnicode(_)) => {
                    Err("invalid_github_client_id".into())
                }
                Err(std::env::VarError::NotPresent) => github_token().and_then(|token| {
                    connect_github(
                        &connection,
                        owner,
                        repo,
                        branch,
                        bootstrap,
                        GitHubAuthorization::AccessToken(&token),
                    )
                }),
            }
        }
        _ => return usage_error(),
    };
    connection_result(result, "Connected.")
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn github_token() -> Result<String, String> {
    use std::io::{BufRead, IsTerminal, Read, stdin};

    let input = stdin();
    if input.is_terminal() {
        return Err(
            "set PSC_GITHUB_CLIENT_ID or pipe a test access token to standard input".into(),
        );
    }
    // Only one short line is accepted. A token is never an argument or an output.
    const TOKEN_INPUT_LIMIT: u64 = 4096;
    let mut token = String::new();
    if !matches!(
        input.lock().take(TOKEN_INPUT_LIMIT).read_line(&mut token),
        Ok(1..)
    ) || token.len() as u64 >= TOKEN_INPUT_LIMIT
    {
        return Err("invalid_github_token".into());
    }
    token.truncate(token.trim_end_matches(['\r', '\n']).len());
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return Err("invalid_github_token".into());
    }
    Ok(token)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn disconnect(path: &Path) -> ExitCode {
    connection_result(
        psc_ffi::developer_connection::disconnect(path),
        "Disconnected. Files kept.",
    )
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn connection_result(result: Result<(), String>, success: &str) -> ExitCode {
    match result {
        Ok(()) => {
            println!("{success}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn connect(_args: &[std::ffi::OsString]) -> ExitCode {
    eprintln!("Connecting a route requires macOS or Linux.");
    ExitCode::FAILURE
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn disconnect(_path: &Path) -> ExitCode {
    eprintln!("Disconnecting a route requires macOS or Linux.");
    ExitCode::FAILURE
}
