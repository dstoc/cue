//! Bounded Stile v1 queries on the same connection as the eventual focus request.
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    env,
    io::{BufRead, BufReader, Write},
    num::{NonZeroU16, NonZeroU32},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Instant,
};

pub type WindowSizes = BTreeMap<String, (u16, u16)>;

#[derive(Debug, Eq, PartialEq)]
pub struct ChromeSizes {
    pub sizes: WindowSizes,
    apps: BTreeMap<String, String>,
    stashed: BTreeSet<String>,
    // Compare workspace and placement for the whole inventory before an automatic restore.
    layout: BTreeMap<String, (Option<NonZeroU32>, String)>,
}

impl ChromeSizes {
    pub fn has_stashed(&self) -> bool {
        !self.stashed.is_empty()
    }

    pub fn is_stashed(&self, id: &str) -> bool {
        self.stashed.contains(id)
    }
}

pub enum ChromeInventory {
    Single(StashedWindow),
    Sized(ChromeSizes),
}

#[derive(Debug, Eq, PartialEq)]
pub struct StashedWindow {
    instance: String,
    id: String,
    app: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Ordinary {
    pub id: String,
    pub instance: String,
    pub revision: u64,
    pub app: String,
}

impl Ordinary {
    pub fn is_chrome(&self) -> bool {
        is_chrome_app(&self.app)
    }

    /// A render can advance Stile's revision while this ordinary window keeps focus.
    pub fn same_window_as(&self, later: &Self) -> bool {
        self.instance == later.instance
            && self.id == later.id
            && self.app == later.app
            && self.revision <= later.revision
    }
}

pub struct Desktop {
    reader: BufReader<UnixStream>,
    next_id: u64,
    healthy: bool,
}

#[derive(Deserialize)]
struct Reply<T> {
    version: u32,
    id: u64,
    ok: bool,
    instance: String,
    revision: u64,
    result: T,
}

#[derive(Deserialize)]
struct State {
    instance: String,
    revision: u64,
    locked: bool,
    exclusive_layer_focus: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    focused_window: Option<String>,
}

#[derive(Deserialize)]
struct Focused {
    window: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    id: String,
    app_id: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    parent: Option<String>,
    workspace: Option<NonZeroU32>,
    visible: bool,
    focused: bool,
    #[serde(default)]
    placement: Value,
    #[serde(default)]
    observed_dimensions: Value,
}

fn is_chrome_app(app: &str) -> bool {
    matches!(
        app,
        "chromium" | "chromium-browser" | "google-chrome" | "google-chrome-stable"
    )
}

impl Window {
    fn recognized_app(&self) -> Option<&str> {
        self.app_id.as_deref().filter(|id| is_chrome_app(id))
    }

    fn placed(&self) -> bool {
        matches!(self.placement.as_str(), Some("tiled" | "floating"))
    }

    fn stashed_toplevel(&self) -> bool {
        self.placement.as_str() == Some("stashed")
            && self.workspace.is_none()
            && self.parent.is_none()
            && !self.visible
            && valid_id(&self.id)
    }

    fn is_stashed(&self) -> bool {
        !self.focused && self.stashed_toplevel()
    }

    fn ordinary_app(&self) -> Option<&str> {
        let app = self.app_id.as_deref().filter(|id| valid_id(id))?;
        (self.visible
            && self.workspace.is_some()
            && self.parent.is_none()
            && valid_id(&self.id)
            && (is_chrome_app(app) || self.placed()))
        .then_some(app)
    }

    fn chrome_app(&self) -> Option<&str> {
        self.ordinary_app().filter(|id| is_chrome_app(id))
    }
}

fn eligible_window<'a>(rows: &'a [Window], id: &str, app: &str) -> Option<&'a Window> {
    // Stile exposes transient parents but no modal flag. A visible child
    // can own the next input even when its parent is explicitly focused.
    if rows
        .iter()
        .any(|w| w.visible && w.parent.as_deref() == Some(id))
    {
        return None;
    }
    let mut matching = rows.iter().filter(|w| w.id == id);
    let window = matching.next()?;
    (window.chrome_app()? == app && matching.next().is_none()).then_some(window)
}

fn other_in_pair<'a>(rows: &'a [Window], anchor: &Ordinary) -> Option<&'a Window> {
    eligible_window(rows, &anchor.id, &anchor.app)?;
    // Count every recognized Chrome window, including windows that would be unsafe to focus.
    let mut others = rows
        .iter()
        .filter(|w| w.recognized_app().is_some() && w.id != anchor.id);
    let other = others.next()?;
    if others.next().is_some() {
        return None;
    }
    eligible_window(rows, &other.id, &anchor.app)
}

