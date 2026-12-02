use super::{
    Error,
    chrome::{ProfileWarning, WarningCode, result},
};
use crate::palette::{Action, Icon, Item};
use serde::Deserialize;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    num::NonZeroU32,
};

pub const SCOPE: &str = "Recently Closed";
pub const LIST_ARGS: [&str; 2] = ["recent", "--json"];

pub struct Recent {
    pub items: Vec<Item>,
    pub notice: Option<&'static str>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Tab,
    Window,
}

#[derive(Deserialize)]
struct Session {
    session_ref: String,
    profile_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    profile_label: Option<String>,
    kind: Kind,
    last_modified_s: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    title: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    url: Option<String>,
    tab_count: NonZeroU32,
}

#[derive(Deserialize)]
struct Snapshot {
    sessions: Vec<Session>,
    warnings: Vec<ProfileWarning>,
}

#[derive(Deserialize)]
struct Restoration {
    restored: bool,
    kind: Kind,
}

fn valid_ref(reference: &str) -> bool {
    // chromectl reserves a bare --json in the restore argument slot.
    !reference.trim().is_empty() && reference != "--json" && !reference.contains('\0')
}

fn item(session: Session) -> Result<Item, Error> {
    let (prefix, title, url) = match session.kind {
        Kind::Tab if session.tab_count.get() == 1 => {
            let url = session.url.unwrap_or_default();
            let title = session.title.filter(|s| !s.is_empty()).unwrap_or_else(|| {
                if url.is_empty() {
                    "Closed tab".into()
                } else {
                    url.clone()
                }
            });
            ("session-tab:", title, url)
        }
        Kind::Window if session.title.is_none() && session.url.is_none() => {
            let count = session.tab_count;
            let unit = if count.get() == 1 { "tab" } else { "tabs" };
            (
                "session-window:",
                format!("Closed window ({count} {unit})"),
                String::new(),
            )
        }
        _ => return Err(Error::InvalidResponse),
    };
    let mut item = Item::new(
        format!("{prefix}{}", session.session_ref),
        title,
        SCOPE,
        Action::Run("restore".into()),
    );
    item.icon = match session.kind {
        Kind::Tab => Icon::Tab,
        Kind::Window => Icon::Window,
    };
    item.subtitle = url;
    item.metadata.push(
        session
            .profile_label
            .filter(|s| !s.is_empty())
            .unwrap_or(session.profile_id),
    );
    item.detail_source = Some("Recently Closed");
    Ok(item)
}

pub fn list(status: Option<i32>, bytes: &[u8]) -> Result<Recent, Error> {
    let mut snapshot: Snapshot = result(status, bytes)?;
    let mut seen = HashSet::new();
    let mut counts = HashMap::new();
    for session in &snapshot.sessions {
        let count = counts.entry(&session.profile_id).or_insert(0_u32);
        *count += 1;
        if !valid_ref(&session.session_ref)
            || !seen.insert(&session.session_ref)
            || session.profile_id.is_empty()
            || *count > 25
        {
            return Err(Error::InvalidResponse);
        }
    }
    let mut denied = false;
    let mut unavailable = false;
    for warning in snapshot.warnings {
        if warning.profile_id.is_empty() {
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
        (true, false) => Some("Recently Closed is off in some Chrome profiles."),
        (false, true) => Some("Some Chrome profiles could not return recently closed entries."),
        (true, true) => Some("Some profiles have Recently Closed access off or could not respond."),
    };
    snapshot
        .sessions
        .sort_by_key(|s| Reverse(s.last_modified_s));
    let items = snapshot
        .sessions
        .into_iter()
        .map(item)
        .collect::<Result<_, _>>()?;
    Ok(Recent { items, notice })
}

pub fn list_error(error: Error) -> &'static str {
    match error {
        Error::TooLarge => "Recently Closed data is too large to load.",
        Error::PermissionDenied => "Recently Closed is off in the connected profiles.",
        Error::InvalidCommand => "This chromectl version does not support Recently Closed.",
        Error::TimedOut => "Chrome timed out loading recently closed entries.",
        Error::InvalidResponse => "Chrome returned an invalid list of recently closed entries.",
        _ => error.message(),
    }
}

fn target(id: &str) -> Result<(Kind, &str), Error> {
    let (kind, reference) = if let Some(reference) = id.strip_prefix("session-tab:") {
        (Kind::Tab, reference)
    } else if let Some(reference) = id.strip_prefix("session-window:") {
        (Kind::Window, reference)
    } else {
        return Err(Error::StaleTarget);
    };
    valid_ref(reference)
        .then_some((kind, reference))
        .ok_or(Error::StaleTarget)
}

pub fn restore_args(id: &str) -> Result<[&str; 2], Error> {
    Ok(["restore", target(id)?.1])
}

pub fn restored(id: &str, status: Option<i32>, bytes: &[u8]) -> Result<(), Error> {
    let (kind, _) = target(id)?;
    let reply: Restoration = result(status, bytes)?;
    if reply.restored && reply.kind == kind {
        Ok(())
    } else {
        Err(Error::InvalidResponse)
    }
}

pub fn restore_error(error: Error) -> &'static str {
    match error {
        Error::StaleTarget => "That recently closed entry is no longer available.",
        Error::PermissionDenied => "Recently Closed is off for this Chrome profile.",
        Error::TimedOut => {
            "Chrome did not answer in time. The entry may already have been restored."
        }
        _ => "Chrome could not confirm the restore.",
    }
}
