//! Lays out saved Markdown in terminal rows, joining soft line breaks as Markdown renders them.
//! Fenced code, tables, and quotes keep their own rows.

use std::borrow::Cow;

use ratatui::{
    style::{Style, Stylize as _},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use super::{COLOR_EMPHASIS, COLOR_MUTED, COLOR_RULE, clean};

/// Narrower item text drops its hanging indent instead of wrapping one word per row.
const HANGING_TEXT_WIDTH_MIN: usize = 10;

/// Rows are laid out on demand, as far as the preview shows or scrolls, since a body can hold
/// megabytes. Every call must pass the same body.
pub(super) struct BodyLayout {
    builder: Builder,
    /// Where the next unread source line starts in the body.
    source_offset: usize,
    complete: bool,
}

impl BodyLayout {
    pub fn new(width: u16) -> Self {
        Self {
            builder: Builder {
                width: usize::from(width).max(1),
                lines: Vec::new(),
                rows_by_source_line: Vec::new(),
                block: None,
                fence: None,
                pending: None,
            },
            source_offset: 0,
            complete: false,
        }
    }

    pub fn lines(&self) -> &[Line<'static>] {
        &self.builder.lines
    }

    /// Whether every source line is laid out, so `lines` holds the whole body.
    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Lays out source lines until `rows` rows exist or the body ends.
    pub fn extend_to_rows(&mut self, body: &str, rows: usize) {
        while self.builder.lines.len() < rows && self.push_next(body) {}
    }

    /// Lays out through `line` and returns its first row; joined lines share their block's row.
    pub fn row_of_source_line(&mut self, body: &str, line: usize) -> usize {
        while self.builder.rows_by_source_line.len() <= line && self.push_next(body) {}
        self.builder
            .rows_by_source_line
            .get(line)
            .copied()
            .unwrap_or(self.builder.lines.len())
    }

    /// Returns whether more source or pending rows remained.
    fn push_next(&mut self, body: &str) -> bool {
        if self.complete {
            return false;
        }
        loop {
            if let Some(line) = self.builder.pending.as_mut().and_then(Iterator::next) {
                self.builder.lines.push(line);
                return true;
            }
            self.builder.pending = None;
            let Some(source) = body
                .get(self.source_offset..)
                .and_then(|rest| rest.split_inclusive('\n').next())
            else {
                self.builder.flush();
                self.complete = self.builder.pending.is_none();
                return !self.complete;
            };
            let line = source.strip_suffix('\n').unwrap_or(source);
            let rows = self.builder.lines.len();
            if self.builder.push(line.strip_suffix('\r').unwrap_or(line)) {
                self.source_offset += source.len();
            }
            if self.builder.lines.len() > rows {
                return true;
            }
        }
    }
}

/// A paragraph or list item that later lines may join.
struct Block {
    indent: usize,
    /// The list or quote marker with its trailing space.
    marker: Option<Cow<'static, str>>,
    /// Text between hard line breaks; each part wraps separately.
    parts: Vec<String>,
    style: Style,
    source_lines: usize,
    hard_break: bool,
}

struct Builder {
    width: usize,
    lines: Vec<Line<'static>>,
    rows_by_source_line: Vec<usize>,
    block: Option<Block>,
    /// The characters that close the open code fence.
    fence: Option<&'static str>,
    pending: Option<PendingRows>,
}

impl Builder {
    /// Defers standalone rows until the preceding block's screen height is known.
    fn push(&mut self, raw: &str) -> bool {
        let line = clean_line(raw.trim_end());
        let indent = line
            .chars()
            .take_while(|character| *character == ' ')
            .count();
        let content = &line[indent..];
        let hard_break = raw.ends_with("  ") || content.ends_with('\\');
        if self.block.is_some()
            && (content.is_empty()
                || ["```", "~~~"]
                    .iter()
                    .any(|fence| content.starts_with(fence))
                || is_heading(content)
                || is_rule(content)
                || content.starts_with(['|', '>']))
        {
            self.flush();
            return false;
        }
        if let Some(fence) = self.fence {
            let closing = content.starts_with(fence);
            if closing {
                self.fence = None;
            }
            self.push_verbatim(
                &line,
                if closing {
                    Style::new().fg(COLOR_MUTED)
                } else {
                    Style::new()
                },
            );
            return true;
        }
        if content.is_empty() {
            self.rows_by_source_line.push(self.lines.len());
            if self.lines.last().is_some_and(|line| line.width() > 0) {
                self.lines.push(Line::default());
            }
            return true;
        }
        if let Some(fence) = ["```", "~~~"]
            .into_iter()
            .find(|fence| content.starts_with(fence))
        {
            self.fence = Some(fence);
            self.push_verbatim(&line, Style::new().fg(COLOR_MUTED));
            return true;
        }
        if is_heading(content) {
            self.open(
                indent,
                None,
                content,
                Style::new().fg(COLOR_EMPHASIS).bold(),
            );
            self.flush();
            return true;
        }
        if is_rule(content) {
            self.rows_by_source_line.push(self.lines.len());
            self.lines
                .push(Line::from("─".repeat(self.width)).fg(COLOR_RULE));
            return true;
        }
        if content.starts_with('|') {
            self.push_verbatim(&line, Style::new());
            return true;
        }
        if let Some(quote) = content.strip_prefix('>') {
            self.open(
                indent,
                Some(Cow::Borrowed("> ")),
                quote.trim_start(),
                Style::new().fg(COLOR_MUTED),
            );
            self.flush();
            return true;
        }
        if let Some((marker, text)) = list_item(content) {
            self.open(indent, Some(marker), text, Style::new());
        } else if let Some(block) = &mut self.block {
            let text = content.strip_suffix('\\').unwrap_or(content);
            match block.parts.last_mut() {
                Some(part) if !block.hard_break => {
                    part.push(' ');
                    part.push_str(text);
                }
                _ => block.parts.push(text.to_string()),
            }
            block.source_lines += 1;
        } else {
            self.open(indent, None, content, Style::new());
        }
        if let Some(block) = &mut self.block {
            block.hard_break = hard_break;
        }
        true
    }

    fn open(&mut self, indent: usize, marker: Option<Cow<'static, str>>, text: &str, style: Style) {
        self.flush();
        self.block = Some(Block {
            indent,
            marker,
            parts: vec![text.strip_suffix('\\').unwrap_or(text).to_string()],
            style,
            source_lines: 1,
            hard_break: false,
        });
    }

    fn flush(&mut self) {
        let Some(block) = self.block.take() else {
            return;
        };
        let start = self.lines.len();
        self.rows_by_source_line
            .extend(std::iter::repeat_n(start, block.source_lines));
        self.pending = Some(PendingRows::Block(BlockRows::new(block, self.width)));
    }

    /// Keeps the source line's own spacing, breaking it only at the pane edge.
    fn push_verbatim(&mut self, line: &str, style: Style) {
        self.rows_by_source_line.push(self.lines.len());
        self.pending = Some(PendingRows::Verbatim(VerbatimRows {
            text: line.to_string(),
            offset: 0,
            width: self.width,
            style,
            emitted: false,
        }));
    }
}

enum PendingRows {
    Block(BlockRows),
    Verbatim(VerbatimRows),
}

impl Iterator for PendingRows {
    type Item = Line<'static>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Block(rows) => rows.next(),
            Self::Verbatim(rows) => rows.next(),
        }
    }
}

