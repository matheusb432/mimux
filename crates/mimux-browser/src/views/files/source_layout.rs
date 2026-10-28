//! Wraps preview lines into fixed-height visual rows.
//!
//! Wrapping here instead of in CSS gives every row the same height, so the
//! preview can mount only the rows near the viewport.

use std::ops::{ControlFlow, Range};

use num_traits::ToPrimitive as _;
use unicode_width::UnicodeWidthChar as _;

use crate::views::files::{source_document::SourceDocument, syntax_css::syntax_css_class};

const TAB_COLUMNS: usize = 4;
const WRAP_COLUMNS_MIN: usize = 8;
const UNWRAPPED_COLUMNS_MAX: usize = 4_096;
const VISUAL_ROW_BYTES_MAX: usize = 16_384;
/// Stays below the smallest browser element-height limit (Firefox, about 17.9M px).
const SCROLL_HEIGHT_PX_MAX: f64 = 16_000_000.0;

/// Monospace cell size measured from the rendered preview font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SourceMetrics {
    column_width_px: f64,
    row_height_px: f64,
}

impl SourceMetrics {
    /// Returns `None` until the probe has a positive rendered size.
    pub(crate) fn from_probe(width_px: f64, height_px: f64, characters: usize) -> Option<Self> {
        let characters = f64::from(u32::try_from(characters).ok()?);
        let column_width_px = width_px / characters;
        (column_width_px.is_finite() && column_width_px > 0.0 && height_px > 0.0).then_some(Self {
            column_width_px,
            row_height_px: height_px,
        })
    }

    /// Returns the height of `rows` stacked rows.
    pub(crate) fn rows_height_px(self, rows: usize) -> f64 {
        f64::from(u32::try_from(rows).unwrap_or(u32::MAX)) * self.row_height_px
    }

    /// Returns a row's scroll offset in whole pixels.
    pub(crate) fn row_top_px(self, row: usize) -> i32 {
        self.rows_height_px(row)
            .round()
            .to_i32()
            .unwrap_or(i32::MAX)
    }

    /// Returns the row at the top edge of a scroll offset.
    pub(crate) fn row_at(self, scroll_top_px: f64) -> usize {
        whole_units(scroll_top_px, self.row_height_px)
    }

    /// Returns the code columns left beside a gutter of `gutter_columns`.
    pub(crate) fn wrap_columns(self, width_px: f64, gutter_columns: usize) -> WrapColumns {
        WrapColumns::clamped(
            whole_units(width_px, self.column_width_px).saturating_sub(gutter_columns),
        )
    }

    /// Returns how many rows fit below the browser's element-height limit.
    pub(crate) fn rows_max(self) -> usize {
        whole_units(SCROLL_HEIGHT_PX_MAX, self.row_height_px)
    }

    /// Rows to mount: the visible rows plus one viewport of overscan on each side.
    pub(crate) fn mounted_rows(
        self,
        scroll_top_px: f64,
        viewport_height_px: f64,
        row_count: usize,
    ) -> Range<usize> {
        let viewport_rows = whole_units(viewport_height_px, self.row_height_px) + 1;
        let first_visible = self.row_at(scroll_top_px);
        let start = first_visible.saturating_sub(viewport_rows).min(row_count);
        let end = first_visible
            .saturating_add(viewport_rows.saturating_mul(2))
            .min(row_count);
        start..end
    }
}

fn whole_units(length_px: f64, unit_px: f64) -> usize {
    (length_px / unit_px)
        .floor()
        .max(0.0)
        .to_usize()
        .unwrap_or(usize::MAX)
}

/// Returns the gutter width: the widest line number, at least two digits, plus a gap.
pub(crate) fn gutter_columns(line_count: usize) -> usize {
    line_count.to_string().len().max(2) + 1
}

/// Monospace columns available to code on one visual row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WrapColumns(usize);

impl WrapColumns {
    /// Very narrow viewports still wrap at a readable minimum and clip the rest.
    pub(crate) fn clamped(columns: usize) -> Self {
        Self(columns.max(WRAP_COLUMNS_MIN))
    }
}

