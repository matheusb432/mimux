use std::ops::Range;

use ratatui::layout::Position;
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

use super::{
    code,
    motion::Direction,
    pager::{Mode, Pager},
};

const COPY_BYTES_MAX: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct TextPosition {
    entry: usize,
    byte: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TextCell {
    start: TextPosition,
    end: TextPosition,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    anchor: TextCell,
    focus: TextCell,
    dragging: bool,
}

impl Selection {
    pub fn remote_copy(self, pager: &Pager) -> Option<super::paging::CopyRequest> {
        let source = pager.document().pages.as_ref()?;
        let range = self.range()?;
        let start = pager.layout().entry(range.start.entry);
        let end = pager.layout().entry(range.end.entry);
        let files = pager
            .document()
            .files()
            .filter(|(file, _)| *file >= start.file && *file <= end.file)
            .map(|(file, _)| pager.document().source_file(file))
            .collect();
        let selection = gtl_wire::terminal_diff::pages::CopySelection::try_new(
            files,
            gtl_wire::terminal_diff::pages::TextPosition {
                row: start.row_index,
                byte: range.start.byte,
            },
            gtl_wire::terminal_diff::pages::TextPosition {
                row: end.row_index,
                byte: range.end.byte,
            },
        )
        .ok()?;
        Some(super::paging::CopyRequest {
            session: source.session.clone(),
            selection,
        })
    }
    pub const fn dragging(self) -> bool {
        self.dragging
    }

    pub const fn stop_dragging(&mut self) {
        self.dragging = false;
    }

    fn range(self) -> Option<Range<TextPosition>> {
        (self.anchor != self.focus)
            .then(|| self.anchor.start.min(self.focus.start)..self.anchor.end.max(self.focus.end))
    }

    pub fn columns(self, entry: usize, text: &str, visible: Range<usize>) -> Option<Range<usize>> {
        let selected = self.range()?;
        if entry < selected.start.entry || entry > selected.end.entry {
            return None;
        }
        let bytes = row_bytes(&selected, entry, text.len());
        let start = bytes.start.max(visible.start);
        let end = bytes.end.min(visible.end);
        if start >= end {
            return None;
        }
        let column = text[visible.start..start].width();
        Some(column..column + text[start..end].width())
    }

    pub fn text(self, pager: &Pager) -> anyhow::Result<String> {
        let Some(range) = self.range() else {
            return Ok(String::new());
        };
        let mut copied = String::new();
        for index in range.start.entry..=range.end.entry {
            let entry = &pager.layout().entry(index);
            anyhow::ensure!(
                entry.row_index.is_none()
                    || pager.layout().source(pager.document(), entry).is_some(),
                "Selection includes unloaded rows; select a smaller range"
            );
            let text = pager.layout().text(pager.document(), entry);
            let text = text
                .get(row_bytes(&range, index, text.len()))
                .ok_or_else(|| anyhow::anyhow!("Selection changed; select the text again"))?;
            let newline = usize::from(index != range.start.entry);
            anyhow::ensure!(
                copied.len() + newline + text.len() <= COPY_BYTES_MAX,
                "Selection is too large to copy (64 KiB maximum); select a smaller range"
            );
            if newline > 0 {
                copied.push('\n');
            }
            copied.push_str(text);
        }
        Ok(copied)
    }
}

fn row_bytes(range: &Range<TextPosition>, entry: usize, length: usize) -> Range<usize> {
    let start = if entry == range.start.entry {
        range.start.byte
    } else {
        0
    };
    let end = if entry == range.end.entry {
        range.end.byte
    } else {
        length
    };
    start..end
}

impl Pager {
    pub fn begin_selection(&mut self, position: Position) {
        self.selection = None;
        if !matches!(self.mode, Mode::Pager)
            || !self.screen().content.contains(position)
            || self.offset() + usize::from(position.y - self.screen().content.y)
                >= self.layout().screen_rows()
        {
            return;
        }
        if let Some(cell) = text_cell(self, position) {
            self.selection = Some(Selection {
                anchor: cell,
                focus: cell,
                dragging: true,
            });
        }
    }

    pub fn extend_selection(&mut self, position: Position) {
        if !self.selection.is_some_and(Selection::dragging) {
            return;
        }
        if let Some(cell) = text_cell(self, position)
            && let Some(selection) = &mut self.selection
        {
            selection.focus = cell;
        }
    }

    pub fn drag_selection(&mut self, position: Position) {
        let content = self.screen().content;
        if position.y < content.y {
            self.scroll(Direction::Backward, 1);
        } else if position.y >= content.bottom() {
            self.scroll(Direction::Forward, 1);
        }
        self.extend_selection(position);
    }

    pub fn finish_selection(&mut self, position: Position) -> bool {
        if !self.selection.is_some_and(Selection::dragging) {
            return false;
        }
        self.extend_selection(position);
        if let Some(selection) = &mut self.selection {
            selection.stop_dragging();
            if selection.range().is_some() {
                return true;
            }
        }
        self.selection = None;
        false
    }
}

fn text_cell(pager: &Pager, position: Position) -> Option<TextCell> {
    let content = pager.screen().content;
    if content.is_empty() {
        return None;
    }
    let row = position.y.clamp(content.y, content.bottom() - 1) - content.y;
    let offset =
        (pager.offset() + usize::from(row)).min(pager.layout().screen_rows().saturating_sub(1));
    let index = pager.layout().entry_index_at(offset)?;
    let entry = &pager.layout().entry(index);
    if entry.row_index.is_some() && pager.layout().source(pager.document(), entry).is_none() {
        return None;
    }
    let gutter = if entry.row_index.is_some() {
        pager.layout().gutter(entry.file).width()
    } else {
        0
    };
    let (visible, padding) = code::visible_range(pager, entry, offset);
    let column = usize::from(position.x.clamp(content.x, content.right() - 1) - content.x)
        .saturating_sub(gutter + padding);
    let text = pager.layout().text(pager.document(), entry);
    let bytes = grapheme_at(&text[visible.clone()], column);
    Some(TextCell {
        start: TextPosition {
            entry: index,
            byte: visible.start + bytes.start,
        },
        end: TextPosition {
            entry: index,
            byte: visible.start + bytes.end,
        },
    })
}

fn grapheme_at(text: &str, column: usize) -> Range<usize> {
    if text.is_ascii() {
        let start = column.min(text.len());
        return start..(start + 1).min(text.len());
    }
    let mut used = 0;
    for (byte, grapheme) in text.grapheme_indices(true) {
        used += grapheme.width();
        if used > column {
            return byte..byte + grapheme.len();
        }
    }
    text.len()..text.len()
}
