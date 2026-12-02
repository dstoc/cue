//! A single ordinary-focus observation, kept only for this invocation of Cue.
use cue::{
    adapters::chrome,
    command::capture,
    stile::pairing::{ChromeInventory, ChromeSizes, Desktop, Ordinary, StashedWindow, WindowSizes},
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
    browser: chrome::WindowObservation,
    target: Match,
    expires: Instant,
}

enum Match {
    Single(StashedWindow),
    Ordinary {
        origin: Ordinary,
        other: Option<Ordinary>,
        sizes: Option<ChromeSizes>,
    },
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
    /// Observe before Cue takes exclusive focus. Ordinary pairing brackets its browser reads.
    pub fn observe() -> Option<Self> {
        if std::env::var_os("CUE_CHROME_PAIRING").as_deref() == Some(OsStr::new("0")) {
            return None;
        }
        let start = Instant::now();
        let deadline = start + OBSERVATION_BUDGET;
        let mut desktop = Desktop::connect()?;
        let ordinary = desktop.ordinary(deadline);
        let outside_sizes = if ordinary.as_ref().is_some_and(Ordinary::is_chrome) {
            None
        } else {
            match desktop.chrome_inventory(ordinary.as_ref(), deadline)? {
                ChromeInventory::Single(window) => {
                    let browser = browser_windows(deadline)?;
                    browser.single_window_ref()?;
                    return Some(Self {
                        desktop,
                        browser,
                        target: Match::Single(window),
                        expires: start + MAX_AGE,
                    });
                }
                ChromeInventory::Sized(sizes) => Some(sizes),
            }
        };
        let ordinary = ordinary?;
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
            browser,
            target: Match::Ordinary {
                origin: ordinary,
                other,
                sizes: desktop_sizes,
            },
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
        let (origin, other, sizes) = match &self.target {
            Match::Single(window) => {
                if self.browser.single_window_ref() == Some(reference)
                    && windows(deadline)
                        .is_some_and(|out| self.browser.still_live(out.status.code(), &out.stdout))
                {
                    self.desktop.restore_single(window, deadline);
                }
                return;
            }
            Match::Ordinary {
                origin,
                other,
                sizes,
            } => (origin, other, sizes),
        };
        let (target, anchor) = if Some(reference) == self.browser.focused_ref() {
            (origin, None)
        } else if let Some(target) = other
            .as_ref()
            .filter(|_| Some(reference) == self.browser.other_window_ref())
        {
            (target, Some(origin))
        } else {
            if let Some(sizes) = sizes {
                Self::handoff_by_size(
                    &mut self.desktop,
                    &self.browser,
                    origin,
                    sizes,
                    reference,
                    deadline,
                );
            }
            return;
        };
        if windows(deadline)
            .is_some_and(|out| self.browser.still_live(out.status.code(), &out.stdout))
        {
            self.desktop.focus_if_live(target, anchor, deadline);
        }
    }

    fn handoff_by_size(
        desktop: &mut Desktop,
        browser: &chrome::WindowObservation,
        origin: &Ordinary,
        stile: &ChromeSizes,
        reference: &str,
        deadline: Instant,
    ) {
        let Some(chrome) = browser.window_dimensions() else {
            return;
        };
        let anchor = browser.focused_ref().map(|r| (r, origin.id.as_str()));
        let strict = stile.has_stashed() || anchor.is_none();
        let Some(target) = window_by_size(chrome, &stile.sizes, anchor, reference, strict) else {
            return;
        };
        if stile.has_stashed() && !stile.is_stashed(target) {
            return;
        }
        let Some(out) = windows(deadline) else { return };
        if browser
            .live_dimensions(out.status.code(), &out.stdout)
            .as_ref()
            == Some(chrome)
        {
            if stile.is_stashed(target) {
                desktop.restore_if_sizes_match(origin, target, stile, deadline);
            } else {
                desktop.focus_if_sizes_match(origin, target, stile, deadline);
            }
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
