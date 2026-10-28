//! Syntax token ranges over preview text.

use std::ops::Range;

use thiserror::Error;

/// A semantic class that selects a theme color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// One classified byte range of preview text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxToken {
    byte_range: Range<usize>,
    class: SyntaxTokenClass,
}

impl SyntaxToken {
    #[must_use]
    pub const fn new(byte_range: Range<usize>, class: SyntaxTokenClass) -> Self {
        Self { byte_range, class }
    }
}

/// Ordered, disjoint, non-empty token ranges on the character boundaries of the UTF-8 text they
/// were validated against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyntaxTokens(Vec<SyntaxToken>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SyntaxTokensError {
    #[error("syntax token {index} is empty, overlaps, or ends past the text")]
    OutOfBounds { index: usize },
    #[error("syntax token {index} splits a UTF-8 character")]
    SplitsCharacter { index: usize },
}

impl SyntaxTokens {
    pub fn try_new(text: &str, tokens: Vec<SyntaxToken>) -> Result<Self, SyntaxTokensError> {
        let mut previous_end = 0;
        for (index, token) in tokens.iter().enumerate() {
            let Range { start, end } = token.byte_range;
            if start < previous_end || start >= end || end > text.len() {
                return Err(SyntaxTokensError::OutOfBounds { index });
            }
            if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(SyntaxTokensError::SplitsCharacter { index });
            }
            previous_end = end;
        }
        Ok(Self(tokens))
    }

    /// Splits `byte_range` into consecutive non-empty pieces, each covered by one token's class or
    /// by none.
    pub fn segments(
        &self,
        byte_range: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, Option<SyntaxTokenClass>)> {
        let mut tokens = self.overlapping(byte_range.clone()).iter().peekable();
        let mut cursor = byte_range.start;
        std::iter::from_fn(move || {
            if cursor >= byte_range.end {
                return None;
            }
            let (end, class) = match tokens.peek() {
                Some(token) if token.byte_range.start > cursor => (token.byte_range.start, None),
                Some(token) => {
                    let class = token.class;
                    let end = token.byte_range.end.min(byte_range.end);
                    tokens.next();
                    (end, Some(class))
                }
                None => (byte_range.end, None),
            };
            let segment = cursor..end;
            cursor = end;
            Some((segment, class))
        })
    }

    /// Returns the tokens that intersect `byte_range`, in source order.
    fn overlapping(&self, byte_range: Range<usize>) -> &[SyntaxToken] {
        let first = self
            .0
            .partition_point(|token| token.byte_range.end <= byte_range.start);
        let last = self
            .0
            .partition_point(|token| token.byte_range.start < byte_range.end);
        &self.0[first..last.max(first)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(byte_range: Range<usize>, class: SyntaxTokenClass) -> SyntaxToken {
        SyntaxToken::new(byte_range, class)
    }

    #[test]
    fn tokens_must_be_ordered_disjoint_non_empty_and_within_the_text() {
        let keyword = SyntaxTokenClass::Keyword;
        for (text, tokens, expected) in [
            (
                "fn x",
                vec![token(0..2, keyword), token(1..3, keyword)],
                SyntaxTokensError::OutOfBounds { index: 1 },
            ),
            (
                "fn x",
                vec![token(0..2, keyword), token(2..2, keyword)],
                SyntaxTokensError::OutOfBounds { index: 1 },
            ),
            (
                "fn",
                vec![token(1..3, keyword)],
                SyntaxTokensError::OutOfBounds { index: 0 },
            ),
            (
                "é",
                vec![token(0..1, keyword)],
                SyntaxTokensError::SplitsCharacter { index: 0 },
            ),
        ] {
            assert_eq!(SyntaxTokens::try_new(text, tokens), Err(expected), "{text}");
        }
    }

    #[test]
    fn segments_cover_a_range_with_token_classes_and_plain_gaps() {
        let tokens = SyntaxTokens::try_new(
            "fn main() {}",
            vec![
                token(0..2, SyntaxTokenClass::Keyword),
                token(3..7, SyntaxTokenClass::Function),
            ],
        )
        .unwrap();

        assert_eq!(
            tokens.segments(0..12).collect::<Vec<_>>(),
            [
                (0..2, Some(SyntaxTokenClass::Keyword)),
                (2..3, None),
                (3..7, Some(SyntaxTokenClass::Function)),
                (7..12, None),
            ]
        );
        assert_eq!(
            tokens.segments(1..5).collect::<Vec<_>>(),
            [
                (1..2, Some(SyntaxTokenClass::Keyword)),
                (2..3, None),
                (3..5, Some(SyntaxTokenClass::Function)),
            ]
        );
        assert_eq!(tokens.segments(2..3).collect::<Vec<_>>(), [(2..3, None)]);
    }
}