/// One visual row: a slice of a logical line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VisualRow {
    line: usize,
    byte_range: Range<usize>,
    starts_line: bool,
    /// The row's first column in its logical line, which anchors tab stops.
    column_start: usize,
    /// Blank columns before a continuation row, aligning it with the line's indentation.
    indent_columns: usize,
}

impl VisualRow {
    pub(crate) const fn line(&self) -> usize {
        self.line
    }

    /// Returns the one-based line number on a line's first row only.
    pub(crate) const fn line_number(&self) -> Option<usize> {
        if self.starts_line {
            Some(self.line + 1)
        } else {
            None
        }
    }

    pub(crate) const fn indent_columns(&self) -> usize {
        self.indent_columns
    }
}

/// Every visual row of a document at one wrap width.
#[derive(Debug)]
pub(crate) struct SourceLayout {
    rows: Vec<VisualRow>,
    lines_shown: usize,
    columns_unwrapped: Option<usize>,
    wraps_lines: bool,
}

impl SourceLayout {
    /// Lays out lines until `rows_max`, after which the preview ends early.
    pub(crate) fn new(document: &SourceDocument, columns: WrapColumns, rows_max: usize) -> Self {
        let mut layout = Self {
            rows: Vec::with_capacity(document.line_count().min(rows_max)),
            lines_shown: 0,
            columns_unwrapped: None,
            wraps_lines: false,
        };
        for (line, line_bytes) in document.line_byte_ranges().enumerate() {
            layout.lines_shown = line + 1;
            let flow = wrap_line(document.text(line_bytes.clone()), columns, |row| {
                layout.push_row(line, &line_bytes, &row, rows_max)
            });
            if flow.is_break() || layout.rows.len() == rows_max {
                break;
            }
        }
        layout
    }

    fn push_row(
        &mut self,
        line: usize,
        line_bytes: &Range<usize>,
        row: &LineRow,
        rows_max: usize,
    ) -> ControlFlow<()> {
        if self.rows.len() == rows_max {
            return ControlFlow::Break(());
        }
        self.wraps_lines |= row.byte_range.start != 0 || row.byte_range.end < line_bytes.len();
        self.rows.push(VisualRow {
            line,
            byte_range: line_bytes.start + row.byte_range.start
                ..line_bytes.start + row.byte_range.end,
            starts_line: row.byte_range.start == 0,
            column_start: row.column_start,
            indent_columns: row.indent_columns,
        });
        ControlFlow::Continue(())
    }

    /// Keeps ordinary lines intact; exceptionally long lines still have bounded DOM rows.
    pub(crate) fn unwrapped(document: &SourceDocument, rows_max: usize) -> Self {
        let mut layout = Self::new(
            document,
            WrapColumns::clamped(UNWRAPPED_COLUMNS_MAX),
            rows_max,
        );
        let mut columns_max = 0;
        for row in &layout.rows {
            let columns = document
                .text(row.byte_range.clone())
                .chars()
                .fold(row.column_start, |column, character| {
                    column + character_columns(character, column)
                })
                - row.column_start
                + row.indent_columns;
            columns_max = columns_max.max(columns);
        }
        layout.columns_unwrapped = Some(columns_max);
        layout
    }

    pub(crate) const fn columns_unwrapped(&self) -> Option<usize> {
        self.columns_unwrapped
    }

    pub(crate) const fn unwrapped_fallback(&self) -> bool {
        self.columns_unwrapped.is_some() && self.wraps_lines
    }

    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub(crate) fn row(&self, index: usize) -> Option<&VisualRow> {
        self.rows.get(index)
    }

    /// Returns the first row of `line`, or the last row when the row cap hid the line.
    pub(crate) fn first_row_of_line(&self, line: usize) -> usize {
        let after = self.rows.partition_point(|row| row.line < line);
        if self.rows.get(after).is_some_and(|row| row.line == line) {
            after
        } else {
            after.saturating_sub(1)
        }
    }

    /// Returns the last line shown when the row cap cut the document short.
    pub(crate) fn truncated_after_line(&self, document: &SourceDocument) -> Option<usize> {
        (self.lines_shown < document.line_count()).then_some(self.lines_shown)
    }
}

