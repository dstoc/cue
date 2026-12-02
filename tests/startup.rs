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

#[test]
fn version_prints_the_package_version_without_a_display_or_providers() {
    let output = Command::new(env!("CARGO_BIN_EXE_cue"))
        .env_clear()
        .env("WAYLAND_DISPLAY", "/nonexistent/cue-test/no-display")
        .arg("--version")
        .output()
        .expect("start Cue");
    assert!(output.status.success() && output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        concat!("cue ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
}
