//! Shared preview text, logical lines, and syntax tokens.

use std::{ops::Range, sync::OnceLock};

use mimux_models::file_preview::syntax_tokens::SyntaxTokens;

/// Shared preview text and syntax tokens validated against its UTF-8 bytes.
#[derive(Debug)]
pub(crate) struct SourceDocument {
    text: String,
    tokens: SyntaxTokens,
    line_count: OnceLock<usize>,
}

impl SourceDocument {
    /// `tokens` must have been decoded against the bytes of `text`.
    pub(super) fn new(text: String, tokens: SyntaxTokens) -> Self {
        Self {
            text,
            tokens,
            line_count: OnceLock::new(),
        }
    }

    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    /// Counts only when a source preview needs lines, then reuses the cached count.
    pub(crate) fn line_count(&self) -> usize {
        *self.line_count.get_or_init(|| {
            self.text.bytes().filter(|byte| *byte == b'\n').count()
                + usize::from(!self.text.ends_with('\n'))
        })
    }

    /// Yields logical lines without terminators, including one line for empty text.
    pub(crate) fn line_byte_ranges(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let text = self.text.as_str();
        let mut start = 0;
        text.split_inclusive('\n')
            .chain(text.is_empty().then_some(""))
            .map(move |line| {
                let content = line.strip_suffix('\n').unwrap_or(line);
                let content = content.strip_suffix('\r').unwrap_or(content);
                let range = start..start + content.len();
                start += line.len();
                range
            })
    }

    /// Returns text on character boundaries produced by this document.
    pub(crate) fn text(&self, byte_range: Range<usize>) -> &str {
        &self.text[byte_range]
    }

    pub(crate) const fn tokens(&self) -> &SyntaxTokens {
        &self.tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<&str> {
        let document = SourceDocument::new(text.to_owned(), SyntaxTokens::default());
        let lines = document
            .line_byte_ranges()
            .map(|range| &text[range])
            .collect::<Vec<_>>();
        assert_eq!(document.line_count(), lines.len());
        lines
    }

    #[test]
    fn lines_drop_terminators_and_a_final_newline() {
        assert_eq!(lines("one\r\ntwo\n\nfour\n"), ["one", "two", "", "four"]);
        assert_eq!(lines("no newline"), ["no newline"]);
        assert_eq!(lines("café\r\n界\r"), ["café", "界"]);
        assert_eq!(lines("one\r\r\n"), ["one\r"]);
    }

    #[test]
    fn empty_text_is_one_empty_line() {
        assert_eq!(lines(""), [""]);
        assert_eq!(lines("\n"), [""]);
        assert_eq!(lines("\n\n"), ["", ""]);
    }
}
