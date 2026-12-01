mod providers;
mod wayland;

use cue::palette::Effect;
use std::{error::Error, process::ExitCode};

fn run() -> Result<(), Box<dyn Error>> {
    if let Effect::Run {
        provider,
        id,
        action,
    } = wayland::run()?
        && let Some(notice) = providers::activate(provider, &id, &action)?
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