/// Renders a row's code as escaped HTML with one span per syntax token.
///
/// A single markup string lets the browser build each row in one DOM call,
/// which keeps fast scrolling through densely highlighted text smooth.
pub(crate) fn row_html(document: &SourceDocument, row: &VisualRow) -> String {
    let mut html = String::with_capacity(row.byte_range.len() * 2);
    let mut column = row.column_start;
    for (byte_range, class) in document.tokens().segments(row.byte_range.clone()) {
        let text = document.text(byte_range);
        match class {
            Some(class) => {
                html.push_str("<span class=\"");
                html.push_str(syntax_css_class(class));
                html.push_str("\">");
                push_text(&mut html, text, &mut column);
                html.push_str("</span>");
            }
            None => push_text(&mut html, text, &mut column),
        }
    }
    html
}

/// Appends text as HTML, expanding tabs to the stops tracked by `column`.
fn push_text(html: &mut String, text: &str, column: &mut usize) {
    for character in text.chars() {
        let width = character_columns(character, *column);
        match character {
            '\t' => html.extend(std::iter::repeat_n(' ', width)),
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            _ => html.push(character),
        }
        *column += width;
    }
}

fn character_columns(character: char, column: usize) -> usize {
    match character {
        '\t' => TAB_COLUMNS - column % TAB_COLUMNS,
        // Most source text is printable ASCII, which skips the Unicode width tables.
        ' '..='~' => 1,
        _ => character.width().unwrap_or(0),
    }
}

/// Rows may break after these characters, as in common editors.
const fn breaks_after(character: char) -> bool {
    matches!(
        character,
        ' ' | '\t' | ')' | ']' | '}' | '?' | '|' | '/' | '&' | '.' | ',' | ';'
    )
}

struct LineRow {
    byte_range: Range<usize>,
    column_start: usize,
    indent_columns: usize,
}

/// Greedily fills rows, breaking after the latest break character when the
/// carried text fits the continuation row and mid-token otherwise. Trailing
/// whitespace may overhang the edge so continuation rows start with text.
fn wrap_line(
    line: &str,
    columns: WrapColumns,
    mut emit: impl FnMut(LineRow) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let columns = columns.0;
    // Except tabs, a character occupies no more columns than its UTF-8 bytes.
    if line.len() <= columns.min(VISUAL_ROW_BYTES_MAX) && !line.contains('\t') {
        return emit(LineRow {
            byte_range: 0..line.len(),
            column_start: 0,
            indent_columns: 0,
        });
    }
    let hanging_columns = leading_columns(line).min(columns / 2);
    let mut row = LineRow {
        byte_range: 0..0,
        column_start: 0,
        indent_columns: 0,
    };
    let mut column = 0;
    let mut break_after: Option<(usize, usize)> = None;
    for (byte, character) in line.char_indices() {
        let width = character_columns(character, column);
        let row_width = row.indent_columns + column - row.column_start;
        let overflows = row_width + width > columns;
        let byte_limit = byte - row.byte_range.start >= VISUAL_ROW_BYTES_MAX;
        if byte > row.byte_range.start && ((overflows && !character.is_whitespace()) || byte_limit)
        {
            let (end_byte, end_column) = break_after
                .filter(|&(_, break_column)| {
                    hanging_columns + column - break_column + width <= columns
                })
                .unwrap_or((byte, column));
            row.byte_range.end = end_byte;
            let next = LineRow {
                byte_range: end_byte..end_byte,
                column_start: end_column,
                indent_columns: hanging_columns,
            };
            emit(std::mem::replace(&mut row, next))?;
            break_after = None;
        }
        column += width;
        if breaks_after(character) {
            break_after = Some((byte + character.len_utf8(), column));
        }
    }
    row.byte_range.end = line.len();
    emit(row)
}

fn leading_columns(line: &str) -> usize {
    let mut column = 0;
    for character in line
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
    {
        column += character_columns(character, column);
    }
    column
}

#[cfg(test)]
mod tests {
    use mimux_models::file_preview::syntax_tokens::SyntaxTokens;

    use super::*;

