/// The query, matching rows, and visible selection for one invocation of Cue.
pub struct Palette {
    titles: Vec<String>,
    matches: Vec<usize>,
    query: String,
    caret: usize,
    selected: usize,
    first: usize,
    capacity: usize,
}

impl Palette {
    pub fn new(titles: Vec<String>) -> Self {
        Self {
            matches: (0..titles.len()).collect(),
            titles,
            query: String::new(),
            caret: 0,
            selected: 0,
            first: 0,
            capacity: 0,
        }
    }

    pub fn sample() -> Self {
        Self::new((1..=24).map(|n| format!("Sample {n:02}")).collect())
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// Byte offset on a UTF-8 character boundary in the query.
    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selected_title(&self) -> Option<&str> {
        self.matches
            .get(self.selected)
            .map(|&row| self.titles[row].as_str())
    }

    pub fn visible_rows(&self) -> impl Iterator<Item = (&str, bool)> {
        self.matches
            .iter()
            .enumerate()
            .skip(self.first)
            .take(self.capacity)
            .map(|(i, &row)| (self.titles[row].as_str(), i == self.selected))
    }

    pub fn set_capacity(&mut self, visible_rows: usize) {
        self.capacity = visible_rows;
        self.reveal_selection();
    }

    pub fn move_selection(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.matches.len().saturating_sub(1));
        self.reveal_selection();
    }

    /// Select a visible row. Return false for empty space below the results.
    pub fn select_visible(&mut self, offset: usize) -> bool {
        let index = self.first.saturating_add(offset);
        if offset < self.capacity && index < self.matches.len() {
            self.selected = index;
            true
        } else {
            false
        }
    }

    pub fn scroll(&mut self, delta: isize) {
        if self.capacity == 0 || self.matches.is_empty() {
            return;
        }
        self.first = self
            .first
            .saturating_add_signed(delta)
            .min(self.matches.len().saturating_sub(self.capacity));
        let last = self
            .first
            .saturating_add(self.capacity - 1)
            .min(self.matches.len() - 1);
        self.selected = self.selected.clamp(self.first, last);
    }

    pub fn insert(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.query.insert_str(self.caret, &text);
            self.caret += text.len();
            self.filter();
        }
    }

    pub fn move_left(&mut self) {
        if let Some(previous) = self.query[..self.caret].chars().next_back() {
            self.caret -= previous.len_utf8();
        }
    }

    pub fn move_right(&mut self) {
        if let Some(next) = self.query[self.caret..].chars().next() {
            self.caret += next.len_utf8();
        }
    }

    pub fn move_home(&mut self) {
        self.caret = 0;
    }

    pub fn move_end(&mut self) {
        self.caret = self.query.len();
    }

    pub fn backspace(&mut self) {
        if self.caret > 0 {
            self.move_left();
            self.query.remove(self.caret);
            self.filter();
        }
    }

    pub fn delete(&mut self) {
        if self.caret < self.query.len() {
            self.query.remove(self.caret);
            self.filter();
        }
    }

    fn filter(&mut self) {
        let old_row = self.matches.get(self.selected).copied();
        let needle = self.query.to_lowercase();
        self.matches.clear();
        self.matches.extend(
            self.titles
                .iter()
                .enumerate()
                .filter_map(|(row, title)| title.to_lowercase().contains(&needle).then_some(row)),
        );
        self.selected = old_row
            .and_then(|row| self.matches.iter().position(|&i| i == row))
            .unwrap_or(0);
        self.reveal_selection();
    }

    fn reveal_selection(&mut self) {
        // A zero-height viewport retains the selection until a row fits again.
        let capacity = self.capacity.max(1);
        self.first = self
            .first
            .min(self.matches.len().saturating_sub(capacity))
            .clamp(self.selected.saturating_sub(capacity - 1), self.selected);
    }
}
