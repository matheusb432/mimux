//! Decodes `ReadFileResponse.syntax_highlight` into validated token ranges.

use mimux_models::file_preview::syntax_tokens::{
    SyntaxToken, SyntaxTokenClass, SyntaxTokens, SyntaxTokensError,
};
use thiserror::Error;

use crate::pb;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DecodeSyntaxHighlightError {
    #[error("syntax tokens describe data that is not UTF-8")]
    NotUtf8,
    #[error("syntax token lists have different lengths")]
    MismatchedLengths,
    #[error("syntax token {index} has an unknown class")]
    UnknownClass { index: usize },
    #[error(transparent)]
    Tokens(#[from] SyntaxTokensError),
}

/// Decodes `highlight`'s gaps and lengths into tokens over `data`, the file bytes it describes.
pub fn decode_syntax_highlight(
    highlight: &pb::SyntaxHighlight,
    data: &[u8],
) -> Result<SyntaxTokens, DecodeSyntaxHighlightError> {
    let text = std::str::from_utf8(data).map_err(|_| DecodeSyntaxHighlightError::NotUtf8)?;
    let count = highlight.token_classes.len();
    if highlight.token_byte_gaps.len() != count || highlight.token_byte_lengths.len() != count {
        return Err(DecodeSyntaxHighlightError::MismatchedLengths);
    }
    let mut tokens = Vec::with_capacity(count);
    let mut previous_end = 0usize;
    for index in 0..count {
        let class = decode_class(highlight.token_classes[index])
            .ok_or(DecodeSyntaxHighlightError::UnknownClass { index })?;
        let out_of_bounds = SyntaxTokensError::OutOfBounds { index };
        let start = usize::try_from(highlight.token_byte_gaps[index])
            .ok()
            .and_then(|gap| previous_end.checked_add(gap))
            .ok_or(out_of_bounds)?;
        let end = usize::try_from(highlight.token_byte_lengths[index])
            .ok()
            .and_then(|length| start.checked_add(length))
            .ok_or(out_of_bounds)?;
        tokens.push(SyntaxToken::new(start..end, class));
        previous_end = end;
    }
    Ok(SyntaxTokens::try_new(text, tokens)?)
}

fn decode_class(value: i32) -> Option<SyntaxTokenClass> {
    Some(match pb::SyntaxTokenClass::try_from(value).ok()? {
        pb::SyntaxTokenClass::Unspecified => return None,
        pb::SyntaxTokenClass::Keyword => SyntaxTokenClass::Keyword,
        pb::SyntaxTokenClass::String => SyntaxTokenClass::String,
        pb::SyntaxTokenClass::Comment => SyntaxTokenClass::Comment,
        pb::SyntaxTokenClass::Type => SyntaxTokenClass::Type,
        pb::SyntaxTokenClass::Function => SyntaxTokenClass::Function,
        pb::SyntaxTokenClass::Number => SyntaxTokenClass::Number,
        pb::SyntaxTokenClass::Constant => SyntaxTokenClass::Constant,
        pb::SyntaxTokenClass::Operator => SyntaxTokenClass::Operator,
        pb::SyntaxTokenClass::Tag => SyntaxTokenClass::Tag,
        pb::SyntaxTokenClass::Variable => SyntaxTokenClass::Variable,
    })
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
        let tokens = decode_syntax_highlight(
            &highlight(&[
                (0, 2, pb::SyntaxTokenClass::Keyword),
                (1, 4, pb::SyntaxTokenClass::Function),
            ]),
            b"fn main() {}",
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
                DecodeSyntaxHighlightError::MismatchedLengths,
            ),
            (
                highlight(&[(0, 2, pb::SyntaxTokenClass::Unspecified)]),
                b"fn",
                DecodeSyntaxHighlightError::UnknownClass { index: 0 },
            ),
            (
                highlight(&[(0, 2, keyword), (0, 0, keyword)]),
                b"fn x",
                SyntaxTokensError::OutOfBounds { index: 1 }.into(),
            ),
            (
                highlight(&[(1, 2, keyword)]),
                b"fn",
                SyntaxTokensError::OutOfBounds { index: 0 }.into(),
            ),
            (
                highlight(&[(u32::MAX, 2, keyword)]),
                b"fn",
                SyntaxTokensError::OutOfBounds { index: 0 }.into(),
            ),
            (
                highlight(&[(0, 1, keyword)]),
                "é".as_bytes(),
                SyntaxTokensError::SplitsCharacter { index: 0 }.into(),
            ),
            (
                highlight(&[(0, 1, keyword)]),
                &[b'f', 0xff],
                DecodeSyntaxHighlightError::NotUtf8,
            ),
        ] {
            assert_eq!(decode_syntax_highlight(&highlight, data), Err(expected));
        }
    }
}