fn observed_sizes(rows: &[Window], origin: &Ordinary) -> Option<ChromeSizes> {
    #[derive(Deserialize)]
    struct Size {
        width: NonZeroU16,
        height: NonZeroU16,
    }

    let source = rows.iter().find(|w| w.id == origin.id)?;
    if source.ordinary_app()? != origin.app {
        return None;
    }
    let anchored = origin.is_chrome();
    let mut ids = HashSet::new();
    let mut sizes = WindowSizes::new();
    let mut apps = BTreeMap::new();
    let mut stashed = BTreeSet::new();
    let mut layout = BTreeMap::new();
    for row in rows {
        if !ids.insert(&row.id) {
            return None;
        }
        let Some(app) = row.recognized_app() else {
            // Without a Chrome focus anchor, an unidentified app can hide another candidate.
            if !anchored && row.app_id.as_deref().is_none_or(|id| !valid_id(id)) {
                return None;
            }
            continue;
        };
        if anchored && app != origin.app {
            return None;
        }
        if row.is_stashed() {
            stashed.insert(row.id.clone());
        } else if !row.placed() || row.ordinary_app().is_none() {
            return None;
        }
        layout.insert(
            row.id.clone(),
            (row.workspace, row.placement.as_str()?.into()),
        );
        // Stile reports the surface's committed size here. Missing or malformed
        // measurements disable only size matching, including for older Stile replies.
        let size = Size::deserialize(&row.observed_dimensions).ok()?;
        sizes.insert(row.id.clone(), (size.width.get(), size.height.get()));
        apps.insert(row.id.clone(), app.to_owned());
    }
    let has_stashed = !stashed.is_empty();
    let child = rows.iter().any(|w| {
        (w.visible || has_stashed)
            && w.parent
                .as_ref()
                .is_some_and(|id| id == &origin.id || sizes.contains_key(id))
    });
    let required = if anchored && !has_stashed { 3 } else { 2 };
    // An unidentified row could be another Chrome window that the browser inventory missed.
    if has_stashed
        && rows
            .iter()
            .any(|w| w.app_id.as_deref().is_none_or(|id| !valid_id(id)))
    {
        return None;
    }
    if !has_stashed {
        layout.clear();
    }
    (sizes.len() >= required && !child).then_some(ChromeSizes {
        sizes,
        apps,
        stashed,
        layout,
    })
}

