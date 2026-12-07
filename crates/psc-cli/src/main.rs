//! Developer command-line tool and standalone sample consumer.

#![forbid(unsafe_code)]

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod connection;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod demo;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod state;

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
    match demo::run() {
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
        Inspection::Status => state::status(path),
        Inspection::Conflicts => state::conflicts(path),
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
    let Some(result) = run_connect(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    connection_result(result, "Connected.")
}

// `None` means the arguments did not match the usage text.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_connect(args: &[std::ffi::OsString]) -> Option<Result<(), String>> {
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
        return None;
    };
    let connection = connection::Connection {
        state: Path::new(state),
        app_id: app_id.to_str()?,
        app_folder: app_folder.to_str()?,
        device_id: device_id.to_str()?,
    };
    match (route.to_str(), options) {
        (Some("folder"), []) => Some(connection::connect_folder(&connection, Path::new(target))),
        (Some("github"), _) => {
            let (owner, repository) = target.to_str()?.split_once('/')?;
            let (branch, bootstrap) = github_options(options)?;
            let target = connection::GitHubTarget {
                owner,
                repository,
                branch,
                bootstrap,
            };
            Some(authorize_github(&connection, &target))
        }
        _ => None,
    }
}

// Optional branch, then optional `--bootstrap <workspace-uuid>`.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn github_options(options: &[std::ffi::OsString]) -> Option<(Option<&str>, Option<&str>)> {
    match options {
        [] => Some((None, None)),
        [branch] if branch != "--bootstrap" => Some((Some(branch.to_str()?), None)),
        [flag, id] if flag == "--bootstrap" => Some((None, Some(id.to_str()?))),
        [branch, flag, id] if flag == "--bootstrap" => {
            Some((Some(branch.to_str()?), Some(id.to_str()?)))
        }
        _ => None,
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn authorize_github(
    connection: &connection::Connection<'_>,
    target: &connection::GitHubTarget<'_>,
) -> Result<(), String> {
    use connection::{GitHubAuthorization, connect_github};

    match std::env::var("PSC_GITHUB_CLIENT_ID") {
        Ok(client_id) if !client_id.is_empty() => connect_github(
            connection,
            target,
            GitHubAuthorization::Device {
                client_id: &client_id,
                show_code: &|url, code| eprintln!("Open {url} in your browser and enter {code}."),
            },
        ),
        Ok(_) | Err(std::env::VarError::NotUnicode(_)) => Err("invalid_github_client_id".into()),
        Err(std::env::VarError::NotPresent) => github_token().and_then(|token| {
            connect_github(connection, target, GitHubAuthorization::AccessToken(&token))
        }),
    }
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
    connection_result(connection::disconnect(path), "Disconnected. Files kept.")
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
