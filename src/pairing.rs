//! A single ordinary-focus observation, kept only for this invocation of Cue.
use cue::{
    adapters::chrome,
    command::capture,
    stile::pairing::{Desktop, Ordinary},
};
use std::{
    ffi::OsStr,
    process::Output,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const OBSERVATION_BUDGET: Duration = Duration::from_millis(150);
const MAX_AGE: Duration = Duration::from_secs(15);

pub struct Candidate {
    desktop: Desktop,
    ordinary: Ordinary,
    browser: chrome::FocusedWindow,
    other: Option<Ordinary>,
    expires: Instant,
}

fn windows(deadline: Instant) -> Option<Output> {
    capture(
        OsStr::new("chromectl"),
        &chrome::WINDOWS_ARGS,
        256 * 1024,
        deadline.checked_duration_since(Instant::now())?,
        &AtomicBool::new(false),
    )
    .ok()
}

fn focused(deadline: Instant) -> Option<chrome::FocusedWindow> {
    let out = windows(deadline)?;
    chrome::focused_window(out.status.code(), &out.stdout)
}

impl Candidate {
    /// Both browser samples and both desktop samples precede Cue's exclusive layer.
    pub fn observe() -> Option<Self> {
        if std::env::var_os("CUE_CHROME_PAIRING").as_deref() == Some(OsStr::new("0")) {
            return None;
        }
        let start = Instant::now();
        let deadline = start + OBSERVATION_BUDGET;
        let mut desktop = Desktop::connect()?;
        let ordinary = desktop.ordinary(deadline)?;
        let browser = focused(deadline)?;
        // With exactly two browser windows on each side, the other window is a
        // plausible counterpart. Keep its observed ID, never a slot or list index.
        let other = browser
            .other_window_ref()
            .and_then(|_| desktop.other_chrome(&ordinary, deadline));
        if browser != focused(deadline)? || !ordinary.same_window_as(&desktop.ordinary(deadline)?) {
            return None;
        }
        (Instant::now() < deadline).then_some(Self {
            desktop,
            ordinary,
            browser,
            other,
            expires: start + MAX_AGE,
        })
    }

    pub fn is_fresh(&self) -> bool {
        Instant::now() < self.expires
    }

    /// The tab may have moved after listing. Only Chrome's activation receipt names its window.
    pub fn handoff(&mut self, activated_window: Option<&str>) {
        let Some(reference) = activated_window else {
            return;
        };
        let (target, anchor) = if reference == self.browser.window_ref {
            (&self.ordinary, None)
        } else if Some(reference) == self.browser.other_window_ref() {
            let Some(target) = &self.other else { return };
            (target, Some(&self.ordinary))
        } else {
            return;
        };
        let deadline = self.expires.min(Instant::now() + OBSERVATION_BUDGET);
        if windows(deadline)
            .is_some_and(|out| self.browser.still_live(out.status.code(), &out.stdout))
        {
            self.desktop.focus_if_live(target, anchor, deadline);
        }
    }
}
