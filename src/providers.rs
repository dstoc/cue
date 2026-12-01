use std::{
    ffi::OsStr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use calloop::channel::{self, Channel};
use cue::{
    command::{CommandError, capture},
    palette::{Item, LoadError},
    stile::Source,
};

const TIMEOUT: Duration = Duration::from_secs(2);
const MAX_OUTPUT: usize = 1024 * 1024;

fn stile(args: &[&str], cancelled: &AtomicBool) -> Result<Vec<u8>, LoadError> {
    let output =
        capture(OsStr::new("stile"), args, MAX_OUTPUT, TIMEOUT, cancelled).map_err(|error| {
            match error {
                CommandError::TimedOut => LoadError::TimedOut,
                _ => LoadError::Unavailable,
            }
        })?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(LoadError::Unavailable)
    }
}

#[derive(Default)]
pub struct Queries {
    cancelled: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Queries {
    pub fn start(&mut self, source: Source) -> Channel<Result<Vec<Item>, LoadError>> {
        let (tx, rx) = channel::channel();
        let cancel = self.cancelled.clone();
        // If the worker cannot start, its closed channel marks this source unavailable.
        if let Ok(worker) = thread::Builder::new()
            .name(format!("cue-{}", source.provider()))
            .spawn(move || {
                let items = source.load(|args| stile(args, &cancel));
                let _ = tx.send(items);
            })
        {
            self.workers.push(worker);
        }
        rx
    }
}

impl Drop for Queries {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

pub fn activate(provider: &str, id: &str, action: &str) -> Result<(), LoadError> {
    let source = [Source::Windows, Source::Workspaces]
        .into_iter()
        .find(|source| source.provider() == provider && action == "focus")
        .ok_or(LoadError::Unavailable)?;
    let cancelled = AtomicBool::new(false);
    source.activate(id, |args| stile(args, &cancelled))
}
