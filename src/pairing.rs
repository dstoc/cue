//! A single ordinary-focus observation, kept only for this invocation of Cue.
use cue::{
    adapters::chrome,
    command::capture,
    stile::pairing::{ChromeSizes, Desktop, Ordinary, WindowSizes},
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
    desktop_sizes: Option<ChromeSizes>,
    expires: Instant,
    expected_title: Option<String>,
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
        // Starting in another application requires a complete Chrome inventory.
        // Skip the browser calls if Stile has no eligible Chrome inventory.
        let outside_sizes = if ordinary.is_chrome() {
            None
        } else {
            Some(desktop.chrome_sizes(&ordinary, deadline)?)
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
        let desktop_sizes = if let Some(outside) = outside_sizes {
            if outside.sizes.len() != stable_sizes?.len()
                || (outside.has_stashed()
                    && desktop.chrome_sizes(&ordinary, deadline).as_ref() != Some(&outside))
            {
                return None;
            }
            Some(outside)
        } else {
            // Isolate optional I/O so a timeout cannot spoil the ordinary pair's socket.
            stable_sizes
                .filter(|sizes| sizes.len() >= 2 && other.is_none())
                .and_then(|sizes| {
                    let mut reader = Desktop::connect()?;
                    let observed = reader.chrome_sizes(&ordinary, deadline)?;
                    if observed.sizes.len() != sizes.len()
                        || (observed.has_stashed()
                            && reader.chrome_sizes(&ordinary, deadline).as_ref() != Some(&observed))
                    {
                        return None;
                    }
                    Some(observed)
                })
        };
        Some(Self {
            desktop,
            ordinary,
            browser,
            other,
            desktop_sizes,
            expires: start + MAX_AGE,
            expected_title: None,
        })
    }

    pub fn is_fresh(&self) -> bool {
        Instant::now() < self.expires
    }

    /// This extra profile-scoped read is only needed for a single stashed window.
    /// Take it after releasing the overlay and before activating the exact tab.
    pub fn prepare_single_restore(&mut self, tab_ref: &str) {
        self.expected_title = self.single_transition(tab_ref);
    }

    fn single_transition(&mut self, tab_ref: &str) -> Option<String> {
        let desktop = self.desktop_sizes.as_ref()?;
        let (_, observed, app, native_title) = desktop.single_stashed()?;
        let (reference, profile, window) = self.browser.single_window()?;
        let outer = *self.browser.window_dimensions()?.get(reference)?;
        if !compatible_size(outer, observed) {
            return None;
        }
        let deadline = self.expires.min(Instant::now() + OBSERVATION_BUDGET);
        let output = capture(
            OsStr::new("chromectl"),
            &["--profile", profile, "tabs", "--json"],
            256 * 1024,
            deadline.checked_duration_since(Instant::now())?,
            &AtomicBool::new(false),
        )
        .ok()?;
        let (before, after) = chrome::tab_title_transition(
            output.status.code(),
            &output.stdout,
            profile,
            window,
            tab_ref,
        )?;
        let suffix = native_title.strip_prefix(&before)?;
        let recognized_title = matches!(
            (app, suffix),
            (
                "google-chrome" | "google-chrome-stable",
                " - Google Chrome" | " - Google Chrome for Testing"
            ) | (
                "chromium" | "chromium-browser",
                " - Chromium" | " - Google Chrome for Testing"
            )
        );
        if !recognized_title
            || self.desktop.chrome_sizes(&self.ordinary, deadline).as_ref() != Some(desktop)
        {
            return None;
        }
        Some(after + suffix)
    }

    /// The tab may have moved after listing. Only Chrome's activation receipt names its window.
    pub fn handoff(&mut self, activated_window: Option<&str>) {
        let Some(reference) = activated_window else {
            return;
        };
        let deadline = self.expires.min(Instant::now() + OBSERVATION_BUDGET);
        let (target, anchor) = if Some(reference) == self.browser.focused_ref() {
            (&self.ordinary, None)
        } else if let Some(target) = self
            .other
            .as_ref()
            .filter(|_| Some(reference) == self.browser.other_window_ref())
        {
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
        let (Some(chrome), Some(stile)) = (self.browser.window_dimensions(), &self.desktop_sizes)
        else {
            return;
        };
        if stile.single_stashed().is_some() {
            if let Some(title) = self.expected_title.take()
                && self
                    .browser
                    .single_window()
                    .is_some_and(|(ref_id, _, _)| ref_id == reference)
                && windows(deadline).is_some_and(|out| {
                    self.browser
                        .live_dimensions(out.status.code(), &out.stdout)
                        .as_ref()
                        == Some(chrome)
                })
            {
                self.desktop
                    .restore_after_title_change(&self.ordinary, stile, title, deadline);
            }
            return;
        }
        let anchor = self
            .browser
            .focused_ref()
            .map(|r| (r, self.ordinary.id.as_str()));
        let strict = stile.has_stashed() || anchor.is_none();
        let Some(target) = window_by_size(chrome, &stile.sizes, anchor, reference, strict) else {
            return;
        };
        if stile.has_stashed() && !stile.is_stashed(target) {
            return;
        }
        let Some(out) = windows(deadline) else { return };
        if self
            .browser
            .live_dimensions(out.status.code(), &out.stdout)
            .as_ref()
            == Some(chrome)
        {
            if stile.is_stashed(target) {
                self.desktop
                    .restore_if_sizes_match(&self.ordinary, target, stile, deadline);
            } else {
                self.desktop
                    .focus_if_sizes_match(&self.ordinary, target, stile, deadline);
            }
        }
    }
}

type Size = (u16, u16);

// Chrome includes its frame. Require near-equal sizes on the same scale, with
// at most one eighth of the outer dimension accounting for decorations on either axis.
fn compatible_size(outer: Size, observed: Size) -> bool {
    [(outer.0, observed.0), (outer.1, observed.1)]
        .into_iter()
        .all(|(outer, content)| {
            outer >= content && u32::from(outer - content) * 8 <= u32::from(outer)
        })
}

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
    require_unique_inventory: bool,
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
    if let Some((browser_origin, desktop_origin)) = anchor
        && (reference == browser_origin
            || frame.0 < 0
            || frame.1 < 0
            || offset(*chrome.get(browser_origin)?, *stile.get(desktop_origin)?) != frame)
    {
        return None;
    }
    if require_unique_inventory {
        // Require clear separation for every assignment, including unselected windows.
        // Only windows close in sorted width can compete with the current one.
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
    if !require_unique_inventory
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
