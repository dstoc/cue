use std::process::Command;

#[test]
fn bootstrap_reports_its_status_without_a_desktop_session() {
    let output = Command::new(env!("CARGO_BIN_EXE_cue"))
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .expect("run cue");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"Cue is not implemented yet.\n");
}
