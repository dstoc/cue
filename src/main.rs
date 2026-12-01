mod providers;
mod wayland;

use cue::palette::Effect;
use std::process::ExitCode;

fn main() -> ExitCode {
    match wayland::run() {
        Ok(Effect::Run { .. }) => {
            eprintln!("cue: no adapter for the selected action");
            ExitCode::FAILURE
        }
        Ok(Effect::Dismiss | Effect::Stay) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cue: {error}");
            ExitCode::FAILURE
        }
    }
}
