use super::{
    Error,
    chrome::{ProfileWarning, WarningCode, result},
};
use crate::palette::{Action, Icon, Item};
use serde::Deserialize;
use std::{cmp::Reverse, collections::HashSet};

pub const SCOPE: &str = "Synced Tabs";
pub const LIST_ARGS: [&str; 2] = ["synced-tabs", "--json"];

pub struct Synced {
    pub items: Vec<Item>,
    pub notice: Option<&'static str>,
}

#[derive(Deserialize)]
struct Snapshot {
    tabs: Vec<Tab>,
    warnings: Vec<ProfileWarning>,
}

#[derive(Deserialize)]
struct Tab {
    synced_tab_ref: String,
    profile_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    profile_label: Option<String>,
    device_name: String,
    title: String,
    url: String,
    last_modified_s: u64,
}

#[derive(Deserialize)]
struct Receipt {
    opened: bool,
}

fn valid_ref(reference: &str) -> bool {
    !reference.trim().is_empty() && reference != "--json" && !reference.contains('\0')
}

// Match chromectl's public HTTP(S), credential-free subset before displaying a URL.
fn web_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !authority.is_empty()
        && !authority.starts_with(':')
        && !authority.contains('@')
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_ascii_control() || c == '\\')
}

pub fn list(status: Option<i32>, bytes: &[u8]) -> Result<Synced, Error> {
    let mut snapshot: Snapshot = result(status, bytes)?;
    let mut denied = false;
    let mut unavailable = false;
    let mut failed_profiles = HashSet::new();
    for warning in &snapshot.warnings {
        if warning.profile_id.is_empty() || !failed_profiles.insert(&warning.profile_id) {
            return Err(Error::InvalidResponse);
        }
        if warning.code == WarningCode::PermissionDenied {
            denied = true;
        } else {
            unavailable = true;
        }
    }
    let notice = match (denied, unavailable) {
        (false, false) => None,
        (true, false) => Some("Synced Tabs is off in some Chrome profiles."),
        (false, true) => Some("Some Chrome profiles could not return synced tabs."),
        (true, true) => Some("Some profiles have Synced Tabs access off or could not respond."),
    };
    snapshot
        .tabs
        .sort_by_key(|tab| Reverse(tab.last_modified_s));
    let mut refs = HashSet::new();
    let mut groups = HashSet::new();
    let mut items = Vec::with_capacity(snapshot.tabs.len());
    let mut shortcuts = Vec::new();
    for tab in snapshot.tabs {
        if !valid_ref(&tab.synced_tab_ref)
            || tab.profile_id.is_empty()
            || failed_profiles.contains(&tab.profile_id)
            || !web_url(&tab.url)
            || !refs.insert(tab.synced_tab_ref.clone())
        {
            return Err(Error::InvalidResponse);
        }
        // Names can coincide across connections. The byte count delimits the profile ID.
        let group = format!(
            "device:{}:{}{}",
            tab.profile_id.len(),
            tab.profile_id,
            tab.device_name
        );
        let device = if tab.device_name.is_empty() {
            "Unnamed device".to_owned()
        } else {
            tab.device_name
        };
        let profile = tab
            .profile_label
            .filter(|s| !s.is_empty())
            .unwrap_or(tab.profile_id);
        if groups.insert(group.clone()) {
            let mut shortcut = Item::new(
                &group,
                format!("Chrome on {device}"),
                SCOPE,
                Action::EnterGroup,
            );
            shortcut.icon = Icon::Tab;
            shortcut.metadata.push(profile.clone());
            shortcuts.push(shortcut);
        }
        let title = if tab.title.is_empty() {
            tab.url.clone()
        } else {
            tab.title
        };
        let mut row = Item::new(
            format!("synced-tab:{}", tab.synced_tab_ref),
            title,
            group,
            Action::Run("open-synced".into()),
        );
        row.icon = Icon::Tab;
        row.subtitle = tab.url;
        row.metadata = vec![device, profile];
        row.detail_source = Some("Synced Tabs");
        items.push(row);
    }
    items.extend(shortcuts);
    Ok(Synced { items, notice })
}

pub fn open_args(id: &str) -> Result<[&str; 3], Error> {
    let reference = id
        .strip_prefix("synced-tab:")
        .filter(|s| valid_ref(s))
        .ok_or(Error::StaleTarget)?;
    Ok(["open-synced", reference, "--json"])
}

pub fn opened(status: Option<i32>, bytes: &[u8]) -> Result<(), Error> {
    let reply: Receipt = result(status, bytes)?;
    reply.opened.then_some(()).ok_or(Error::InvalidResponse)
}

pub fn list_error(error: Error) -> &'static str {
    match error {
        Error::TooLarge => "Synced tab data is too large to load.",
        Error::PermissionDenied => "Synced Tabs is off in the connected profiles.",
        Error::InvalidCommand => "This chromectl version does not support Synced Tabs.",
        Error::TimedOut => "Chrome timed out loading synced tabs.",
        Error::InvalidResponse => "Chrome returned an invalid list of synced tabs.",
        _ => error.message(),
    }
}

pub fn open_error(error: Error) -> &'static str {
    match error {
        Error::StaleTarget => "That synced tab is no longer available.",
        Error::PermissionDenied => "Synced Tabs is off for this Chrome profile.",
        Error::TimedOut => {
            "Chrome did not answer in time. The synced tab may already be open locally."
        }
        _ => "Chrome could not confirm the local tab opened.",
    }
}
