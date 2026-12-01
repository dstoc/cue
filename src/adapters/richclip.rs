use super::Error;
use crate::palette::{Action, Item};
use serde::Deserialize;
use std::collections::HashSet;

pub mod thumbnail;

pub const LIST_ARGS: [&str; 4] = ["list", "--json", "--limit", "50"];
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
        let mut seen = HashSet::new();
        for format in entry.formats {
            let mime = format.mime.trim();
            if !mime.is_empty()
                && !mime.chars().any(char::is_control)
                && seen.insert(mime.to_owned())
            {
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
        items.push(item);
    }
    items.push(Item::new("scope", SCOPE, "", Action::Scope(SCOPE.into())));
    Ok(items)
}

fn item_id(id: &str) -> Option<&str> {
    id.strip_prefix("item:").filter(|id| valid_id(id))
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
