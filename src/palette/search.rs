use super::{Item, Key, Palette, Row, Scope};

/// Empty searches show a short set of suggestions. Typing or entering a scope
/// makes the entire matching snapshot available.
const SUGGESTIONS: usize = 8;

impl Palette {
    pub(super) fn ranked(&self, selected: Option<&Key>) -> Vec<Row> {
        let query = self.frame.query.to_lowercase();
        if self.frame.scope == Scope::Global && query.is_empty() {
            // Interleave providers in a fixed order. Each adapter orders its own
            // suggestions, e.g. most recently accessed tabs first.
            let mut rows = Vec::new();
            'suggestions: for index in 0..SUGGESTIONS {
                for (&provider, snapshot) in &self.sources {
                    if index < snapshot.suggestions().len() {
                        rows.push(Row::Result(provider, index));
                        if rows.len() == SUGGESTIONS {
                            break 'suggestions;
                        }
                    }
                }
            }
            // A late provider can displace the last suggestion. Keep the user's
            // selected item in the shortlist as long as its source still has it.
            if let Some(key) = selected
                && rows.len() == SUGGESTIONS
                && !rows
                    .iter()
                    .any(|&row| self.identity(row) == (key.provider, key.id.as_str()))
                && let Some(index) = self.sources[key.provider]
                    .suggestions()
                    .iter()
                    .position(|i| i.id == key.id)
            {
                rows[SUGGESTIONS - 1] = Row::Result(key.provider, index);
            }
            return rows;
        }

        let mut matches = Vec::new();
        let mut consider = |row, item: &Item| {
            if let Some(score) = score(item, &query) {
                matches.push((score, row));
            }
        };
        match &self.frame.scope {
            Scope::Actions(target) => {
                for (index, item) in self.menu.iter().enumerate() {
                    consider(Row::Alternative(target.provider, index), item);
                }
            }
            scope => {
                for (&provider, snapshot) in &self.sources {
                    for (index, item) in snapshot.rows(scope).iter().enumerate() {
                        if scope.includes(provider, &item.scope) {
                            consider(Row::Result(provider, index), item);
                        }
                    }
                }
            }
        }
        // Stable sorting retains provider order and snapshot order for ties.
        matches.sort_by_key(|(score, _)| *score);
        matches.into_iter().map(|(_, row)| row).collect()
    }
}

fn score(item: &Item, query: &str) -> Option<(u8, bool)> {
    if query.is_empty() {
        return Some((0, false));
    }
    std::iter::once(item.title.as_str())
        .chain(std::iter::once(item.subtitle.as_str()))
        .chain(item.metadata.iter().map(String::as_str))
        .enumerate()
        .filter_map(|(i, field)| {
            field_score(&field.to_lowercase(), query).map(|rank| (rank, i > 0))
        })
        .min()
}

fn field_score(field: &str, query: &str) -> Option<u8> {
    if field == query {
        Some(0)
    } else if field.starts_with(query) {
        Some(1)
    } else if field.contains(query) {
        Some(2)
    } else {
        let mut letters = field.chars();
        query
            .chars()
            .all(|wanted| letters.any(|ch| ch == wanted))
            .then_some(3)
    }
}
