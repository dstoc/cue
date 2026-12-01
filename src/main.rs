mod providers;
mod wayland;

use cue::palette::{Effect, LoadError};
use std::{error::Error, process::ExitCode};

fn run() -> Result<(), Box<dyn Error>> {
    if let Effect::Run {
        provider,
        id,
        action,
    } = wayland::run()?
    {
        providers::activate(provider, &id, &action).map_err(|why| match why {
            LoadError::TimedOut => "Stile timed out while switching targets",
            LoadError::Unavailable => "Stile could not switch to the selected target",
        })?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cue: {error}");
            ExitCode::FAILURE
        }
    }
}
