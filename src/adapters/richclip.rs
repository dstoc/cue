use super::Error;
use crate::palette::{Action, Item};
use serde::Deserialize;
use std::collections::HashSet;

pub mod thumbnail;

pub const LIST_ARGS: [&str; 4] = ["list", "--json", "--limit", "50"];
pub const TEXT_LIMIT: usize = 16 * 1024;
const SCOPE: &str = "Clipboard History";

#[derive(Deserialize)]
struct Entry {
    id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    label: Option<String>,
    #[serde(default)]
    formats: Vec<Format>,
}

#[derive(Deserialize)]
struct Format {
    mime: String,
    size: Option<u64>,
}

fn valid_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub fn list(status: Option<i32>, bytes: &[u8]) -> Result<Vec<Item>, Error> {
    if status != Some(0) {
        return Err(Error::Unavailable);
    }
    let entries: Vec<Entry> = serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse)?;
    if entries.len() > 50 {
        return Err(Error::InvalidResponse);
    }
    let mut items = Vec::with_capacity(entries.len() + 1);
    let mut seen = HashSet::new();
    for entry in entries {
        if !valid_id(&entry.id) || !seen.insert(entry.id.clone()) {
            return Err(Error::InvalidResponse);
        }
        // A label can contain multiple lines. Keep every word searchable while
        // drawing it in a single row.
        let title = entry
            .label
            .unwrap_or_default()
            .replace(char::is_control, " ");
        let mut formats = Vec::new();
        let mut clipboard_text = None;
        let mut seen = HashSet::new();
        for format in entry.formats {
            let mime = format.mime.trim();
            if !mime.is_empty()
                && !mime.chars().any(char::is_control)
                && seen.insert(mime.to_owned())
            {
                if clipboard_text.is_none()
                    && text_mime(mime)
                    && format.size.is_none_or(|size| size <= TEXT_LIMIT as u64)
                {
                    clipboard_text = Some(mime.to_owned());
                }
                formats.push(mime.to_owned());
            }
        }
        let title = if title.trim().is_empty() {
            formats
                .first()
                .cloned()
                .unwrap_or_else(|| "Clipboard item".into())
        } else {
            title
        };
        let mut item = Item::new(
            format!("item:{}", entry.id),
            title,
            SCOPE,
            Action::Run("restore".into()),
        );
        item.preview_details = formats;
        item.clipboard_text = clipboard_text;
        item.alternatives
            .push(("Remove from history".into(), Action::Run("delete".into())));
        items.push(item);
    }
    items.push(Item::new("scope", SCOPE, "", Action::Scope(SCOPE.into())));
    Ok(items)
}

fn item_id(id: &str) -> Option<&str> {
    id.strip_prefix("item:").filter(|id| valid_id(id))
}

/// Decode a stored plain-text representation without changing clipboard ownership.
pub fn text_target(item: &Item) -> Option<(&str, &str)> {
    let id = item_id(&item.id)?;
    Some((id, item.clipboard_text.as_deref()?))
}

fn text_mime(mime: &str) -> bool {
    mime.eq_ignore_ascii_case("text/plain")
        || mime.eq_ignore_ascii_case("UTF8_STRING")
        || mime.split_once(';').is_some_and(|(base, parameter)| {
            base.eq_ignore_ascii_case("text/plain")
                && parameter.trim().eq_ignore_ascii_case("charset=utf-8")
        })
}

pub fn restore_args(id: &str) -> Result<[&str; 2], Error> {
    Ok(["restore", item_id(id).ok_or(Error::StaleTarget)?])
}

pub fn restore(status: Option<i32>) -> Result<(), Error> {
    match status {
        Some(0) => Ok(()),
        Some(2) => Err(Error::StaleTarget),
        _ => Err(Error::Unavailable),
    }
}

pub fn load_error(error: Error) -> &'static str {
    match error {
        Error::TimedOut => "Richclip timed out loading clipboard history.",
        Error::TooLarge | Error::InvalidResponse => {
            "Richclip returned an invalid clipboard history."
        }
        _ => "Clipboard history is unavailable.",
    }
}

pub fn restore_error(error: Error) -> &'static str {
    match error {
        Error::StaleTarget => "That clipboard item is no longer available.",
        Error::TimedOut => {
            "Richclip did not answer in time. The clipboard may already have been restored."
        }
        _ => "Richclip could not restore the clipboard item.",
    }
}

pub fn delete_args(id: &str) -> Result<[&str; 2], Error> {
    Ok(["delete", item_id(id).ok_or(Error::StaleTarget)?])
}

pub fn delete_error(error: Error) -> &'static str {
    match error {
        Error::StaleTarget => "Clipboard item is gone. Reopen Cue to refresh history.",
        Error::TimedOut => "Removal timed out. Reopen Cue to check history before retrying.",
        _ => "Could not remove this item. Check Richclip and try again.",
    }
}
