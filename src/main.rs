mod pairing;
mod providers;
mod wayland;

use cue::palette::Effect;
use std::{error::Error, process::ExitCode};

fn run() -> Result<(), Box<dyn Error>> {
    let (effect, candidate) = wayland::run()?;
    if let Effect::Run {
        provider,
        id,
        action,
    } = effect
        && let Some(notice) = providers::activate(provider, &id, &action, candidate)?
    {
        eprintln!("cue: {notice}");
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
