use super::{document::Document, layout::Layout, motion::Direction};

pub(super) struct SearchHit {
    pub number: usize,
    pub entry: usize,
}

#[derive(Default)]
pub(super) struct Search {
    query: String,
    matches: Vec<usize>,
    cursor: Option<usize>,
    pub pending: bool,
    /// Whether the pending server search should move to its first match once it completes.
    pub jump_pending: bool,
}

impl Search {
    pub fn new(query: String, document: &Document, layout: &Layout) -> Self {
        let mut search = Self {
            query,
            ..Self::default()
        };
        search.rebuild(document, layout);
        search
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub fn matches(&self, entry: usize) -> bool {
        self.matches.binary_search(&entry).is_ok()
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = None;
    }

    pub fn rebuild(&mut self, document: &Document, layout: &Layout) {
        self.reset_cursor();
        self.matches.clear();
        self.pending = false;
        if self.query.is_empty() {
            return;
        }
        if document.pages.is_some() {
            self.pending = true;
            return;
        }
        let needle = self.query.to_lowercase();
        self.matches.extend(
            layout
                .entries()
                .filter(|entry| {
                    layout
                        .text(document, entry)
                        .to_lowercase()
                        .contains(&needle)
                })
                .map(|entry| entry.index),
        );
    }

    pub fn complete(&mut self, mut matches: Vec<usize>) {
        matches.sort_unstable();
        matches.dedup();
        self.matches = matches;
        self.cursor = None;
        self.pending = false;
    }

    pub fn first_from(&mut self, offset: usize) -> Option<SearchHit> {
        self.find(offset, Direction::Forward, true)
    }

    pub fn next(&mut self, offset: usize, direction: Direction) -> Option<SearchHit> {
        self.find(self.cursor.unwrap_or(offset), direction, false)
    }

    fn find(
        &mut self,
        cursor: usize,
        direction: Direction,
        include_cursor: bool,
    ) -> Option<SearchHit> {
        if self.matches.is_empty() {
            return None;
        }
        let index = match direction {
            Direction::Forward => {
                let index = self.matches.partition_point(|position| {
                    *position < cursor || !include_cursor && *position == cursor
                });
                if index == self.matches.len() {
                    0
                } else {
                    index
                }
            }
            Direction::Backward => self
                .matches
                .partition_point(|position| *position < cursor)
                .checked_sub(1)
                .unwrap_or(self.matches.len() - 1),
        };
        let position = self.matches[index];
        self.cursor = Some(position);
        Some(SearchHit {
            number: index + 1,
            entry: position,
        })
    }
}