struct BlockRows {
    parts: std::vec::IntoIter<String>,
    current: Option<WrapRows>,
    first_width: usize,
    rest_width: usize,
    first_part: bool,
    first_prefix: Option<Vec<Span<'static>>>,
    hanging: usize,
    style: Style,
}

impl BlockRows {
    fn new(block: Block, width: usize) -> Self {
        let marker = block.marker;
        let marker_width = marker.as_deref().map_or(0, str::width);
        let indent = if block.indent.min(width / 4) + marker_width + HANGING_TEXT_WIDTH_MIN > width
        {
            0
        } else {
            block.indent.min(width / 4)
        };
        let hanging = if width.saturating_sub(indent + marker_width) < HANGING_TEXT_WIDTH_MIN {
            0
        } else {
            indent + marker_width
        };
        let first_width = width.saturating_sub(indent + marker_width).max(1);
        let rest_width = width.saturating_sub(hanging).max(1);
        let first_prefix = Some(
            std::iter::once(spaces(indent))
                .chain(marker.map(|marker| Span::styled(marker, Style::new().fg(COLOR_EMPHASIS))))
                .collect::<Vec<_>>(),
        );
        Self {
            parts: block.parts.into_iter(),
            current: None,
            first_width,
            rest_width,
            first_part: true,
            first_prefix,
            hanging,
            style: block.style,
        }
    }
}

