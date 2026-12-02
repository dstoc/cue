use super::result;
use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::{BTreeMap, HashSet},
    num::NonZeroU16,
};

pub const WINDOWS_ARGS: [&str; 2] = ["windows", "--json"];

/// Chrome's outer window width and height, keyed by opaque window reference.
pub type WindowDimensions = BTreeMap<String, (u16, u16)>;

/// Equality checks focus, connections, epochs and window lifetimes. A resize preserves all four.
#[derive(Clone, Debug)]
pub struct WindowObservation {
    focused: Option<String>,
    connections: Connections,
    dimensions: Option<WindowDimensions>,
}

impl PartialEq for WindowObservation {
    fn eq(&self, other: &Self) -> bool {
        self.focused == other.focused && self.connections == other.connections
    }
}

impl Eq for WindowObservation {}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Connections {
    epochs: BTreeMap<String, String>,
    // Each opaque reference identifies one window lifetime across all profiles.
    windows: BTreeMap<String, (String, i32)>,
}

impl Connections {
    fn same_windows(&self, other: &Self) -> bool {
        self.windows == other.windows && self.epochs.keys().eq(other.epochs.keys())
    }
}

impl WindowObservation {
    pub fn focused_ref(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    pub fn single_window(&self) -> Option<(&str, &str, i32)> {
        if self.connections.windows.len() != 1 || self.connections.epochs.len() != 1 {
            return None;
        }
        let (reference, (profile, window)) = self.connections.windows.first_key_value()?;
        Some((reference, profile, *window))
    }

    /// Available when every observed window supplied a valid pair of dimensions.
    pub fn window_dimensions(&self) -> Option<&WindowDimensions> {
        self.dimensions.as_ref()
    }

    /// A new complete measurement for the original set of connections and window lifetimes.
    pub fn live_dimensions(&self, status: Option<i32>, bytes: &[u8]) -> Option<WindowDimensions> {
        let next = window_observation(status, bytes)?;
        if !self.connections.same_windows(&next.connections) {
            return None;
        }
        next.dimensions
    }

    /// Return the other normal window in a complete two-window observation.
    pub fn other_window_ref(&self) -> Option<&str> {
        let windows = &self.connections.windows;
        let focused = self.focused_ref()?;
        if windows.len() != 2 {
            return None;
        }
        windows.keys().map(String::as_str).find(|r| *r != focused)
    }

    /// Activation can change focus. A changed connection or window lifetime invalidates the pair.
    pub fn still_live(&self, status: Option<i32>, bytes: &[u8]) -> bool {
        window_observation(status, bytes)
            .is_some_and(|next| self.connections.same_windows(&next.connections))
    }
}

#[derive(Deserialize)]
struct Profile {
    profile_id: String,
    focus_epoch: String,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
struct Window {
    window_id: i32,
    window_ref: String,
    focused: bool,
    #[serde(flatten)]
    dimensions: Option<OuterSize>,
}

#[derive(Deserialize)]
struct OuterSize {
    width: NonZeroU16,
    height: NonZeroU16,
}

#[derive(Deserialize)]
struct Snapshot {
    profiles: Vec<Profile>,
    warnings: Vec<IgnoredAny>,
}

pub(super) fn valid_identity(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

/// A complete snapshot can report no focused window. Conflicting or partial replies are unusable.
pub fn window_observation(status: Option<i32>, bytes: &[u8]) -> Option<WindowObservation> {
    let snapshot: Snapshot = result(status, bytes).ok()?;
    if !snapshot.warnings.is_empty() {
        return None;
    }
    let mut epochs = BTreeMap::new();
    let mut windows = BTreeMap::new();
    let mut dimensions = WindowDimensions::new();
    let mut focused = None;
    for profile in snapshot.profiles {
        if !valid_identity(&profile.profile_id) || !valid_identity(&profile.focus_epoch) {
            return None;
        }
        let mut window_ids = HashSet::new();
        for window in profile.windows {
            if window.window_id <= 0
                || !window_ids.insert(window.window_id)
                || !valid_identity(&window.window_ref)
            {
                return None;
            }
            if window.focused {
                if focused.is_some() {
                    return None;
                }
                focused = Some(window.window_ref.clone());
            }
            if let Some(size) = window.dimensions {
                dimensions.insert(
                    window.window_ref.clone(),
                    (size.width.get(), size.height.get()),
                );
            }
            if windows
                .insert(
                    window.window_ref,
                    (profile.profile_id.clone(), window.window_id),
                )
                .is_some()
            {
                return None;
            }
        }
        if epochs
            .insert(profile.profile_id, profile.focus_epoch)
            .is_some()
        {
            return None;
        }
    }
    Some(WindowObservation {
        dimensions: (dimensions.len() == windows.len()).then_some(dimensions),
        connections: Connections { epochs, windows },
        focused,
    })
}

pub fn focused_window(status: Option<i32>, bytes: &[u8]) -> Option<WindowObservation> {
    window_observation(status, bytes).filter(|reading| reading.focused_ref().is_some())
}
