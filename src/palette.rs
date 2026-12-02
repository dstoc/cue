mod search;

use std::collections::{BTreeMap, HashSet};

/// IDs are opaque to the palette. Two providers can use the same local ID.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    provider: &'static str,
    id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Dismiss,
    Scope(String),
    /// Narrow the provider snapshot to the selected group row's ID.
    EnterGroup,
    Run(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Icon {
    #[default]
    Action,
    Tab,
    Clipboard,
    Window,
    Workspace,
}

pub struct Item {
    pub icon: Icon,
    pub id: String,
    pub title: String,
    pub scope: String,
    pub subtitle: String,
    pub metadata: Vec<String>,
    /// Extra preview lines that do not affect labels or search ranking.
    pub detail_source: Option<&'static str>,
    pub clipboard_text: Option<String>,
    pub preview_details: Vec<String>,
    pub primary: Action,
    pub alternatives: Vec<(String, Action)>,
}

impl Item {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        scope: impl Into<String>,
        primary: Action,
    ) -> Self {
        Self {
            icon: Icon::default(),
            id: id.into(),
            title: title.into(),
            scope: scope.into(),
            subtitle: String::new(),
            metadata: Vec::new(),
            detail_source: None,
            clipboard_text: None,
            preview_details: Vec::new(),
            primary,
            alternatives: Vec::new(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Stay,
    LoadScope(Ticket),
    CloseScope,
    Dismiss,
    Run {
        provider: &'static str,
        id: String,
        action: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    provider: &'static str,
    generation: u64,
}

impl Ticket {
    pub fn provider(self) -> &'static str {
        self.provider
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadError {
    TimedOut,
    Unavailable,
}

struct OnDemand {
    shortcut: Item,
    empty_message: &'static str,
}

#[derive(Default)]
struct Snapshot {
    on_demand: Option<OnDemand>,
    pending: Option<Ticket>,
    items: Vec<Item>,
    notice: Option<&'static str>,
}

impl Snapshot {
    // Scope-only providers do not supply empty-query suggestions.
    fn suggestions(&self) -> &[Item] {
        if self.on_demand.is_some() {
            &[]
        } else {
            &self.items
        }
    }

    fn rows(&self, scope: &Scope) -> &[Item] {
        if let Some(deferred) = &self.on_demand
            && *scope == Scope::Global
        {
            std::slice::from_ref(&deferred.shortcut)
        } else {
            &self.items
        }
    }
}

#[derive(Default, PartialEq)]
enum Scope {
    #[default]
    Global,
    Provider {
        source: &'static str,
        name: String,
        // The root of an on-demand source includes every group in its snapshot.
        group: Option<String>,
    },
    Actions(Key),
}

impl Scope {
    fn includes(&self, provider: &str, scope: &str) -> bool {
        match self {
            Self::Global => true,
            Self::Provider { source, group, .. } => {
                *source == provider && group.as_ref().is_none_or(|key| key == scope)
            }
            Self::Actions(_) => false,
        }
    }
}

#[derive(Default)]
struct Frame {
    scope: Scope,
    query: String,
    caret: usize,
    selected: usize,
    // Navigation or activation pins the chosen row while it still matches.
    keep_identity: bool,
    first: usize,
    confirm_delete: bool,
}

#[derive(Clone, Copy)]
enum Row {
    Result(&'static str, usize),
    Alternative(&'static str, usize),
}

#[derive(Default)]
pub struct Palette {
    sources: BTreeMap<&'static str, Snapshot>,
    action_error: Option<&'static str>,
    generation: u64,
    frame: Frame,
    history: Vec<(Frame, Option<Key>)>,
    menu: Vec<Item>,
    matches: Vec<Row>,
    capacity: usize,
}

impl Palette {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Advertise the shortcut without requesting data from the provider.
    pub fn add_on_demand_scope(
        &mut self,
        provider: &'static str,
        label: &str,
        subtitle: &str,
        icon: Icon,
        empty_message: &'static str,
    ) {
        let selected = self.pinned_key();
        let mut shortcut = Item::new("scope", label, "", Action::Scope(label.into()));
        shortcut.icon = icon;
        shortcut.subtitle = subtitle.into();
        self.sources.entry(provider).or_default().on_demand = Some(OnDemand {
            shortcut,
            empty_message,
        });
        self.refresh(selected);
    }

    pub fn start_snapshot(&mut self, provider: &'static str) -> Ticket {
        self.generation += 1;
        let ticket = Ticket {
            provider,
            generation: self.generation,
        };
        let source = self.sources.entry(provider).or_default();
        source.pending = Some(ticket);
        source.notice = None;
        ticket
    }

    /// A reply, timeout, or failure settles its ticket once. A later reply for
    /// an older request cannot clear or replace a newer snapshot.
    pub fn finish_snapshot(&mut self, ticket: Ticket, rows: Result<Vec<Item>, LoadError>) -> bool {
        self.finish_snapshot_with_notice(ticket, rows, None)
    }

    /// A provider can report partial results or a failure with a fixed display message.
    /// Raw output from the provider must not enter the notice.
    pub fn finish_snapshot_with_notice(
        &mut self,
        ticket: Ticket,
        rows: Result<Vec<Item>, LoadError>,
        notice: Option<&'static str>,
    ) -> bool {
        let selected = self.pinned_key();
        let Some(source) = self.sources.get_mut(ticket.provider) else {
            return false;
        };
        if source.pending != Some(ticket) {
            return false;
        }
        source.pending = None;
        source.notice = notice.or_else(|| {
            (source.on_demand.is_some() && rows.is_err()).then_some("Could not load results.")
        });
        let mut ids = HashSet::new();
        source.items = rows
            .unwrap_or_default()
            .into_iter()
            .filter(|item| ids.insert(item.id.clone()))
            .collect();
        self.refresh(selected);
        true
    }

    /// Show a fixed error from the user's last action until they edit, navigate or try again.
    pub fn report_action_error(&mut self, message: &'static str) {
        self.action_error = Some(message);
    }

    pub fn notices(&self) -> impl Iterator<Item = &'static str> + '_ {
        let provider_notices =
            self.sources
                .iter()
                .filter_map(|(provider, source)| match &self.frame.scope {
                    Scope::Global if source.on_demand.is_none() => source.notice,
                    Scope::Provider {
                        source: current, ..
                    } if current == provider => source.notice,
                    _ => None,
                });
        // The compact header gives the user's last action priority over background warnings.
        self.action_error
            .into_iter()
            .chain(provider_notices.take_while(|_| self.action_error.is_none()))
    }

    pub fn loading(&self) -> bool {
        match &self.frame.scope {
            Scope::Global => self
                .sources
                .values()
                .any(|source| source.on_demand.is_none() && source.pending.is_some()),
            Scope::Provider { source, .. } => self.sources[source].pending.is_some(),
            Scope::Actions(_) => false,
        }
    }

    pub fn empty_message(&self) -> Option<&'static str> {
        if !self.matches.is_empty() || self.loading() {
            return None;
        }
        if let Scope::Provider {
            source,
            group: None,
            ..
        } = self.frame.scope
            && let Some(deferred) = &self.sources[source].on_demand
        {
            if self.notices().next().is_some() {
                return None;
            }
            if self.query().is_empty() {
                return Some(deferred.empty_message);
            }
        }
        Some("No matches")
    }

    pub fn scope_label(&self) -> Option<&str> {
        match &self.frame.scope {
            Scope::Global => None,
            Scope::Provider { name, .. } => Some(name),
            Scope::Actions(_) => Some("Actions"),
        }
    }

    pub fn confirming_removal(&self) -> bool {
        self.frame.confirm_delete
    }

    pub fn finish_removal(&mut self, provider: &'static str, id: &str) {
        debug_assert!(matches!(&self.frame.scope, Scope::Actions(target)
            if target.provider == provider && target.id == id));
        self.back();
        let selected = self.pinned_key();
        self.sources
            .get_mut(provider)
            .unwrap()
            .items
            .retain(|item| item.id != id);
        self.refresh(selected);
    }

    pub fn activate(&mut self, alternatives: bool) -> Effect {
        self.action_error = None;
        let Some(key) = self.selected_key() else {
            return Effect::Stay;
        };
        if alternatives {
            self.frame.confirm_delete = false;
            if !self.selected_item().unwrap().alternatives.is_empty() {
                self.enter(Scope::Actions(key));
            }
            return Effect::Stay;
        }
        self.frame.keep_identity = true;
        let item = self.selected_item().unwrap();
        let target = match &self.frame.scope {
            Scope::Actions(target) => target.clone(),
            _ => key,
        };
        let group = matches!(item.primary, Action::EnterGroup)
            .then(|| (item.title.clone(), item.id.clone()));
        let action = item.primary.clone();
        if matches!(&action, Action::Run(action) if action == "delete")
            && matches!(self.frame.scope, Scope::Actions(_))
            && !std::mem::take(&mut self.frame.confirm_delete)
        {
            self.frame.confirm_delete = true;
            self.report_action_error(
                "Remove this item from clipboard history? Enter confirms. Esc cancels.",
            );
            return Effect::Stay;
        }
        match action {
            Action::Dismiss => Effect::Dismiss,
            Action::Scope(name) => {
                let load = self.frame.scope == Scope::Global
                    && self.sources[target.provider].on_demand.is_some();
                self.enter(Scope::Provider {
                    source: target.provider,
                    name: name.clone(),
                    group: (!load).then_some(name),
                });
                if load {
                    Effect::LoadScope(self.start_snapshot(target.provider))
                } else {
                    Effect::Stay
                }
            }
            Action::EnterGroup => {
                let (name, id) = group.unwrap();
                self.enter(Scope::Provider {
                    source: target.provider,
                    name,
                    group: Some(id),
                });
                Effect::Stay
            }
            Action::Run(action) => Effect::Run {
                provider: target.provider,
                id: target.id,
                action,
            },
        }
    }

    pub fn back(&mut self) -> Effect {
        self.action_error = None;
        if std::mem::take(&mut self.frame.confirm_delete) {
            return Effect::Stay;
        }
        if let Some((frame, selected)) = self.history.pop() {
            let mut effect = Effect::Stay;
            if frame.scope == Scope::Global
                && let Scope::Provider {
                    source: provider, ..
                } = self.frame.scope
            {
                let source = self.sources.get_mut(provider).unwrap();
                if source.on_demand.is_some() {
                    source.pending = None;
                    source.items.clear();
                    source.notice = None;
                    effect = Effect::CloseScope;
                }
            }
            self.frame = frame;
            self.refresh(selected);
            effect
        } else {
            Effect::Dismiss
        }
    }

    fn enter(&mut self, scope: Scope) {
        self.frame.keep_identity = true;
        let selected = self.selected_key();
        let old = std::mem::replace(
            &mut self.frame,
            Frame {
                scope,
                ..Frame::default()
            },
        );
        self.history.push((old, selected));
        self.refresh(None);
    }

    pub fn query(&self) -> &str {
        &self.frame.query
    }
    pub fn caret(&self) -> usize {
        self.frame.caret
    }

    fn row(&self, row: Row) -> &Item {
        match row {
            Row::Result(provider, index) => &self.sources[provider].rows(&self.frame.scope)[index],
            Row::Alternative(_, index) => &self.menu[index],
        }
    }

    fn identity(&self, row: Row) -> (&'static str, &str) {
        let provider = match row {
            Row::Result(provider, _) | Row::Alternative(provider, _) => provider,
        };
        (provider, &self.row(row).id)
    }

    fn selected_key(&self) -> Option<Key> {
        let (provider, id) = self.identity(*self.matches.get(self.frame.selected)?);
        Some(Key {
            provider,
            id: id.to_owned(),
        })
    }

    fn pinned_key(&self) -> Option<Key> {
        if self.frame.keep_identity {
            self.selected_key()
        } else {
            None
        }
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.matches
            .get(self.frame.selected)
            .map(|&row| self.row(row))
    }

    /// A provider result, excluding entries in a secondary action menu.
    pub fn selected_result(&self) -> Option<(&'static str, &Item)> {
        let row = *self.matches.get(self.frame.selected)?;
        let Row::Result(provider, _) = row else {
            return None;
        };
        Some((provider, self.row(row)))
    }

    pub fn selected_title(&self) -> Option<&str> {
        self.selected_item().map(|item| item.title.as_str())
    }

    pub fn visible_items(&self) -> impl Iterator<Item = (&Item, bool)> {
        self.matches
            .iter()
            .enumerate()
            .skip(self.frame.first)
            .take(self.capacity)
            .map(|(i, &row)| (self.row(row), i == self.frame.selected))
    }

    pub fn visible_rows(&self) -> impl Iterator<Item = (&str, bool)> {
        self.visible_items()
            .map(|(item, selected)| (item.title.as_str(), selected))
    }

    fn refresh(&mut self, selected: Option<Key>) {
        self.menu.clear();
        if let Scope::Actions(target) = &self.frame.scope
            && let Some(item) = self.sources[target.provider]
                .items
                .iter()
                .find(|i| i.id == target.id)
        {
            self.menu = item
                .alternatives
                .iter()
                .map(|(label, action)| Item::new(label, label, "", action.clone()))
                .collect();
        }
        self.matches = self.ranked(selected.as_ref());
        let position = selected.and_then(|key| {
            self.matches
                .iter()
                .position(|&row| self.identity(row) == (key.provider, key.id.as_str()))
        });
        self.frame.keep_identity = position.is_some();
        self.frame.selected = position.unwrap_or(0);
        self.reveal_selection();
    }

    fn filter(&mut self) {
        self.frame.confirm_delete = false;
        self.action_error = None;
        self.refresh(self.pinned_key());
    }

    pub fn set_capacity(&mut self, visible_rows: usize) {
        self.capacity = visible_rows;
        self.reveal_selection();
    }

    pub fn move_selection(&mut self, delta: isize) {
        let selected = self
            .frame
            .selected
            .saturating_add_signed(delta)
            .min(self.matches.len().saturating_sub(1));
        self.select(selected);
        self.reveal_selection();
    }

    fn select(&mut self, index: usize) {
        if !self.matches.is_empty() {
            self.frame.keep_identity = true;
        }
        if self.frame.selected != index {
            self.frame.selected = index;
            self.frame.confirm_delete = false;
            self.action_error = None;
        }
    }

    /// Select a visible row. Return false for empty space below the results.
    pub fn select_visible(&mut self, offset: usize) -> bool {
        let index = self.frame.first.saturating_add(offset);
        if offset < self.capacity && index < self.matches.len() {
            self.select(index);
            true
        } else {
            false
        }
    }

    pub fn scroll(&mut self, delta: isize) {
        if self.capacity == 0 || self.matches.is_empty() {
            return;
        }
        self.frame.first = self
            .frame
            .first
            .saturating_add_signed(delta)
            .min(self.matches.len().saturating_sub(self.capacity));
        let last = self
            .frame
            .first
            .saturating_add(self.capacity - 1)
            .min(self.matches.len() - 1);
        self.select(self.frame.selected.clamp(self.frame.first, last));
    }

    pub fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.frame.query.insert_str(self.frame.caret, &text);
            self.frame.caret += text.len();
            self.filter();
        }
    }

    pub fn move_left(&mut self) {
        if let Some(previous) = self.frame.query[..self.frame.caret].chars().next_back() {
            self.frame.caret -= previous.len_utf8();
        }
    }

    pub fn move_right(&mut self) {
        if let Some(next) = self.frame.query[self.frame.caret..].chars().next() {
            self.frame.caret += next.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        self.frame.caret = 0;
    }

    pub fn move_end(&mut self) {
        self.frame.caret = self.frame.query.len();
    }

    /// An empty filter pops one scope and returns its exit effect.
    pub fn backspace(&mut self) -> Option<Effect> {
        if self.frame.caret > 0 {
            self.move_left();
            self.frame.query.remove(self.frame.caret);
            self.filter();
        } else if self.frame.query.is_empty() && !self.history.is_empty() {
            return Some(self.back());
        }
        None
    }

    pub fn delete(&mut self) {
        if self.frame.caret < self.frame.query.len() {
            self.frame.query.remove(self.frame.caret);
            self.filter();
        }
    }

    fn reveal_selection(&mut self) {
        // A zero-height viewport retains the selection until a row fits again.
        let capacity = self.capacity.max(1);
        self.frame.first = self
            .frame
            .first
            .min(self.matches.len().saturating_sub(capacity))
            .clamp(
                self.frame.selected.saturating_sub(capacity - 1),
                self.frame.selected,
            );
    }
}