impl Iterator for BlockRows {
    type Item = Line<'static>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(row) = self.current.as_mut().and_then(Iterator::next) {
                let mut spans = self
                    .first_prefix
                    .take()
                    .unwrap_or_else(|| vec![spaces(self.hanging)]);
                spans.push(Span::styled(row, self.style));
                return Some(Line::from(spans));
            }
            let part = self.parts.next()?;
            self.current = Some(WrapRows::new(
                part,
                if self.first_part {
                    self.first_width
                } else {
                    self.rest_width
                },
                self.rest_width,
            ));
            self.first_part = false;
        }
    }
}

struct VerbatimRows {
    text: String,
    offset: usize,
    width: usize,
    style: Style,
    emitted: bool,
}

impl Iterator for VerbatimRows {
    type Item = Line<'static>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset == self.text.len() && self.emitted {
            return None;
        }
        let mut row = String::new();
        let mut row_width = 0;
        for character in self.text[self.offset..].chars() {
            let character_width = character.width().unwrap_or(0);
            if row_width + character_width > self.width && row_width > 0 {
                break;
            }
            row.push(character);
            row_width += character_width;
            self.offset += character.len_utf8();
        }
        self.emitted = true;
        Some(Line::from(row).style(self.style))
    }
}

/// Breaks text between words, splitting only words wider than a row.
pub(super) fn wrap(text: String, first_width: usize, rest_width: usize) -> Vec<String> {
    wrap_rows(text, first_width, rest_width).collect()
}

/// Wraps lazily, so a caller that keeps a few rows lays out only those.
pub(super) fn wrap_rows(
    text: String,
    first_width: usize,
    rest_width: usize,
) -> impl Iterator<Item = String> {
    WrapRows::new(text, first_width, rest_width)
}

struct WrapRows {
    text: String,
    direct: bool,
    offset: usize,
    word_end: usize,
    word_splitting: bool,
    first_width: usize,
    rest_width: usize,
    emitted: bool,
}

impl WrapRows {
    fn new(text: String, first_width: usize, rest_width: usize) -> Self {
        let direct = !text.contains("  ")
            && !text.starts_with(' ')
            && !text.ends_with(' ')
            && text.width() <= first_width;
        Self {
            text,
            direct,
            offset: 0,
            word_end: 0,
            word_splitting: false,
            first_width,
            rest_width,
            emitted: false,
        }
    }

    fn advance_word(&mut self) -> bool {
        if self.offset < self.word_end {
            return true;
        }
        self.offset += self.text[self.offset..]
            .bytes()
            .take_while(|byte| *byte == b' ')
            .count();
        if self.offset == self.text.len() {
            return false;
        }
        self.word_end = self.text[self.offset..]
            .find(' ')
            .map_or(self.text.len(), |end| self.offset + end);
        self.word_splitting = false;
        true
    }

    fn push_word(&mut self, row: &mut String, row_width: &mut usize, width_max: usize) -> bool {
        if self.word_splitting {
            return false;
        }
        let word = &self.text[self.offset..self.word_end];
        let word_width = word.width();
        let space = usize::from(*row_width > 0);
        if *row_width + space + word_width > width_max {
            return false;
        }
        if space == 1 {
            row.push(' ');
        }
        row.push_str(word);
        *row_width += space + word_width;
        self.offset = self.word_end;
        true
    }

    fn push_word_part(&mut self, row: &mut String, row_width: &mut usize, width_max: usize) {
        for character in self.text[self.offset..self.word_end].chars() {
            let character_width = character.width().unwrap_or(0);
            if *row_width + character_width > width_max && *row_width > 0 {
                break;
            }
            row.push(character);
            *row_width += character_width;
            self.offset += character.len_utf8();
        }
    }
}

