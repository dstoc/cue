use std::{
    ffi::OsStr,
    process::Output,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use crate::pairing::Candidate;
use calloop::channel::{self, Channel};
use cue::{
    adapters::{Error, chrome, recent, richclip, synced},
    command::{CommandError, capture},
    palette::{Icon, Item, LoadError},
    stile,
};

fn stile_command(args: &[&str], cancelled: &AtomicBool) -> Result<Vec<u8>, LoadError> {
    let output = capture(
        OsStr::new("stile"),
        args,
        1024 * 1024,
        Duration::from_secs(2),
        cancelled,
    )
    .map_err(|error| match error {
        CommandError::TimedOut => LoadError::TimedOut,
        _ => LoadError::Unavailable,
    })?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(LoadError::Unavailable)
    }
}

fn chromectl(args: &[&str], limit: usize, cancelled: &AtomicBool) -> Result<Output, Error> {
    // chromectl has a two-second budget shared by all profiles. Allow time for CLI startup and output.
    capture(
        OsStr::new("chromectl"),
        args,
        limit,
        Duration::from_secs(3),
        cancelled,
    )
    .map_err(command_error)
}

fn command_error(error: CommandError) -> Error {
    match error {
        CommandError::TimedOut => Error::TimedOut,
        CommandError::TooLarge => Error::TooLarge,
        CommandError::Unavailable | CommandError::Cancelled => Error::Unavailable,
    }
}

fn richclip_command(args: &[&str], limit: usize, cancel: &AtomicBool) -> Result<Output, Error> {
    capture(
        OsStr::new("richclip"),
        args,
        limit,
        Duration::from_secs(2),
        cancel,
    )
    .map_err(command_error)
}

pub const CLIPBOARD: &str = "clipboard";
pub const RECENT: &str = "recent";
pub const SYNCED: &str = "synced";

#[derive(Clone, Copy)]
pub enum Source {
    Stile(stile::Source),
    Chrome,
    Clipboard,
    Recent,
    Synced,
}

pub struct Snapshot {
    pub rows: Result<Vec<Item>, LoadError>,
    pub notice: Option<&'static str>,
}

