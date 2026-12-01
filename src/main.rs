mod wayland;

use std::process::ExitCode;

fn main() -> ExitCode {
    match wayland::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cue: {error}");
            ExitCode::FAILURE
        }
    }
}