impl Iterator for WrapRows {
    type Item = String;

    fn next(&mut self) -> Option<Self::Item> {
        if self.direct && !self.emitted {
            self.emitted = true;
            return Some(std::mem::take(&mut self.text));
        }
        if self.direct {
            return None;
        }
        let width_max = if self.emitted {
            self.rest_width
        } else {
            self.first_width
        };
        let mut row = String::new();
        let mut row_width = 0;
        while self.advance_word() {
            if self.push_word(&mut row, &mut row_width, width_max) {
                continue;
            }
            self.word_splitting = true;
            if row_width > 0 {
                break;
            }
            self.push_word_part(&mut row, &mut row_width, width_max);
            if self.offset < self.word_end {
                break;
            }
        }
        if row_width > 0 || !self.emitted {
            self.emitted = true;
            Some(row)
        } else {
            None
        }
    }
}

/// Borrows lines without control characters, which most are.
fn clean_line(line: &str) -> Cow<'_, str> {
    if line.contains(char::is_control) {
        Cow::Owned(clean(line))
    } else {
        Cow::Borrowed(line)
    }
}

fn spaces(count: usize) -> Span<'static> {
    const SPACES: &str = "                                                                ";
    SPACES
        .get(..count)
        .map_or_else(|| Span::raw(" ".repeat(count)), Span::raw)
}

fn is_heading(content: &str) -> bool {
    let level = content
        .chars()
        .take_while(|character| *character == '#')
        .count();
    (1..=6).contains(&level)
        && content[level..]
            .chars()
            .next()
            .is_none_or(|character| character == ' ')
}

