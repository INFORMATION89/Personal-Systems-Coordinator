//! Run the standalone sample through its command-line entry point.

#![cfg(any(target_os = "macos", target_os = "linux"))]
#![forbid(unsafe_code)]

use std::process::Command;

#[test]
fn demo_syncs_both_directions_and_keeps_both_edits() -> Result<(), Box<dyn std::error::Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_psc-cli"))
        .arg("demo")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    assert!(stdout.contains("First device uploaded 1 file"));
    assert!(stdout.contains("Second device downloaded 1 file"));
    assert!(stdout.contains("First device received 1 edit"));
    assert!(stdout.contains("Both devices kept both versions of 1 conflict"));
    Ok(())
}

#[test]
fn demo_rejects_path_arguments() -> Result<(), Box<dyn std::error::Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_psc-cli"))
        .args(["demo", "."])
        .output()?;
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    Ok(())
}
