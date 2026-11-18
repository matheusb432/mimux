use std::ops::Range;

use gtl_wire::terminal_diff::Row;
use ratatui::{
    Frame,
    layout::Rect,
    style::Modifier,
    text::{Line, Span},
    widgets::Paragraph,
};
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

use super::{layout::Entry, pager::Pager, theme::ThemeStyles};

pub(super) fn draw(frame: &mut Frame<'_>, pager: &Pager, area: Rect) {
    for screen in 0..area.height {
        let offset = pager.offset() + usize::from(screen);
        if offset >= pager.layout().screen_rows() {
            break;
        }
        let Some(entry_index) = pager.layout().entry_index_at(offset) else {
            break;
        };
        let entry = &pager.layout().entry(entry_index);
        let source = pager.layout().source(pager.document(), entry);
        let text = pager.layout().text(pager.document(), entry);
        let style =
            source.map_or_else(|| pager.theme.surface_bold, |row| pager.theme.row(row.kind));
        let gutter = pager.layout().gutter(entry.file);
        let mut spans = source.map_or_else(Vec::new, |row| {
            gutter.spans(
                row,
                offset > pager.layout().screen_start(entry.index),
                &pager.theme,
            )
        });
        let gutter_width = if source.is_some() { gutter.width() } else { 0 };
        let (range, padding) = visible_range(pager, entry, offset);
        if padding > 0 {
            spans.push(Span::raw(" ".repeat(padding)));
        }
        let selection = pager
            .selection
            .filter(|_| entry.row_index.is_none() || source.is_some())
            .and_then(|selection| selection.columns(entry_index, text, range.clone()));
        let mut code = styled_spans(text, source, range, &pager.theme);
        if pager.search().matches(entry.index) {
            for span in &mut code {
                span.style = span
                    .style
                    .add_modifier(Modifier::UNDERLINED | Modifier::BOLD);
            }
        }
        spans.extend(code);
        frame.render_widget(
            Paragraph::new(Line::from(spans)).style(style),
            Rect::new(area.x, area.y + screen, area.width, 1),
        );
        if let Some(columns) = selection {
            let start = (gutter_width + padding + columns.start).min(usize::from(area.width));
            let end = (gutter_width + padding + columns.end).min(usize::from(area.width));
            frame.buffer_mut().set_style(
                Rect::new(
                    area.x + u16::try_from(start).unwrap_or(area.width),
                    area.y + screen,
                    u16::try_from(end - start).unwrap_or(0),
                    1,
                ),
                pager.theme.text_selection,
            );
        }
    }
}

pub(super) fn visible_range(pager: &Pager, entry: &Entry, offset: usize) -> (Range<usize>, usize) {
    if pager.wrap() {
        (
            pager
                .layout()
                .visible_range(pager.document(), entry, offset),
            0,
        )
    } else {
        let gutter_width = if entry.row_index.is_some() {
            pager.layout().gutter(entry.file).width()
        } else {
            0
        };
        horizontal_range(
            pager.layout().text(pager.document(), entry),
            pager.pan_columns(),
            usize::from(pager.screen().content.width).saturating_sub(gutter_width),
        )
    }
}

fn styled_spans<'a>(
    text: &'a str,
    source: Option<&Row>,
    range: Range<usize>,
    theme: &ThemeStyles,
) -> Vec<Span<'a>> {
    let Some(row) = source.filter(|row| !row.syntax.is_empty()) else {
        return vec![Span::raw(&text[range])];
    };
    let first = row
        .syntax
        .partition_point(|span| span.byte_end <= range.start);
    row.syntax[first..]
        .iter()
        .take_while(|span| span.byte_start < range.end)
        .filter_map(|span| {
            let start = span.byte_start.max(range.start);
            let end = span.byte_end.min(range.end);
            (start < end).then(|| {
                Span::styled(
                    &text[start..end],
                    span.syntax_class
                        .map_or_else(Default::default, |class| theme.syntax(class)),
                )
            })
        })
        .collect()
}

fn horizontal_range(text: &str, offset: usize, width: usize) -> (Range<usize>, usize) {
    if offset >= text.len() {
        return (text.len()..text.len(), 0);
    }
    let end = offset.saturating_add(width).min(text.len());
    // Document text is printable. The extra byte keeps combining marks attached.
    if text.as_bytes()[..end.saturating_add(1).min(text.len())].is_ascii() {
        return (offset..end, 0);
    }
    let (mut column, mut used, mut padding) = (0, 0, 0);
    let (mut start, mut end) = (text.len(), text.len());
    for (byte, grapheme) in text.grapheme_indices(true) {
        let size = grapheme.width();
        if column < offset {
            column += size;
            if column > offset {
                padding = (column - offset).min(width);
                used = padding;
            }
            continue;
        }
        if used + size > width {
            break;
        }
        start = start.min(byte);
        end = byte + grapheme.len();
        used += size;
    }
    (start..end, padding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_scroll_preserves_wide_graphemes() {
        let text = "界hello";
        let (range, padding) = horizontal_range(text, 1, 4);
        assert_eq!(padding, 1);
        assert_eq!(&text[range], "hel");
    }

    #[test]
    fn horizontal_clipping_keeps_graphemes_at_ascii_boundaries() {
        for (text, offset, width, expected, expected_padding) in [
            ("abcdef", 2, 3, "cde", 0),
            ("abcdef", 20, 3, "", 0),
            ("界hello", 50, 4, "", 0),
            ("abce\u{301} tail", 0, 4, "abce\u{301}", 0),
            ("abce\u{301} tail", 3, 1, "e\u{301}", 0),
            ("ab👩‍💻z", 1, 3, "b👩‍💻", 0),
            ("abc界tail", 0, 3, "abc", 0),
            ("abc界tail", 4, 3, "ta", 1),
            ("abcdef", 1, 0, "", 0),
        ] {
            let (range, padding) = horizontal_range(text, offset, width);
            assert_eq!((&text[range], padding), (expected, expected_padding));
        }
    }
}
