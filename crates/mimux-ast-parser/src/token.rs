use std::ops::Range;

/// A semantic class assigned to a source token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxTokenClass {
    Keyword,
    String,
    Comment,
    Type,
    Function,
    Number,
    Constant,
    Operator,
    Tag,
    Variable,
}

/// A non-empty, half-open byte range of source text with one semantic class.
///
/// Highlighting emits tokens in source order without overlap, and both
/// offsets fall on UTF-8 character boundaries of the highlighted source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxToken {
    byte_start: usize,
    byte_end: usize,
    class: SyntaxTokenClass,
}

impl SyntaxToken {
    pub(crate) const fn new(byte_start: usize, byte_end: usize, class: SyntaxTokenClass) -> Self {
        Self {
            byte_start,
            byte_end,
            class,
        }
    }

    /// Returns the first byte covered by the token.
    #[must_use]
    pub const fn byte_start(&self) -> usize {
        self.byte_start
    }

    /// Returns the exclusive byte offset after the token.
    #[must_use]
    pub const fn byte_end(&self) -> usize {
        self.byte_end
    }

    /// Returns the source bytes covered by the token.
    #[must_use]
    pub const fn byte_range(&self) -> Range<usize> {
        self.byte_start..self.byte_end
    }

    /// Returns the token's semantic class.
    #[must_use]
    pub const fn class(&self) -> SyntaxTokenClass {
        self.class
    }
}
