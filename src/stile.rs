//! Window and workspace snapshots from the Stile v1 CLI.
pub mod pairing;
use crate::palette::{Action, Item, LoadError};
use serde::{Deserialize, de::DeserializeOwned};
use std::num::NonZeroU32;

#[derive(Clone, Copy)]
pub enum Source {
    Windows,
    Workspaces,
}

#[derive(Deserialize)]
struct Reply<T> {
    version: u32,
    ok: bool,
    instance: String,
    result: T,
}

fn reply<T: DeserializeOwned>(bytes: &[u8]) -> Result<Reply<T>, LoadError> {
    let value: Reply<T> = serde_json::from_slice(bytes).map_err(|_| LoadError::Unavailable)?;
    if value.version == 1
        && value.ok
        && !value.instance.is_empty()
        && !value.instance.contains('\0')
    {
        Ok(value)
    } else {
        Err(LoadError::Unavailable)
    }
}

#[derive(Deserialize)]
struct Window {
    id: String,
    title: Option<String>,
    app_id: Option<String>,
    workspace: Option<NonZeroU32>,
    placement: Option<String>,
}

impl Window {
    fn is_stashed(&self) -> bool {
        self.workspace.is_none() && self.placement.as_deref() == Some("stashed")
    }
}

#[derive(Deserialize)]
struct Capabilities {
    #[serde(default)]
    targeted_float_restore: bool,
}

#[derive(Deserialize)]
struct Workspace {
    number: NonZeroU32,
    output: Option<String>,
}

#[derive(Deserialize)]
struct FocusResult {
    changed: bool,
}

impl Source {
    pub fn provider(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Workspaces => "workspaces",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Workspaces => "Workspaces",
        }
    }

    pub fn load(
        self,
        run: impl FnMut(&[&str]) -> Result<Vec<u8>, LoadError>,
    ) -> Result<Vec<Item>, LoadError> {
        self.rows(true, run)
    }

    fn rows(
        self,
        include_stashed: bool,
        mut run: impl FnMut(&[&str]) -> Result<Vec<u8>, LoadError>,
    ) -> Result<Vec<Item>, LoadError> {
        let bytes = run(&["get", self.provider()])?;
        let scope = self.scope();
        let mut items = vec![Item::new("scope", scope, "", Action::Scope(scope.into()))];
        match self {
            Self::Windows => {
                let reply: Reply<Vec<Window>> = reply(&bytes)?;
                let supports_restore = include_stashed
                    && reply.result.iter().any(Window::is_stashed)
                    && run(&["get", "capabilities"])
                        .ok()
                        .and_then(|bytes| self::reply::<Capabilities>(&bytes).ok())
                        .is_some_and(|caps| {
                            caps.instance == reply.instance && caps.result.targeted_float_restore
                        });
                for window in reply.result {
                    let location = match window.workspace {
                        Some(number) => format!("Workspace {number}"),
                        None if supports_restore && window.is_stashed() => "Stashed".into(),
                        None => continue,
                    };
                    if window.id.is_empty() || window.id.contains('\0') {
                        return Err(LoadError::Unavailable);
                    }
                    let app = window.app_id.filter(|s| !s.trim().is_empty());
                    let title = window
                        .title
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| app.clone())
                        .unwrap_or_else(|| "Untitled window".into());
                    let mut item = self.item(&reply.instance, &window.id, title);
                    if window.workspace.is_none() {
                        item.primary = Action::Run("restore".into());
                    }
                    item.subtitle = match app.filter(|app| app != &item.title) {
                        Some(app) => format!("{app} · {location}"),
                        None => location,
                    };
                    items.push(item);
                }
            }
            Self::Workspaces => {
                let reply: Reply<Vec<Workspace>> = reply(&bytes)?;
                for ws in reply.result {
                    let mut item = self.item(
                        &reply.instance,
                        &ws.number.to_string(),
                        format!("Workspace {}", ws.number),
                    );
                    item.subtitle = ws.output.unwrap_or_default();
                    items.push(item);
                }
            }
        }
        Ok(items)
    }

    fn item(self, instance: &str, target: &str, title: String) -> Item {
        Item::new(
            format!("{instance}\0{target}"),
            title,
            self.scope(),
            Action::Run("focus".into()),
        )
    }

    /// Call after the overlay has released exclusive focus.
    pub fn activate(
        self,
        id: &str,
        action: &str,
        mut run: impl FnMut(&[&str]) -> Result<Vec<u8>, LoadError>,
    ) -> Result<(), LoadError> {
        let (instance, target) = id.split_once('\0').ok_or(LoadError::Unavailable)?;
        // A number can disappear after enumeration. Stile creates an unknown
        // workspace on demand, so recheck immediately before the switch.
        // Ordinary focus does not need the restore capability, even if other windows are stashed.
        let rows = self.rows(action == "restore", &mut run)?;
        if !rows.iter().any(|item| {
            item.id == id && matches!(&item.primary, Action::Run(current) if current == action)
        }) {
            return Err(LoadError::Unavailable);
        }
        let bytes = match (self, action) {
            (Self::Windows, "focus") => run(&["focus", "--window", target])?,
            (Self::Windows, "restore") => run(&[
                "floats",
                "restore",
                "--window",
                target,
                "--instance",
                instance,
            ])?,
            (Self::Workspaces, "focus") => run(&["workspace", target])?,
            _ => return Err(LoadError::Unavailable),
        };
        let result: Reply<FocusResult> = reply(&bytes)?;
        if result.instance == instance && (action != "restore" || result.result.changed) {
            Ok(())
        } else {
            Err(LoadError::Unavailable)
        }
    }
}
