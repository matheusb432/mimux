use libghostty_vt::{
    fmt::{Format, Formatter, FormatterOptions},
    unicode,
};

use crate::{
    engine::TerminalEngine,
    error::{EngineError, UpstreamResultExt as _},
    geometry::ScreenPosition,
};

/// Text to find on the screen; never empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery(String);

impl SearchQuery {
    /// Returns `None` for empty text, which would match everywhere.
    #[must_use]
    pub fn new(text: String) -> Option<Self> {
        (!text.is_empty()).then_some(Self(text))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One occurrence of a [`SearchQuery`], from its first cell to its last, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SearchMatch {
    pub start: ScreenPosition,
    pub end: ScreenPosition,
}

impl TerminalEngine {
    /// Finds up to `matches_max` case-sensitive occurrences of `query` on the active screen,
    /// including scrollback and matches that span soft-wrapped rows, oldest first.
    ///
    /// Cell positions follow Ghostty's grapheme widths. The search copies the screen's text, so
    /// run it on user request rather than per frame.
    pub fn search(
        &self,
        query: &SearchQuery,
        matches_max: usize,
    ) -> Result<Vec<SearchMatch>, EngineError> {
        if matches_max == 0 {
            return Ok(Vec::new());
        }
        let columns = self.layout().grid.columns();
        let text = {
            let mut formatter = Formatter::new(
                &self.terminal,
                FormatterOptions::new()
                    .with_format(Format::Plain)
                    .with_unwrap(true)
                    .with_trim(false),
            )
            .during("prepare the screen text")?;
            let bytes = formatter
                .format_alloc(None)
                .during("copy the screen text")?;
            String::from_utf8_lossy(&bytes).into_owned()
        };

        let mut matches = Vec::new();
        let mut line_row = 0_u32;
        for line in text.split('\n') {
            let remaining = matches_max.saturating_sub(matches.len());
            if remaining == 0 {
                break;
            }
            let layout = LineLayout::new(line, columns, line_row);
            matches.extend(
                line.match_indices(query.as_str())
                    .filter_map(|(start, matched)| layout.span(start, matched.len()))
                    .take(remaining),
            );
            line_row = line_row.saturating_add(layout.rows_used);
        }
        Ok(matches)
    }
}

/// Where each grapheme cluster of one unwrapped line lands on the grid.
struct LineLayout {
    /// Byte offset where each cluster starts, with the cell it starts in.
    clusters: Vec<(usize, ScreenPosition)>,
    rows_used: u32,
}

impl LineLayout {
    fn new(line: &str, columns: u16, first_row: u32) -> Self {
        let codepoints = line.char_indices().collect::<Vec<_>>();
        let characters = codepoints
            .iter()
            .map(|(_, character)| *character)
            .collect::<Vec<_>>();
        let mut clusters = Vec::new();
        let mut row = first_row;
        let mut column = 0_u16;
        let mut index = 0;
        while let Some(&(byte_offset, character)) = codepoints.get(index) {
            let (consumed, width) = if character.is_ascii() {
                (1, 1)
            } else {
                let (consumed, width) = unicode::grapheme_width(&characters[index..]);
                (consumed.max(1), width)
            };
            let width = u16::from(width);
            if column > 0 && column.saturating_add(width) > columns {
                row = row.saturating_add(1);
                column = 0;
            }
            clusters.push((byte_offset, ScreenPosition { row, column }));
            column = column.saturating_add(width);
            index += consumed;
        }
        Self {
            clusters,
            rows_used: row - first_row + 1,
        }
    }

    /// The cells holding the first and last clusters of the `length` bytes at `offset`.
    fn span(&self, offset: usize, length: usize) -> Option<SearchMatch> {
        Some(SearchMatch {
            start: self.position_at(offset)?,
            end: self.position_at(offset + length.checked_sub(1)?)?,
        })
    }

    /// The cell holding the cluster that contains byte `offset`.
    fn position_at(&self, offset: usize) -> Option<ScreenPosition> {
        let index = self
            .clusters
            .partition_point(|(cluster_offset, _)| *cluster_offset <= offset);
        self.clusters
            .get(index.checked_sub(1)?)
            .map(|(_, position)| *position)
    }
}