    fn wrapped(line: &str, columns: usize) -> Vec<(String, usize)> {
        let mut rows = Vec::new();
        let _ = wrap_line(line, WrapColumns::clamped(columns), |row| {
            rows.push((line[row.byte_range].to_owned(), row.indent_columns));
            ControlFlow::Continue(())
        });
        rows
    }

    #[test]
    fn long_lines_break_after_the_last_break_character_that_fits() {
        assert_eq!(
            wrapped("let value = compute(first, second);", 16),
            [
                ("let value = ".to_owned(), 0),
                ("compute(first, ".to_owned(), 0),
                ("second);".to_owned(), 0),
            ]
        );
    }

    #[test]
    fn continuation_rows_hang_at_the_line_indentation_up_to_half_the_width() {
        assert_eq!(
            wrapped("    call(alpha, beta, gamma)", 16),
            [
                ("    call(alpha, ".to_owned(), 0),
                ("beta, gamma)".to_owned(), 4),
            ]
        );
        assert_eq!(wrapped("\t\t\tx = 1 + 2 + 3", 8)[1].1, 4);
    }

    #[test]
    fn unbreakable_tokens_break_at_the_column_limit() {
        assert_eq!(
            wrapped("abcdefghijklmnopqrstu", 8),
            [
                ("abcdefgh".to_owned(), 0),
                ("ijklmnop".to_owned(), 0),
                ("qrstu".to_owned(), 0),
            ]
        );
    }

    #[test]
    fn wide_characters_count_two_columns() {
        assert_eq!(
            wrapped("界界界界界", 8),
            [("界界界界".to_owned(), 0), ("界".to_owned(), 0)]
        );
    }

    fn text_html(text: &str, column: usize) -> (String, usize) {
        let mut html = String::new();
        let mut column = column;
        push_text(&mut html, text, &mut column);
        (html, column)
    }

    #[test]
    fn tabs_expand_to_stops_anchored_at_the_line_start() {
        assert_eq!(text_html("a\tb", 0), ("a   b".to_owned(), 5));
        assert_eq!(text_html("a\tb", 2), ("a b".to_owned(), 5));
    }

    #[test]
    fn markup_characters_are_escaped() {
        assert_eq!(
            text_html("<a href=\"x\">&</a>", 0).0,
            "&lt;a href=\"x\"&gt;&amp;&lt;/a&gt;"
        );
    }

    #[test]
    fn trailing_whitespace_overhangs_instead_of_starting_a_row() {
        assert_eq!(
            wrapped("abcdefg      h", 8),
            [("abcdefg      ".to_owned(), 0), ("h".to_owned(), 0)]
        );
    }

    #[test]
    fn short_lines_preserve_unicode_and_expand_tabs_before_wrapping() {
        assert_eq!(wrapped("a界é", 8), [("a界é".to_owned(), 0)]);
        assert_eq!(
            wrapped("\t\t\tx", 8),
            [("\t\t\t".to_owned(), 0), ("x".to_owned(), 4)],
        );
    }

