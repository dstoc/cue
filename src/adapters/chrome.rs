use super::Error;
use crate::palette::{Action, Icon, Item};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{cmp::Reverse, collections::HashSet, num::NonZeroU32};

mod windows;
pub use windows::{
    WINDOWS_ARGS, WindowDimensions, WindowObservation, focused_window, window_observation,
};

pub const LIST_ARGS: [&str; 2] = ["tabs", "--json"];
const SCOPE: &str = "Chrome Tabs";

pub struct Tabs {
    pub items: Vec<Item>,
    pub warnings: Vec<ProfileWarning>,
}

#[derive(Deserialize)]
pub struct ProfileWarning {
    pub profile_id: String,
    pub code: WarningCode,
    #[serde(rename = "message")]
    _message: String,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    Timeout,
    NotConnected,
    PermissionDenied,
    Unavailable,
    WindowFocusFailed,
    #[serde(other)]
    Other,
}

impl Tabs {
    pub fn notice(&self) -> Option<&'static str> {
        (!self.warnings.is_empty()).then_some("Some Chrome profiles could not return tabs.")
    }
}

/// Chrome acknowledges a request to focus a window. The compositor owns keyboard delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    WindowRequested,
    TabActivatedOnly,
}

impl Focus {
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::WindowRequested => None,
            Self::TabActivatedOnly => {
                Some("Chrome activated the tab. The window focus request failed.")
            }
        }
    }
}

#[derive(Deserialize)]
struct Tab {
    tab_ref: String,
    profile_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    profile_label: Option<String>,
    window_id: NonZeroU32,
    #[serde(rename = "tab_id")]
    _tab: NonZeroU32,
    title: String,
    url: String,
    active: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    last_accessed_ms: Option<u64>,
}

#[derive(Deserialize)]
struct Snapshot {
    tabs: Vec<Tab>,
    warnings: Vec<ProfileWarning>,
}

#[derive(Deserialize)]
struct Activation {
    tab_activated: bool,
    window_focus_requested: bool,
    warnings: Vec<ProfileWarning>,
    #[serde(default)]
    activated_window_ref: Value,
}

#[derive(Deserialize)]
struct Problem {
    code: String,
    #[serde(rename = "message")]
    _message: String,
}

pub(super) fn result<T: DeserializeOwned>(status: Option<i32>, bytes: &[u8]) -> Result<T, Error> {
    let success = match status {
        Some(0) => true,
        Some(1) => false,
        Some(2) if bytes.is_empty() => return Err(Error::InvalidCommand),
        Some(2) => return Err(Error::InvalidResponse),
        _ => return Err(Error::Unavailable),
    };
    let mut fields: Map<String, Value> =
        serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)?;
    if fields.remove("schema_version").and_then(|v| v.as_u64()) != Some(1) {
        return Err(Error::InvalidResponse);
    }
    match (success, fields.remove("error")) {
        (true, None) => {
            serde_json::from_value(Value::Object(fields)).map_err(|_| Error::InvalidResponse)
        }
        (false, Some(error)) if fields.is_empty() => {
            let problem: Problem =
                serde_json::from_value(error).map_err(|_| Error::InvalidResponse)?;
            Err(match problem.code.as_str() {
                "not_connected" => Error::NotConnected,
                "permission_denied" => Error::PermissionDenied,
                "stale_target" => Error::StaleTarget,
                "timeout" => Error::TimedOut,
                _ => Error::Unavailable,
            })
        }
        _ => Err(Error::InvalidResponse),
    }
}

/// A profile-scoped read must identify one active tab and the exact inactive destination.
pub fn tab_title_transition(
    status: Option<i32>,
    bytes: &[u8],
    profile: &str,
    window: i32,
    tab_ref: &str,
) -> Option<(String, String)> {
    let snapshot: Snapshot = result(status, bytes).ok()?;
    if !snapshot.warnings.is_empty() {
        return None;
    }
    let mut active = None;
    let mut destination = None;
    let mut seen = HashSet::new();
    for tab in snapshot.tabs {
        if tab.profile_id != profile
            || tab.window_id.get() != u32::try_from(window).ok()?
            || !windows::valid_identity(&tab.tab_ref)
            || !seen.insert(tab.tab_ref.clone())
        {
            return None;
        }
        if tab.active && active.replace(tab.title.clone()).is_some() {
            return None;
        }
        if tab.tab_ref == tab_ref && !tab.active {
            destination = Some(tab.title);
        }
    }
    let (before, after) = (active?, destination?);
    (before != after
        && [&before, &after]
            .into_iter()
            .all(|s| s.len() <= 512 && windows::valid_identity(s)))
    .then_some((before, after))
}

