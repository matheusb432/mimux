//! Line-indexed preview text and its syntax tokens.

use std::ops::Range;

use crate::views::files::{read_file::FileContent, syntax_tokens::SyntaxTokens};

/// Preview text split into logical lines. Syntax tokens, when present, were
/// validated against the same UTF-8 bytes as the text.
#[derive(Debug)]
pub(crate) struct SourceDocument {
    text: String,
    line_starts: Vec<usize>,
    tokens: SyntaxTokens,
}

impl SourceDocument {
    /// Returns `None` for content that should not preview as text.
    pub(crate) fn from_content(content: &FileContent) -> Option<Self> {
        let text = content.text_lossy()?;
        // Decoding rejects non-UTF-8 data, so lossy conversion kept every token offset.
        let tokens = content.syntax_tokens().cloned().unwrap_or_default();
        Some(Self::new(text, tokens))
    }

    /// `tokens` must have been decoded against the bytes of `text`.
    pub(in crate::views::files) fn new(text: String, tokens: SyntaxTokens) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(index, _)| index + 1));
        // A final newline ends the last line instead of starting an empty one.
        if text.ends_with('\n') {
            line_starts.pop();
        }
        Self {
            text,
            line_starts,
            tokens,
        }
    }

    pub(crate) fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Returns a line's bytes without its `\n` or `\r\n` terminator.
    ///
    /// # Panics
    ///
    /// Panics when `line` is not below [`Self::line_count`].
    pub(crate) fn line_byte_range(&self, line: usize) -> Range<usize> {
        let start = self.line_starts[line];
        let mut end = self
            .line_starts
            .get(line + 1)
            .map_or(self.text.len(), |next_start| next_start - 1);
        if self.text[start..end].ends_with('\n') {
            end -= 1;
        }
        if self.text[start..end].ends_with('\r') {
            end -= 1;
        }
        start..end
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
        (0..document.line_count())
            .map(|line| &text[document.line_byte_range(line)])
            .collect()
    }

    #[test]
    fn lines_drop_terminators_and_a_final_newline() {
        assert_eq!(lines("one\r\ntwo\n\nfour\n"), ["one", "two", "", "four"]);
        assert_eq!(lines("no newline"), ["no newline"]);
    }

    #[test]
    fn empty_text_is_one_empty_line() {
        assert_eq!(lines(""), [""]);
        assert_eq!(lines("\n"), [""]);
    }
}