impl Source {
    /// Start these providers when Cue opens. User-entered Chrome scopes load separately.
    pub const ALL: [Self; 4] = [
        Self::Stile(stile::Source::Windows),
        Self::Stile(stile::Source::Workspaces),
        Self::Chrome,
        Self::Clipboard,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Stile(source) => source.provider(),
            Self::Chrome => "chrome",
            Self::Clipboard => CLIPBOARD,
            Self::Recent => RECENT,
            Self::Synced => SYNCED,
        }
    }

    fn failed(self, error: Error) -> Snapshot {
        Snapshot {
            rows: Err(if error == Error::TimedOut {
                LoadError::TimedOut
            } else {
                LoadError::Unavailable
            }),
            notice: match self {
                Self::Stile(_) => None,
                Self::Chrome => Some(chrome::load_error(error)),
                Self::Clipboard => Some(richclip::load_error(error)),
                Self::Recent => Some(recent::list_error(error)),
                Self::Synced => Some(synced::list_error(error)),
            },
        }
    }

    fn load(self, cancel: &AtomicBool) -> Snapshot {
        let mut snapshot = match self {
            Self::Stile(source) => Snapshot {
                rows: source.load(|args| stile_command(args, cancel)),
                notice: None,
            },
            Self::Chrome => {
                // A snapshot can contain several profiles of up to 8 MiB each.
                let tabs = chromectl(&chrome::LIST_ARGS, 32 * 1024 * 1024, cancel)
                    .and_then(|out| chrome::tabs(out.status.code(), &out.stdout));
                match tabs {
                    Ok(tabs) => {
                        let notice = tabs.notice();
                        Snapshot {
                            rows: Ok(tabs.items),
                            notice,
                        }
                    }
                    Err(error) => self.failed(error),
                }
            }
            Self::Clipboard => {
                match richclip_command(&richclip::LIST_ARGS, 1024 * 1024, cancel)
                    .and_then(|out| richclip::list(out.status.code(), &out.stdout))
                {
                    Ok(items) => Snapshot {
                        rows: Ok(items),
                        notice: None,
                    },
                    Err(error) => self.failed(error),
                }
            }
            Self::Synced => {
                match chromectl(&synced::LIST_ARGS, 32 * 1024 * 1024, cancel)
                    .and_then(|out| synced::list(out.status.code(), &out.stdout))
                {
                    Ok(list) => Snapshot {
                        rows: Ok(list.items),
                        notice: list.notice,
                    },
                    Err(error) => self.failed(error),
                }
            }
            Self::Recent => {
                match chromectl(&recent::LIST_ARGS, 32 * 1024 * 1024, cancel)
                    .and_then(|out| recent::list(out.status.code(), &out.stdout))
                {
                    Ok(list) => Snapshot {
                        rows: Ok(list.items),
                        notice: list.notice,
                    },
                    Err(error) => self.failed(error),
                }
            }
        };
        let icon = match self {
            Source::Stile(stile::Source::Windows) => Icon::Window,
            Source::Stile(stile::Source::Workspaces) => Icon::Workspace,
            Source::Chrome => Icon::Tab,
            Source::Clipboard => Icon::Clipboard,
            Source::Recent | Source::Synced => return snapshot, // The adapter assigns per-row icons.
        };
        if let Ok(items) = &mut snapshot.rows {
            for item in items {
                item.icon = icon;
            }
        }
        snapshot
    }

    pub fn unavailable(self) -> Snapshot {
        self.failed(Error::Unavailable)
    }

    fn activate(
        self,
        id: &str,
        action: &str,
        candidate: Option<Candidate>,
    ) -> Result<Option<&'static str>, &'static str> {
        let cancelled = AtomicBool::new(false);
        match self {
            Self::Stile(source) => source
                .activate(id, action, |args| stile_command(args, &cancelled))
                .map(|()| None)
                .map_err(|why| match why {
                    LoadError::TimedOut => "Stile timed out while switching targets",
                    LoadError::Unavailable => "Stile could not switch to the selected target",
                }),
            Self::Chrome => {
                let args = chrome::focus_args(id).map_err(chrome::focus_error)?;
                if let Some(mut pair) = candidate.filter(Candidate::is_fresh) {
                    pair.prepare_single_restore(args[1]);
                    let out = chromectl(
                        &[args[0], args[1], "--window-receipt", "--json"],
                        64 * 1024,
                        &cancelled,
                    )
                    .map_err(chrome::focus_error)?;
                    let receipt = chrome::focus_with_receipt(out.status.code(), &out.stdout)
                        .map_err(chrome::focus_error)?;
                    pair.handoff(receipt.activated_window_ref.as_deref());
                    return Ok(receipt.outcome.notice());
                }
                let out = chromectl(&args, 64 * 1024, &cancelled).map_err(chrome::focus_error)?;
                chrome::focus(out.status.code(), &out.stdout)
                    .map(|outcome| outcome.notice())
                    .map_err(chrome::focus_error)
            }
            Self::Clipboard => Err("clipboard items cannot be focused"),
            Self::Synced => {
                let args = synced::open_args(id).map_err(synced::open_error)?;
                let out = chromectl(&args, 64 * 1024, &cancelled).map_err(synced::open_error)?;
                synced::opened(out.status.code(), &out.stdout)
                    .map(|()| None)
                    .map_err(synced::open_error)
            }
            Self::Recent => {
                let args = recent::restore_args(id).map_err(recent::restore_error)?;
                let out = chromectl(&args, 64 * 1024, &cancelled).map_err(recent::restore_error)?;
                recent::restored(id, out.status.code(), &out.stdout)
                    .map(|()| None)
                    .map_err(recent::restore_error)
            }
        }
    }
}

