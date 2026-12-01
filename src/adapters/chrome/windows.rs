use super::result;
use serde::{Deserialize, de::IgnoredAny};
use std::collections::{BTreeMap, HashSet};

pub const WINDOWS_ARGS: [&str; 2] = ["windows", "--json"];

/// Equality includes every reporting connection, focus epoch and normal window lifetime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedWindow {
    pub profile_id: String,
    pub window_ref: String,
    connections: Connections,
}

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

impl FocusedWindow {
    /// The previously focused profile reported a new interval and no profile claims focus.
    pub fn lost_focus(&self, status: Option<i32>, bytes: &[u8]) -> bool {
        observation(status, bytes).is_some_and(|next| {
            next.focused.is_none()
                && self.connections.same_windows(&next.connections)
                && self.connections.epochs.get(&self.profile_id)
                    != next.connections.epochs.get(&self.profile_id)
        })
    }

    /// Activation can change focus. A changed connection or window lifetime invalidates the pair.
    pub fn still_live(&self, status: Option<i32>, bytes: &[u8]) -> bool {
        observation(status, bytes)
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
}

#[derive(Deserialize)]
struct Snapshot {
    profiles: Vec<Profile>,
    warnings: Vec<IgnoredAny>,
}

pub(super) fn valid_identity(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_control)
}

struct Observation {
    connections: Connections,
    focused: Option<(String, String)>,
}

fn observation(status: Option<i32>, bytes: &[u8]) -> Option<Observation> {
    let snapshot: Snapshot = result(status, bytes).ok()?;
    if !snapshot.warnings.is_empty() {
        return None;
    }
    let mut epochs = BTreeMap::new();
    let mut windows = BTreeMap::new();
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
                focused = Some((profile.profile_id.clone(), window.window_ref.clone()));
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
    Some(Observation {
        connections: Connections { epochs, windows },
        focused,
    })
}

pub fn focused_window(status: Option<i32>, bytes: &[u8]) -> Option<FocusedWindow> {
    let reading = observation(status, bytes)?;
    let (profile_id, window_ref) = reading.focused?;
    Some(FocusedWindow {
        profile_id,
        window_ref,
        connections: reading.connections,
    })
}