pub fn tabs(status: Option<i32>, bytes: &[u8]) -> Result<Tabs, Error> {
    let mut snapshot: Snapshot = result(status, bytes)?;
    snapshot
        .tabs
        .sort_by_key(|tab| Reverse(tab.last_accessed_ms));
    let mut items = Vec::with_capacity(snapshot.tabs.len() + 1);
    let mut seen = HashSet::new();
    for tab in &snapshot.tabs {
        if tab.tab_ref.is_empty()
            || tab.tab_ref.contains('\0')
            || tab.profile_id.is_empty()
            || !seen.insert(&tab.tab_ref)
        {
            return Err(Error::InvalidResponse);
        }
    }
    for tab in snapshot.tabs {
        let title = if tab.title.is_empty() {
            if tab.url.is_empty() {
                "Untitled tab".into()
            } else {
                tab.url.clone()
            }
        } else {
            tab.title
        };
        let mut item = Item::new(
            format!("tab:{}", tab.tab_ref),
            title,
            SCOPE,
            Action::Run("focus".into()),
        );
        item.subtitle = tab.url;
        // The human-readable label is optional. The connection ID is the only
        // profile identifier exposed by chromectl when no label is available.
        item.metadata.push(
            tab.profile_label
                .filter(|s| !s.is_empty())
                .unwrap_or(tab.profile_id),
        );
        item.detail_source = Some("Chrome Tabs");
        item.icon = Icon::Tab;
        items.push(item);
    }
    items.push(Item::new("scope", SCOPE, "", Action::Scope(SCOPE.into())));
    Ok(Tabs {
        items,
        warnings: snapshot.warnings,
    })
}

pub fn load_error(error: Error) -> &'static str {
    match error {
        Error::TooLarge => "Chrome returned too much tab data to load.",
        _ => error.message(),
    }
}

pub fn focus_args(id: &str) -> Result<[&str; 2], Error> {
    let reference = id
        .strip_prefix("tab:")
        .filter(|s| !s.is_empty() && !s.contains('\0'))
        .ok_or(Error::StaleTarget)?;
    Ok(["focus", reference])
}

pub fn focus_error(error: Error) -> &'static str {
    if error == Error::TimedOut {
        "Chrome did not answer in time. The tab may already be active."
    } else {
        error.message()
    }
}

pub fn focus(status: Option<i32>, bytes: &[u8]) -> Result<Focus, Error> {
    Ok(focus_with_receipt(status, bytes)?.outcome)
}

#[derive(Debug, PartialEq, Eq)]
pub struct FocusReceipt {
    pub outcome: Focus,
    pub activated_window_ref: Option<String>,
}

pub fn focus_with_receipt(status: Option<i32>, bytes: &[u8]) -> Result<FocusReceipt, Error> {
    let reply: Activation = result(status, bytes)?;
    if !reply.tab_activated {
        return Err(Error::InvalidResponse);
    }
    let outcome = match (reply.window_focus_requested, reply.warnings.as_slice()) {
        (true, []) => Focus::WindowRequested,
        (false, [w]) if w.code == WarningCode::WindowFocusFailed && !w.profile_id.is_empty() => {
            Focus::TabActivatedOnly
        }
        _ => return Err(Error::InvalidResponse),
    };
    // The activation already happened, even if Chrome could not identify its window.
    let activated_window_ref = match reply.activated_window_ref {
        Value::String(reference) if windows::valid_identity(&reference) => Some(reference),
        _ => None,
    };
    Ok(FocusReceipt {
        outcome,
        activated_window_ref,
    })
}
