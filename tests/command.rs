use cue::command::{CommandError, capture};
use std::{
    ffi::OsStr,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

fn shell(
    script: &str,
    limit: usize,
    deadline: Duration,
    cancel: &AtomicBool,
) -> Result<std::process::Output, CommandError> {
    capture(
        OsStr::new("/bin/sh"),
        &["-c", script],
        limit,
        deadline,
        cancel,
    )
}

#[test]
fn capture_preserves_exit_and_stdout_and_discards_child_diagnostics() {
    let out = shell(
        "printf '[]'; echo private >&2; exit 1",
        2,
        Duration::from_secs(1),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"[]");
    assert!(out.stderr.is_empty());
}

#[test]
fn cap_and_deadline_apply_to_reading_and_waiting_for_exit() {
    let live = AtomicBool::new(false);
    assert_eq!(
        shell("printf 'abc'", 2, Duration::from_secs(1), &live).unwrap_err(),
        CommandError::TooLarge
    );
    for script in ["exec sleep 10", "exec 1>&-; exec sleep 10"] {
        let start = Instant::now();
        assert_eq!(
            shell(script, 128, Duration::from_millis(75), &live).unwrap_err(),
            CommandError::TimedOut
        );
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}

#[test]
fn dismissing_an_invocation_reaps_its_provider_command() {
    let cancel = AtomicBool::new(false);
    thread::scope(|s| {
        let worker = s.spawn(|| shell("exec sleep 10", 8, Duration::from_secs(10), &cancel));
        thread::sleep(Duration::from_millis(30));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(worker.join().unwrap().unwrap_err(), CommandError::Cancelled);
    });
}

#[test]
fn cancelled_work_never_attempts_to_spawn_the_program() {
    let result = capture(
        OsStr::new("/nonexistent/cue-test/no-provider"),
        &[],
        32,
        Duration::from_secs(1),
        &AtomicBool::new(true),
    );
    assert_eq!(result.unwrap_err(), CommandError::Cancelled);
}
