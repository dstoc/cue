use std::process::Command;

#[test]
fn missing_display_reports_a_connection_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_cue"))
        .env_remove("WAYLAND_SOCKET")
        .env("WAYLAND_DISPLAY", "/nonexistent/cue-test/no-display")
        .output()
        .expect("start Cue");
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("connect to Wayland"));
}
