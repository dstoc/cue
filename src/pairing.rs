//! A single ordinary-focus observation, kept only for this invocation of Cue.
use cue::{
    adapters::chrome,
    command::capture,
    stile::pairing::{Desktop, Ordinary, VisibleChrome, WindowSizes},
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
    browser: chrome::WindowObservation,
    other: Option<Ordinary>,
    visible_sizes: Option<VisibleChrome>,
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

fn browser_windows(deadline: Instant) -> Option<chrome::WindowObservation> {
    let out = windows(deadline)?;
    chrome::window_observation(out.status.code(), &out.stdout)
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
        // Starting in another application requires a complete visible Chrome inventory.
        // Skip the browser calls when Stile has fewer than two eligible Chrome windows.
        let outside_sizes = if ordinary.is_chrome() {
            None
        } else {
            Some(desktop.visible_chrome_sizes(&ordinary, deadline)?)
        };
        let browser = browser_windows(deadline)?;
        if ordinary.is_chrome() != browser.focused_ref().is_some() {
            return None;
        }
        // With exactly two browser windows on each side, the other window is a
        // plausible counterpart. Keep its observed ID, never a slot or list index.
        let other = browser
            .other_window_ref()
            .and_then(|_| desktop.other_chrome(&ordinary, deadline));
        let later = browser_windows(deadline)?;
        if browser != later
            || !ordinary.same_window_as(&desktop.ordinary(deadline)?)
            || Instant::now() >= deadline
        {
            return None;
        }
        let stable_sizes = browser
            .window_dimensions()
            .filter(|sizes| Some(*sizes) == later.window_dimensions());
        let visible_sizes = if let Some(outside) = outside_sizes {
            if outside.sizes.len() != stable_sizes?.len() {
                return None;
            }
            Some(outside)
        } else {
            // Isolate optional I/O so a timeout cannot spoil the ordinary pair's socket.
            stable_sizes
                .filter(|sizes| sizes.len() >= 3)
                .and_then(|_| Desktop::connect()?.visible_chrome_sizes(&ordinary, deadline))
        };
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
        let (target, anchor) = if Some(reference) == self.browser.focused_ref() {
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
        let anchor = self
            .browser
            .focused_ref()
            .map(|r| (r, self.ordinary.id.as_str()));
        let Some(target) = window_by_size(chrome, &stile.sizes, anchor, reference) else {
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

type Size = (u16, u16);

fn offset(outer: Size, observed: Size) -> (i32, i32) {
    (
        i32::from(outer.0) - i32::from(observed.0),
        i32::from(outer.1) - i32::from(observed.1),
    )
}

// At least 5% of the larger dimension on either axis distinguishes two windows.
fn apart(a: u16, b: u16) -> bool {
    u32::from(a.abs_diff(b)) * 20 >= u32::from(a.max(b))
}

fn window_by_size<'a>(
    chrome: &chrome::WindowDimensions,
    stile: &'a WindowSizes,
    anchor: Option<(&str, &str)>,
    reference: &str,
) -> Option<&'a str> {
    if chrome.len() < 2 || chrome.len() != stile.len() {
        return None;
    }
    let mut outer: Vec<_> = chrome.values().copied().collect();
    let mut observed: Vec<_> = stile.values().copied().collect();
    outer.sort_unstable();
    observed.sort_unstable();

    // A constant translation preserves lexicographic order. The first sizes determine the
    // only possible offset. Every remaining pair must independently agree with it.
    let frame = offset(outer[0], observed[0]);
    if !outer
        .iter()
        .zip(&observed)
        .all(|(&a, &b)| offset(a, b) == frame)
    {
        return None;
    }
    if let Some((browser_origin, desktop_origin)) = anchor {
        if reference == browser_origin
            || frame.0 < 0
            || frame.1 < 0
            || offset(*chrome.get(browser_origin)?, *stile.get(desktop_origin)?) != frame
        {
            return None;
        }
    } else {
        // Without a known pair every assignment must be clear, including the unselected
        // windows. Only windows close in sorted width can compete with the current one.
        for (i, &(width, height)) in observed.iter().enumerate() {
            if observed[i + 1..]
                .iter()
                .take_while(|&&(w, _)| !apart(width, w))
                .any(|&(_, h)| !apart(height, h))
            {
                return None;
            }
        }
    }
    let wanted = *chrome.get(reference)?;
    let (id, &target) = stile
        .iter()
        .find(|(_, size)| offset(wanted, **size) == frame)?;
    if anchor.is_some()
        && stile
            .iter()
            .any(|(other, &(w, h))| other != id && !apart(w, target.0) && !apart(h, target.1))
    {
        return None;
    }
    Some(id)
}

#[cfg(test)]
#[path = "../tests/support/window_sizes.rs"]
mod size_tests;