    #[test]
    fn wide_viewports_still_bound_row_bytes() {
        let text = "x".repeat(VISUAL_ROW_BYTES_MAX + 1);
        let rows = wrapped(&text, text.len());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.len(), VISUAL_ROW_BYTES_MAX);
        assert_eq!(rows[1].0, "x");
    }

    #[test]
    fn empty_lines_produce_one_empty_row() {
        assert_eq!(wrapped("", 8), [(String::new(), 0)]);
    }

    fn document(text: &str) -> SourceDocument {
        SourceDocument::new(text.to_owned(), SyntaxTokens::default())
    }

    #[test]
    fn row_html_splits_tokens_at_row_boundaries() {
        let text = "x = \"abcdefgh\"";
        let highlight = mimux_wire::pb::SyntaxHighlight {
            token_byte_gaps: vec![4],
            token_byte_lengths: vec![10],
            token_classes: vec![i32::from(mimux_wire::pb::SyntaxTokenClass::String)],
        };
        let tokens = mimux_wire::decode_syntax_highlight(&highlight, text.as_bytes()).unwrap();
        let source = SourceDocument::new(text.to_owned(), tokens);
        let layout = SourceLayout::new(&source, WrapColumns::clamped(8), 10);

        let rows = (0..layout.row_count())
            .map(|index| row_html(&source, layout.row(index).unwrap()))
            .collect::<Vec<_>>();

        assert_eq!(
            rows,
            [
                "x = ",
                "<span class=\"syntax-string\">\"abcdefg</span>",
                "<span class=\"syntax-string\">h\"</span>",
            ]
        );
    }

    #[test]
    fn layout_numbers_only_first_rows_and_stops_at_the_row_cap() {
        let source = document("short\nabcdefghijklmnopqrstu\nlast\n");

        let layout = SourceLayout::new(&source, WrapColumns::clamped(8), 10);
        let numbers = (0..layout.row_count())
            .map(|index| layout.row(index).unwrap().line_number())
            .collect::<Vec<_>>();
        assert_eq!(numbers, [Some(1), Some(2), None, None, Some(3)]);
        assert_eq!(layout.truncated_after_line(&source), None);

        let capped = SourceLayout::new(&source, WrapColumns::clamped(8), 3);
        assert_eq!(capped.row_count(), 3);
        assert_eq!(capped.truncated_after_line(&source), Some(2));

        assert_eq!(layout.first_row_of_line(2), 4);
        assert_eq!(capped.first_row_of_line(2), 2);
    }

    #[test]
    fn unwrapped_layout_preserves_long_lines_and_measures_tabs_and_wide_characters() {
        let source = document("\t界abcdefghijklmnop\nlast\n");
        let layout = SourceLayout::unwrapped(&source, 10);
        assert_eq!(layout.row_count(), 2);
        assert_eq!(layout.columns_unwrapped(), Some(22));
        assert_eq!(
            row_html(&source, layout.row(0).unwrap()),
            "    界abcdefghijklmnop"
        );
        assert_eq!(
            SourceLayout::unwrapped(&source, 1).truncated_after_line(&source),
            Some(1)
        );
    }

    #[test]
    fn horizontal_preview_wraps_exceptional_lines_without_losing_source() {
        let at_limit = document(&"x".repeat(UNWRAPPED_COLUMNS_MAX));
        assert!(!SourceLayout::unwrapped(&at_limit, 10).unwrapped_fallback());
        for text in [
            "x".repeat(UNWRAPPED_COLUMNS_MAX + 1),
            " ".repeat(VISUAL_ROW_BYTES_MAX + 1),
            "\u{301}".repeat(VISUAL_ROW_BYTES_MAX),
        ] {
            let source = document(&text);
            let layout = SourceLayout::unwrapped(&source, 10);
            assert!(layout.unwrapped_fallback());
            assert!(
                layout
                    .rows
                    .iter()
                    .all(|row| row.byte_range.len() <= VISUAL_ROW_BYTES_MAX + 3)
            );
            let reconstructed = layout
                .rows
                .iter()
                .map(|row| source.text(row.byte_range.clone()))
                .collect::<String>();
            assert_eq!(reconstructed, text);
            assert_eq!(
                layout
                    .rows
                    .iter()
                    .filter(|row| row.line_number().is_some())
                    .count(),
                1
            );
        }
    }

    #[test]
    fn mounted_rows_cover_one_viewport_of_overscan_on_each_side() {
        let metrics = SourceMetrics::from_probe(80.0, 20.0, 10).unwrap();

        assert_eq!(metrics.mounted_rows(0.0, 100.0, 1_000), 0..12);
        assert_eq!(metrics.mounted_rows(2_000.0, 100.0, 1_000), 94..112);
        assert_eq!(metrics.mounted_rows(19_990.0, 100.0, 1_000), 993..1_000);
        assert_eq!(metrics.mounted_rows(0.0, 100.0, 0), 0..0);
    }

    #[test]
    fn wrap_columns_leave_room_for_the_gutter() {
        let metrics = SourceMetrics::from_probe(80.0, 20.0, 10).unwrap();

        assert_eq!(metrics.wrap_columns(363.0, 4), WrapColumns(41));
        assert_eq!(metrics.wrap_columns(40.0, 4), WrapColumns(WRAP_COLUMNS_MIN));
        assert_eq!(SourceMetrics::from_probe(0.0, 20.0, 10), None);
    }
}