fn is_rule(content: &str) -> bool {
    let mut characters = content.chars().filter(|character| *character != ' ');
    let Some(first) = characters
        .next()
        .filter(|first| matches!(first, '-' | '*' | '_'))
    else {
        return false;
    };
    let mut count = 1;
    for character in characters {
        if character != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

fn list_item(content: &str) -> Option<(Cow<'static, str>, &str)> {
    let bullet = content
        .chars()
        .next()
        .filter(|character| matches!(character, '-' | '*' | '+'));
    let marker_length = if bullet.is_some() {
        1
    } else {
        let digits = content.chars().take_while(char::is_ascii_digit).count();
        if !(1..=9).contains(&digits) || !content[digits..].starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    let text = &content[marker_length..];
    if !text.is_empty() && !text.starts_with(' ') {
        return None;
    }
    let marker = match &content[..marker_length] {
        "-" => Cow::Borrowed("- "),
        "*" => Cow::Borrowed("* "),
        "+" => Cow::Borrowed("+ "),
        number => Cow::Owned(format!("{number} ")),
    };
    Some((marker, text.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(body: &str, width: u16) -> BodyLayout {
        let mut layout = BodyLayout::new(width);
        layout.extend_to_rows(body, usize::MAX);
        assert!(layout.is_complete());
        layout
    }

    fn rows(layout: &BodyLayout) -> Vec<String> {
        layout
            .lines()
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn soft_breaks_join_into_wrapped_paragraphs_and_hanging_list_items() {
        let body = "## fixes\n\n- on the reflected river, the leaves\n  are shown. this must\n  be fixed.\n  - nested item\ncontinues lazily\n\nplain one\nplain two  \nhard break\n";
        let mut layout = complete(body, 24);
        assert_eq!(
            rows(&layout),
            [
                "## fixes",
                "",
                "- on the reflected",
                "  river, the leaves are",
                "  shown. this must be",
                "  fixed.",
                "  - nested item",
                "    continues lazily",
                "",
                "plain one plain two",
                "hard break",
            ]
        );
        assert_eq!(layout.lines()[0].spans[1].style.fg, Some(COLOR_EMPHASIS));
        assert_eq!(layout.lines()[2].spans[1].style.fg, Some(COLOR_EMPHASIS));
        assert_eq!(layout.lines()[2].spans[2].style.fg, None);
        for (source_line, row) in [(0, 0), (2, 2), (4, 2), (5, 6), (6, 6), (9, 9), (10, 9)] {
            assert_eq!(
                layout.row_of_source_line(body, source_line),
                row,
                "{source_line}"
            );
        }
    }

    #[test]
    fn fences_tables_quotes_and_rules_keep_their_rows() {
        let body = "```rust\nlet  spaced = 1;\n```\n| a | b |\n|---|---|\n> quoted\n> again\n***\n1. ordered\n12) other";
        let layout = complete(body, 40);
        assert_eq!(
            rows(&layout),
            [
                "```rust",
                "let  spaced = 1;",
                "```",
                "| a | b |",
                "|---|---|",
                "> quoted",
                "> again",
                &"─".repeat(40),
                "1. ordered",
                "12) other",
            ]
        );
    }

    #[test]
    fn narrow_panes_split_long_words_and_drop_deep_indents() {
        let layout = complete("        - 界界界界界 abcdefghijklmnop", 8);
        let rows = rows(&layout);
        assert!(rows.iter().all(|row| row.width() <= 8), "{rows:?}");
        assert_eq!(
            rows.concat().replace(' ', ""),
            "-界界界界界abcdefghijklmnop"
        );
        assert_eq!(complete("", 1).lines().len(), 0);
        assert_eq!(complete("\n\n\ntext", 1).lines().len(), 4);
    }

    #[test]
    fn wrapping_preserves_unicode_words_and_continues_split_words() {
        assert_eq!(wrap("\u{301} b".into(), 20, 20), ["\u{301} b"]);
        assert_eq!(wrap("a 👩‍💻 b".into(), 4, 4), ["a 👩‍💻", "b"]);
        assert_eq!(wrap("abc 👩‍💻x".into(), 4, 4), ["abc", "👩‍💻", "x"]);
        assert_eq!(
            wrap("  abcdefghi   end ".into(), 2, 3),
            ["ab", "cde", "fgh", "i", "end"]
        );
    }

    #[test]
    fn a_long_paragraph_and_verbatim_line_materialize_only_requested_rows() {
        for (body, source_line, row) in [
            ("saved paragraph words\n".repeat(10_000), 5000, 0),
            (
                format!(
                    "{}- following item\n",
                    "saved paragraph words\n".repeat(10_000)
                ),
                5000,
                0,
            ),
            (
                format!("```\n{}\n```", "saved verbatim words ".repeat(10_000)),
                1,
                1,
            ),
        ] {
            let mut layout = BodyLayout::new(40);
            layout.extend_to_rows(&body, 3);
            assert_eq!(layout.lines().len(), 3);
            assert!(!layout.is_complete());
            assert_eq!(layout.row_of_source_line(&body, source_line), row);
            assert_eq!(layout.lines().len(), 3);
            let first = rows(&layout);
            layout.extend_to_rows(&body, 6);
            assert_eq!(layout.lines().len(), 6);
            assert_eq!(&rows(&layout)[..3], first);
            layout.extend_to_rows(&body, usize::MAX);
            assert!(layout.is_complete());
            assert_eq!(rows(&layout), rows(&complete(&body, 40)));
            if body.ends_with("- following item\n") {
                assert_eq!(
                    rows(&layout).last().map(String::as_str),
                    Some("- following item")
                );
                assert_eq!(
                    layout.row_of_source_line(&body, 10_000),
                    layout.lines().len() - 1
                );
            }
        }
    }

    #[test]
    fn rows_are_laid_out_only_as_far_as_requested() {
        let body = "first paragraph\r\njoined\n\n- item\n\n".repeat(1000);
        let mut layout = BodyLayout::new(40);
        layout.extend_to_rows(&body, 3);
        assert_eq!(rows(&layout)[..3], ["first paragraph joined", "", "- item"]);
        assert!(layout.lines().len() < 10 && !layout.is_complete());
        assert_eq!(layout.row_of_source_line(&body, 10), 8);
        assert!(layout.lines().len() < 12);
        layout.extend_to_rows(&body, usize::MAX);
        assert!(layout.is_complete());
        assert_eq!(layout.lines().len(), 4000);
    }
}
