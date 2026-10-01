//! Syntax token ranges decoded from file preview responses.

use std::ops::Range;

use mimux_wire::pb;

/// A semantic class that selects a theme color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyntaxTokenClass {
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

impl SyntaxTokenClass {
    pub(crate) const fn css_class(self) -> &'static str {
        match self {
            Self::Keyword => "syntax-keyword",
            Self::String => "syntax-string",
            Self::Comment => "syntax-comment",
            Self::Type => "syntax-type",
            Self::Function => "syntax-function",
            Self::Number => "syntax-number",
            Self::Constant => "syntax-constant",
            Self::Operator => "syntax-operator",
            Self::Tag => "syntax-tag",
            Self::Variable => "syntax-variable",
        }
    }

    fn from_wire(value: i32) -> Option<Self> {
        Some(match pb::SyntaxTokenClass::try_from(value).ok()? {
            pb::SyntaxTokenClass::Unspecified => return None,
            pb::SyntaxTokenClass::Keyword => Self::Keyword,
            pb::SyntaxTokenClass::String => Self::String,
            pb::SyntaxTokenClass::Comment => Self::Comment,
            pb::SyntaxTokenClass::Type => Self::Type,
            pb::SyntaxTokenClass::Function => Self::Function,
            pb::SyntaxTokenClass::Number => Self::Number,
            pb::SyntaxTokenClass::Constant => Self::Constant,
            pb::SyntaxTokenClass::Operator => Self::Operator,
            pb::SyntaxTokenClass::Tag => Self::Tag,
            pb::SyntaxTokenClass::Variable => Self::Variable,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntaxToken {
    byte_range: Range<usize>,
    class: SyntaxTokenClass,
}

/// Ordered, disjoint, non-empty token ranges on the character boundaries of
/// the UTF-8 text they were decoded against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SyntaxTokens(Vec<SyntaxToken>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum InvalidSyntaxHighlight {
    #[error("syntax tokens describe data that is not UTF-8")]
    NotUtf8,
    #[error("syntax token lists have different lengths")]
    MismatchedLengths,
    #[error("syntax token {index} has an unknown class")]
    UnknownClass { index: usize },
    #[error("syntax token {index} is empty, overlaps, or ends past the data")]
    OutOfBounds { index: usize },
    #[error("syntax token {index} splits a UTF-8 character")]
    SplitsCharacter { index: usize },
}

impl SyntaxTokens {
    pub(crate) fn decode(
        highlight: &pb::SyntaxHighlight,
        data: &[u8],
    ) -> Result<Self, InvalidSyntaxHighlight> {
        let text = std::str::from_utf8(data).map_err(|_| InvalidSyntaxHighlight::NotUtf8)?;
        let count = highlight.token_classes.len();
        if highlight.token_byte_gaps.len() != count || highlight.token_byte_lengths.len() != count {
            return Err(InvalidSyntaxHighlight::MismatchedLengths);
        }

        let mut tokens = Vec::with_capacity(count);
        let mut previous_end = 0usize;
        for index in 0..count {
            let class = SyntaxTokenClass::from_wire(highlight.token_classes[index])
                .ok_or(InvalidSyntaxHighlight::UnknownClass { index })?;
            let out_of_bounds = InvalidSyntaxHighlight::OutOfBounds { index };
            let start = usize::try_from(highlight.token_byte_gaps[index])
                .ok()
                .and_then(|gap| previous_end.checked_add(gap))
                .ok_or(out_of_bounds)?;
            let end = usize::try_from(highlight.token_byte_lengths[index])
                .ok()
                .filter(|length| *length > 0)
                .and_then(|length| start.checked_add(length))
                .filter(|end| *end <= text.len())
                .ok_or(out_of_bounds)?;
            if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(InvalidSyntaxHighlight::SplitsCharacter { index });
            }
            tokens.push(SyntaxToken {
                byte_range: start..end,
                class,
            });
            previous_end = end;
        }
        Ok(Self(tokens))
    }

    /// Splits `byte_range` into consecutive non-empty pieces, each covered by
    /// one token's class or by none.
    pub(crate) fn segments(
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

    fn highlight(tokens: &[(u32, u32, pb::SyntaxTokenClass)]) -> pb::SyntaxHighlight {
        pb::SyntaxHighlight {
            token_byte_gaps: tokens.iter().map(|token| token.0).collect(),
            token_byte_lengths: tokens.iter().map(|token| token.1).collect(),
            token_classes: tokens.iter().map(|token| i32::from(token.2)).collect(),
        }
    }

    #[test]
    fn gaps_and_lengths_decode_to_absolute_ranges() {
        let tokens = SyntaxTokens::decode(
            &highlight(&[
                (0, 2, pb::SyntaxTokenClass::Keyword),
                (1, 4, pb::SyntaxTokenClass::Function),
            ]),
            b"fn main() {}",
        )
        .unwrap();

        assert_eq!(
            tokens.overlapping(0..12),
            [
                SyntaxToken {
                    byte_range: 0..2,
                    class: SyntaxTokenClass::Keyword,
                },
                SyntaxToken {
                    byte_range: 3..7,
                    class: SyntaxTokenClass::Function,
                },
            ]
        );
        assert_eq!(tokens.overlapping(2..3), []);
        assert_eq!(tokens.overlapping(6..20).len(), 1);
    }

    #[test]
    fn malformed_highlights_are_rejected() {
        let keyword = pb::SyntaxTokenClass::Keyword;
        for (highlight, data, expected) in [
            (
                pb::SyntaxHighlight {
                    token_byte_gaps: vec![0],
                    ..Default::default()
                },
                &b"fn"[..],
                InvalidSyntaxHighlight::MismatchedLengths,
            ),
            (
                highlight(&[(0, 2, pb::SyntaxTokenClass::Unspecified)]),
                b"fn",
                InvalidSyntaxHighlight::UnknownClass { index: 0 },
            ),
            (
                highlight(&[(0, 2, keyword), (0, 0, keyword)]),
                b"fn x",
                InvalidSyntaxHighlight::OutOfBounds { index: 1 },
            ),
            (
                highlight(&[(1, 2, keyword)]),
                b"fn",
                InvalidSyntaxHighlight::OutOfBounds { index: 0 },
            ),
            (
                highlight(&[(0, 1, keyword)]),
                "é".as_bytes(),
                InvalidSyntaxHighlight::SplitsCharacter { index: 0 },
            ),
            (
                highlight(&[(0, 1, keyword)]),
                &[b'f', 0xff],
                InvalidSyntaxHighlight::NotUtf8,
            ),
        ] {
            assert_eq!(SyntaxTokens::decode(&highlight, data), Err(expected));
        }
    }
}
