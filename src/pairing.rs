//! A single ordinary-focus observation, kept only for this invocation of Cue.
use cue::{
    adapters::chrome,
    command::capture,
    stile::pairing::{Desktop, Ordinary, WindowSizes},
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
    visible_sizes: Option<WindowSizes>,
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
        let later = focused(deadline)?;
        if browser != later
            || !ordinary.same_window_as(&desktop.ordinary(deadline)?)
            || Instant::now() >= deadline
        {
            return None;
        }
        // A timed-out read leaves its IPC connection unusable. Isolate the optional read so
        // the connection for the proven ordinary pair is still available at handoff.
        let visible_sizes = browser
            .window_dimensions()
            .filter(|sizes| sizes.len() >= 3 && Some(*sizes) == later.window_dimensions())
            .and_then(|_| Desktop::connect()?.visible_chrome_sizes(&ordinary, deadline));
        Some(Self {
            desktop,
            ordinary,
            browser,
            other,
            visible_sizes,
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
        let deadline = self.expires.min(Instant::now() + OBSERVATION_BUDGET);
        let (target, anchor) = if reference == self.browser.window_ref {
            (&self.ordinary, None)
        } else if Some(reference) == self.browser.other_window_ref() {
            let Some(target) = &self.other else { return };
            (target, Some(&self.ordinary))
        } else {
            self.handoff_by_size(reference, deadline);
            return;
        };
        if windows(deadline)
            .is_some_and(|out| self.browser.still_live(out.status.code(), &out.stdout))
        {
            self.desktop.focus_if_live(target, anchor, deadline);
        }
    }

    fn handoff_by_size(&mut self, reference: &str, deadline: Instant) {
        let (Some(chrome), Some(stile)) = (self.browser.window_dimensions(), &self.visible_sizes)
        else {
            return;
        };
        let Some(target) = window_by_size(
            chrome,
            &self.browser.window_ref,
            stile,
            &self.ordinary.id,
            reference,
        ) else {
            return;
        };
        let Some(out) = windows(deadline) else { return };
        if self
            .browser
            .live_dimensions(out.status.code(), &out.stdout)
            .as_ref()
            == Some(chrome)
        {
            self.desktop
                .focus_if_sizes_match(&self.ordinary, target, stile, deadline);
        }
    }
}

fn window_by_size<'a>(
    chrome: &chrome::WindowDimensions,
    chrome_anchor: &str,
    stile: &'a WindowSizes,
    stile_anchor: &str,
    reference: &str,
) -> Option<&'a str> {
    if chrome.len() != stile.len() || reference == chrome_anchor {
        return None;
    }
    let outer = chrome.get(chrome_anchor)?;
    let observed = stile.get(stile_anchor)?;
    let frame = (
        outer.0.checked_sub(observed.0)?,
        outer.1.checked_sub(observed.1)?,
    );
    let content_size = |&(width, height): &(u16, u16)| {
        Some((width.checked_sub(frame.0)?, height.checked_sub(frame.1)?))
    };

    // Different decorations or scale conventions can invalidate the anchor's frame offset.
    // Require it to explain all windows, including the number of occurrences of each size.
    let mut predicted = chrome
        .values()
        .map(content_size)
        .collect::<Option<Vec<_>>>()?;
    let mut actual: Vec<_> = stile.values().copied().collect();
    predicted.sort_unstable();
    actual.sort_unstable();
    if predicted != actual {
        return None;
    }
    let target = content_size(chrome.get(reference)?)?;
    let (id, _) = stile.iter().find(|(_, size)| **size == target)?;
    // At least one axis must differ by 5% of the larger dimension from every alternative.
    let separated = |a: u16, b: u16| u32::from(a.abs_diff(b)) * 20 >= u32::from(a.max(b));
    (id != stile_anchor
        && stile.iter().all(|(other, size)| {
            other == id || separated(size.0, target.0) || separated(size.1, target.1)
        }))
    .then_some(id)
}

#[cfg(test)]
#[path = "../tests/support/window_sizes.rs"]
mod size_tests;