fn single_stashed(rows: &[Window], instance: &str) -> Option<StashedWindow> {
    let mut ids = HashSet::new();
    let mut chrome = None;
    for row in rows {
        let app = row.app_id.as_deref().filter(|id| valid_id(id))?;
        if !ids.insert(&row.id) {
            return None;
        }
        if is_chrome_app(app) && (chrome.replace(row).is_some() || !row.stashed_toplevel()) {
            return None;
        }
    }
    let window = chrome?;
    if rows
        .iter()
        .any(|row| row.parent.as_deref() == Some(&window.id))
    {
        return None;
    }
    Some(StashedWindow {
        instance: instance.into(),
        id: window.id.clone(),
        app: window.app_id.clone()?,
    })
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

impl Desktop {
    pub fn connect() -> Option<Self> {
        let path = match env::var_os("STILE_SOCKET").filter(|s| !s.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => {
                let runtime = env::var_os("XDG_RUNTIME_DIR")?;
                let display = env::var("WAYLAND_DISPLAY").ok()?;
                if display.is_empty() || display.contains('/') {
                    return None;
                }
                PathBuf::from(runtime).join(format!("stile-{display}/stile.sock"))
            }
        };
        // A full Unix listener backlog can block connect(). Decline immediately in that case.
        let fd = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            None,
        )
        .ok()?;
        connect(&fd, &SocketAddrUnix::new(path).ok()?).ok()?;
        let stream = UnixStream::from(fd);
        stream.set_nonblocking(false).ok()?;
        Some(Self {
            reader: BufReader::new(stream),
            next_id: 1,
            healthy: true,
        })
    }

    fn request<T: DeserializeOwned>(
        &mut self,
        command: Value,
        deadline: Instant,
    ) -> Option<Reply<T>> {
        if !self.healthy {
            return None;
        }
        // An incomplete exchange leaves the byte stream unusable for further commands.
        self.healthy = false;
        let id = self.next_id;
        self.next_id = id.checked_add(1)?;
        let mut data =
            serde_json::to_vec(&json!({"version":1,"id":id,"command":command,"warp":false}))
                .ok()?;
        data.push(b'\n');
        let mut pending = data.as_slice();
        while !pending.is_empty() {
            let stream = self.reader.get_mut();
            stream
                .set_write_timeout(Some(deadline.checked_duration_since(Instant::now())?))
                .ok()?;
            let written = stream.write(pending).ok()?;
            if written == 0 {
                return None;
            }
            pending = &pending[written..];
        }
        data.clear();
        loop {
            self.reader
                .get_ref()
                .set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?))
                .ok()?;
            let chunk = self.reader.fill_buf().ok()?;
            let newline = chunk.iter().position(|&b| b == b'\n');
            let count = newline.map_or(chunk.len(), |i| i + 1);
            if count == 0 || data.len() + count > 512 * 1024 {
                return None;
            }
            data.extend_from_slice(&chunk[..count]);
            self.reader.consume(count);
            if newline.is_some() {
                break;
            }
        }
        let reply: Reply<T> = serde_json::from_slice(&data).ok()?;
        self.healthy = reply.version == 1
            && reply.id == id
            && reply.ok
            && valid_id(&reply.instance)
            && Instant::now() < deadline;
        self.healthy.then_some(reply)
    }

    fn state(&mut self, deadline: Instant) -> Option<Reply<State>> {
        let state = self.request::<State>(json!({"op":"get","what":"state"}), deadline)?;
        (!state.result.locked
            && !state.result.exclusive_layer_focus
            && state.instance == state.result.instance
            && state.revision == state.result.revision)
            .then_some(state)
    }

    pub fn ordinary(&mut self, deadline: Instant) -> Option<Ordinary> {
        let state = self.state(deadline)?;
        let current = state.result.focused_window?;
        let focused = self.request::<Focused>(json!({"op":"get","what":"focused"}), deadline)?;
        let window = focused.result.window?;
        let app = window.ordinary_app()?.to_owned();
        (window.focused
            && window.id == current
            && focused.instance == state.instance
            && focused.revision == state.revision)
            .then_some(Ordinary {
                id: window.id,
                app,
                instance: state.instance,
                revision: state.revision,
            })
    }

    fn windows_at_origin(&mut self, origin: &Ordinary, deadline: Instant) -> Option<Vec<Window>> {
        let windows =
            self.request::<Vec<Window>>(json!({"op":"get","what":"windows"}), deadline)?;
        Self::matches_origin(&windows, origin).then_some(windows.result)
    }

    fn matches_origin(windows: &Reply<Vec<Window>>, origin: &Ordinary) -> bool {
        windows.instance == origin.instance
            && windows.revision >= origin.revision
            && windows
                .result
                .iter()
                .all(|w| w.focused == (w.id == origin.id))
    }

    pub fn chrome_inventory(
        &mut self,
        origin: Option<&Ordinary>,
        deadline: Instant,
    ) -> Option<ChromeInventory> {
        let windows =
            self.request::<Vec<Window>>(json!({"op":"get","what":"windows"}), deadline)?;
        if let Some(window) = single_stashed(&windows.result, &windows.instance) {
            self.restore_capability(&windows.instance, windows.revision, deadline)?;
            return Some(ChromeInventory::Single(window));
        }
        let origin = origin.filter(|origin| Self::matches_origin(&windows, origin))?;
        self.sizes_with_capability(&windows.result, origin, deadline)
            .map(ChromeInventory::Sized)
    }

    pub fn other_chrome(&mut self, origin: &Ordinary, deadline: Instant) -> Option<Ordinary> {
        let rows = self.windows_at_origin(origin, deadline)?;
        let other = other_in_pair(&rows, origin)?;
        Some(Ordinary {
            id: other.id.clone(),
            ..origin.clone()
        })
    }

    pub fn chrome_sizes(&mut self, origin: &Ordinary, deadline: Instant) -> Option<ChromeSizes> {
        let rows = self.windows_at_origin(origin, deadline)?;
        self.sizes_with_capability(&rows, origin, deadline)
    }

    fn sizes_with_capability(
        &mut self,
        rows: &[Window],
        origin: &Ordinary,
        deadline: Instant,
    ) -> Option<ChromeSizes> {
        let sizes = observed_sizes(rows, origin)?;
        if sizes.has_stashed() {
            self.restore_capability(&origin.instance, origin.revision, deadline)?;
        }
        Some(sizes)
    }

    fn restore_capability(
        &mut self,
        instance: &str,
        revision: u64,
        deadline: Instant,
    ) -> Option<()> {
        let caps = self
            .request::<super::Capabilities>(json!({"op":"get","what":"capabilities"}), deadline)?;
        (caps.instance == instance
            && caps.revision >= revision
            && caps.result.targeted_float_restore)
            .then_some(())
    }

    pub fn restore_single(&mut self, observed: &StashedWindow, deadline: Instant) -> Option<()> {
        self.restore_capability(&observed.instance, 0, deadline)?;
        let state = self.state(deadline)?;
        if state.instance != observed.instance {
            return None;
        }
        let windows =
            self.request::<Vec<Window>>(json!({"op":"get","what":"windows"}), deadline)?;
        if windows.instance != state.instance
            || windows.revision != state.revision
            || single_stashed(&windows.result, &windows.instance).as_ref() != Some(observed)
        {
            return None;
        }
        self.restore_target(&state, &observed.id, deadline)
    }

    pub fn restore_if_sizes_match(
        &mut self,
        origin: &Ordinary,
        id: &str,
        observed: &ChromeSizes,
        deadline: Instant,
    ) -> Option<()> {
        if !observed.is_stashed(id) {
            return None;
        }
        self.restore_capability(&origin.instance, origin.revision, deadline)?;
        let state = self.state(deadline)?;
        if state.instance != origin.instance
            || state.revision < origin.revision
            || state.result.focused_window.as_deref() != Some(&origin.id)
        {
            return None;
        }
        let windows =
            self.request::<Vec<Window>>(json!({"op":"get","what":"windows"}), deadline)?;
        if windows.instance != state.instance
            || windows.revision != state.revision
            || windows
                .result
                .iter()
                .any(|w| w.focused != (w.id == origin.id))
            || observed_sizes(&windows.result, origin).as_ref() != Some(observed)
        {
            return None;
        }
        self.restore_target(&state, id, deadline)
    }

    fn restore_target(&mut self, state: &Reply<State>, id: &str, deadline: Instant) -> Option<()> {
        let reply = self.request::<super::FocusResult>(
            json!({"op":"restore_float","window":id,"instance":state.instance}),
            deadline,
        )?;
        (reply.instance == state.instance
            && reply.revision >= state.revision
            && reply.result.changed)
            .then_some(())
    }

    pub fn focus_if_live(
        &mut self,
        target: &Ordinary,
        anchor: Option<&Ordinary>,
        deadline: Instant,
    ) -> bool {
        self.focus(target, &target.id, &target.app, deadline, |rows| {
            anchor.is_none_or(|anchor| {
                anchor.instance == target.instance
                    && anchor.revision == target.revision
                    && other_in_pair(rows, anchor).is_some_and(|w| w.id == target.id)
            })
        }) == Some(true)
    }

    pub fn focus_if_sizes_match(
        &mut self,
        origin: &Ordinary,
        id: &str,
        observed: &ChromeSizes,
        deadline: Instant,
    ) -> bool {
        let Some(app) = observed.apps.get(id) else {
            return false;
        };
        self.focus(origin, id, app, deadline, |rows| {
            observed_sizes(rows, origin).as_ref() == Some(observed)
        }) == Some(true)
    }

    fn focus(
        &mut self,
        origin: &Ordinary,
        id: &str,
        app: &str,
        deadline: Instant,
        matches_observation: impl FnOnce(&[Window]) -> bool,
    ) -> Option<bool> {
        let state = self.state(deadline)?;
        if state.instance != origin.instance || state.revision < origin.revision {
            return None;
        }
        let windows =
            self.request::<Vec<Window>>(json!({"op":"get","what":"windows"}), deadline)?;
        if windows.instance != state.instance || windows.revision != state.revision {
            return None;
        }
        let window = eligible_window(&windows.result, id, app)?;
        let was_focused = state.result.focused_window.as_deref() == Some(id);
        if window.focused != was_focused || !matches_observation(&windows.result) {
            return None;
        }
        let focus =
            self.request::<super::FocusResult>(json!({"op":"focus_window","window":id}), deadline)?;
        Some(
            focus.instance == state.instance
                && focus.revision >= state.revision
                && (focus.result.changed || was_focused),
        )
    }
}

#[cfg(test)]
#[path = "../../tests/support/stile_pairing.rs"]
mod tests;
