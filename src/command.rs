//! Capture a short-lived provider command without blocking the Wayland event loop.
use std::{
    ffi::OsStr,
    io::{self, Read},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub enum CommandError {
    Unavailable,
    TimedOut,
    TooLarge,
    Cancelled,
}

pub fn capture(
    program: &OsStr,
    args: &[&str],
    limit: usize,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<Output, CommandError> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(CommandError::Cancelled);
    }
    let deadline = Instant::now() + timeout;
    let (mut reader, writer) = UnixStream::pair().map_err(|_| CommandError::Unavailable)?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(OwnedFd::from(writer)))
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CommandError::Unavailable)?;
    let result = (|| {
        let mut stdout = Vec::new();
        let mut chunk = [0; 16 * 1024];
        let mut eof = false;
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err(CommandError::Cancelled);
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err(CommandError::TimedOut);
            }
            let tick = wait.min(Duration::from_millis(15));
            if eof {
                if let Some(status) = child.try_wait().map_err(|_| CommandError::Unavailable)? {
                    return Ok(Output {
                        status,
                        stdout,
                        stderr: Vec::new(),
                    });
                }
                thread::sleep(tick);
            } else {
                reader
                    .set_read_timeout(Some(tick))
                    .map_err(|_| CommandError::Unavailable)?;
                match reader.read(&mut chunk) {
                    Ok(0) => eof = true,
                    Ok(count) if count <= limit - stdout.len() => {
                        stdout.extend_from_slice(&chunk[..count])
                    }
                    Ok(_) => return Err(CommandError::TooLarge),
                    Err(err)
                        if matches!(
                            err.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) => {}
                    Err(_) => return Err(CommandError::Unavailable),
                }
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
