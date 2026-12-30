#![cfg(target_os = "linux")]

use std::process::Command;

#[test]
fn startup_reports_a_window_failure_without_a_display_or_dialog_helper() {
    let output = Command::new(env!("CARGO_BIN_EXE_max"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env("PATH", "/dev/null")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("MAX could not start its window."),
        "{stderr}"
    );
    assert!(
        stderr.contains("Wayland or X11 desktop session"),
        "{stderr}"
    );
}