#[derive(Default)]
pub struct Jobs {
    cancelled: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl Jobs {
    pub fn snapshot(&mut self, source: Source) -> Channel<Snapshot> {
        self.spawn(source.id(), move |cancel| source.load(cancel))
    }

    pub fn restore(&mut self, id: String) -> Channel<Result<(), Error>> {
        self.spawn("restore", move |cancel| {
            let args = richclip::restore_args(&id)?;
            let out = richclip_command(&args, 64 * 1024, cancel)?;
            richclip::restore(out.status.code())
        })
    }

    pub fn delete(&mut self, id: String) -> Channel<Result<(), Error>> {
        self.spawn("delete", move |cancel| {
            let args = richclip::delete_args(&id)?;
            let out = richclip_command(&args, 4096, cancel)?;
            match out.status.code() {
                Some(0) => Ok(()),
                Some(2) => Err(Error::StaleTarget),
                _ => Err(Error::Unavailable),
            }
        })
    }

    fn spawn<T: Send + 'static>(
        &mut self,
        name: &str,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
    ) -> Channel<T> {
        let (tx, rx) = channel::channel();
        let cancel = self.cancelled.clone();
        // A closed channel without a reply reports a worker that could not start or finish.
        if let Ok(worker) = thread::Builder::new()
            .name(format!("cue-{name}"))
            .spawn(move || {
                let _ = tx.send(work(&cancel));
            })
        {
            self.workers.push(worker);
        }
        rx
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum PreviewTarget {
    Image(String),
    Text { id: String, mime: String },
}

pub enum PreviewResult {
    Image(cairo::ImageSurfaceDataOwned),
    Text { mime: String, body: String },
}

/// Start only one selected preview. A cache filesystem read cannot hold up dismissal.
pub struct PreviewJob {
    cancel: Arc<AtomicBool>,
    producer_done: std::sync::mpsc::Receiver<()>,
}

impl PreviewJob {
    pub fn start(target: PreviewTarget) -> (Self, Channel<Option<PreviewResult>>) {
        let (finished, producer_done) = std::sync::mpsc::channel::<()>();
        let (tx, rx) = channel::channel();
        let job = Self {
            cancel: Arc::default(),
            producer_done,
        };
        let cancel = job.cancel.clone();
        let _ = thread::Builder::new()
            .name("cue-preview".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                let current =
                    || !cancel.load(Ordering::Relaxed) && std::time::Instant::now() < deadline;
                let preview = match target {
                    PreviewTarget::Image(id) => {
                        let output = richclip_command(&["thumbnail", &id], 4096, &cancel);
                        drop(finished);
                        output
                            .ok()
                            .filter(|out| out.status.success() && current())
                            .and_then(|out| {
                                richclip::thumbnail::read(
                                    &richclip::thumbnail::cache_root()?,
                                    &id,
                                    &out.stdout,
                                )
                            })
                            .map(PreviewResult::Image)
                    }
                    PreviewTarget::Text { id, mime } => {
                        let output = richclip_command(
                            &["decode", &id, &mime],
                            richclip::TEXT_LIMIT,
                            &cancel,
                        );
                        drop(finished);
                        output
                            .ok()
                            .filter(|out| out.status.success())
                            .and_then(|out| String::from_utf8(out.stdout).ok())
                            .map(|body| PreviewResult::Text { mime, body })
                    }
                };
                let _ = tx.send(preview.filter(|_| current()));
            });
        (job, rx)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for PreviewJob {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.producer_done.recv();
    }
}

pub fn activate(
    provider: &str,
    id: &str,
    action: &str,
    candidate: Option<Candidate>,
) -> Result<Option<&'static str>, &'static str> {
    match (provider, action) {
        (RECENT, "restore") => return Source::Recent.activate(id, action, None),
        (SYNCED, "open-synced") => return Source::Synced.activate(id, action, None),
        _ => {}
    }
    Source::ALL
        .into_iter()
        .find(|source| {
            source.id() == provider
                && (action == "focus"
                    || (action == "restore"
                        && matches!(source, Source::Stile(stile::Source::Windows))))
        })
        .ok_or("unknown action")?
        .activate(id, action, candidate)
}
