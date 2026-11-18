use std::{fmt, num::NonZeroU32};

use nutype::nutype;
use serde::{Deserialize, Serialize};

pub const REVIEW_COMMENT_LINES_MAX: u32 = 500;
/// The most Unicode scalar values one review comment's text can hold.
pub const REVIEW_COMMENT_TEXT_CHARACTERS_MAX: usize = 10_000;
pub const REVIEW_COMMENT_EXCERPT_ROWS_MAX: usize = 2 * REVIEW_COMMENT_LINES_MAX as usize;
/// The most Unicode scalar values an excerpt keeps from one diff row.
pub const REVIEW_COMMENT_EXCERPT_ROW_CHARACTERS_MAX: usize = 500;

const EXCERPT_ROW_OMISSION_MARKER: char = '…';

/// Identifies one stored review comment; later comments have greater IDs.
#[nutype(
    validate(greater_or_equal = 1),
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        TryFrom,
        Into,
        Display,
        Serialize,
        Deserialize
    )
)]
pub struct ReviewCommentId(i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCommentSide {
    Old,
    New,
}

impl ReviewCommentSide {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }
}

impl fmt::Display for ReviewCommentSide {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One line, or an ascending run of at most [`REVIEW_COMMENT_LINES_MAX`] lines, on one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    try_from = "ReviewCommentLinesFields",
    into = "ReviewCommentLinesFields"
)]
pub struct ReviewCommentLines {
    first: NonZeroU32,
    last: NonZeroU32,
}

#[derive(Serialize, Deserialize)]
struct ReviewCommentLinesFields {
    first: u32,
    last: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReviewCommentLinesError {
    #[error("review comment lines start at line 1")]
    Zero,
    #[error("a review comment's last line precedes its first line")]
    Descending,
    #[error("a review comment covers at most {REVIEW_COMMENT_LINES_MAX} lines")]
    TooMany,
}

impl ReviewCommentLines {
    pub fn try_new(first: u32, last: u32) -> Result<Self, ReviewCommentLinesError> {
        let (Some(first), Some(last)) = (NonZeroU32::new(first), NonZeroU32::new(last)) else {
            return Err(ReviewCommentLinesError::Zero);
        };
        if last < first {
            return Err(ReviewCommentLinesError::Descending);
        }
        if last.get() - first.get() >= REVIEW_COMMENT_LINES_MAX {
            return Err(ReviewCommentLinesError::TooMany);
        }
        Ok(Self { first, last })
    }

    #[must_use]
    pub const fn first(self) -> NonZeroU32 {
        self.first
    }

    #[must_use]
    pub const fn last(self) -> NonZeroU32 {
        self.last
    }
}

impl TryFrom<ReviewCommentLinesFields> for ReviewCommentLines {
    type Error = ReviewCommentLinesError;

    fn try_from(fields: ReviewCommentLinesFields) -> Result<Self, Self::Error> {
        Self::try_new(fields.first, fields.last)
    }
}

impl From<ReviewCommentLines> for ReviewCommentLinesFields {
    fn from(lines: ReviewCommentLines) -> Self {
        Self {
            first: lines.first.get(),
            last: lines.last.get(),
        }
    }
}

/// Formats one line as `38` and a run as `40-41`.
impl fmt::Display for ReviewCommentLines {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.first == self.last {
            write!(formatter, "{}", self.first)
        } else {
            write!(formatter, "{}-{}", self.first, self.last)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReviewCommentAnchor {
    pub side: ReviewCommentSide,
    pub lines: ReviewCommentLines,
}

/// Plain text with a non-whitespace character, kept verbatim.
#[nutype(
    validate(with = validate_review_comment_text, error = ReviewCommentTextError),
    derive(
        Debug,
        Clone,
        PartialEq,
        Eq,
        AsRef,
        Deref,
        TryFrom,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct ReviewCommentText(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReviewCommentTextError {
    #[error("a review comment needs text")]
    Blank,
    #[error("a review comment holds at most {characters_max} characters")]
    TooLong { characters_max: usize },
}

fn validate_review_comment_text(text: &str) -> Result<(), ReviewCommentTextError> {
    if text.trim().is_empty() {
        return Err(ReviewCommentTextError::Blank);
    }
    if text
        .chars()
        .nth(REVIEW_COMMENT_TEXT_CHARACTERS_MAX)
        .is_some()
    {
        return Err(ReviewCommentTextError::TooLong {
            characters_max: REVIEW_COMMENT_TEXT_CHARACTERS_MAX,
        });
    }
    Ok(())
}

/// Raw unified diff rows, with their `+`, `-`, or space markers, that a comment covered when it
/// was written; long rows end with `…` and the run stops at [`REVIEW_COMMENT_EXCERPT_ROWS_MAX`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<String>", into = "Vec<String>")]
pub struct ReviewCommentExcerpt(Vec<String>);

impl ReviewCommentExcerpt {
    #[must_use]
    pub fn from_rows<Row: AsRef<str>>(rows: impl IntoIterator<Item = Row>) -> Self {
        Self(
            rows.into_iter()
                .flat_map(|row| {
                    row.as_ref()
                        .split('\n')
                        .map(bounded_excerpt_row)
                        .collect::<Vec<_>>()
                })
                .take(REVIEW_COMMENT_EXCERPT_ROWS_MAX)
                .collect(),
        )
    }

    #[must_use]
    pub fn rows(&self) -> &[String] {
        &self.0
    }
}

fn bounded_excerpt_row(row: &str) -> String {
    match row
        .char_indices()
        .nth(REVIEW_COMMENT_EXCERPT_ROW_CHARACTERS_MAX)
    {
        Some((end, _)) => {
            let mut bounded = row[..end].to_owned();
            bounded.push(EXCERPT_ROW_OMISSION_MARKER);
            bounded
        }
        None => row.to_owned(),
    }
}

impl From<Vec<String>> for ReviewCommentExcerpt {
    fn from(rows: Vec<String>) -> Self {
        Self::from_rows(rows)
    }
}

impl From<ReviewCommentExcerpt> for Vec<String> {
    fn from(excerpt: ReviewCommentExcerpt) -> Self {
        excerpt.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_reject_zero_descending_and_oversized_runs() {
        assert_eq!(
            ReviewCommentLines::try_new(0, 3),
            Err(ReviewCommentLinesError::Zero)
        );
        assert_eq!(
            ReviewCommentLines::try_new(5, 4),
            Err(ReviewCommentLinesError::Descending)
        );
        assert_eq!(
            ReviewCommentLines::try_new(1, REVIEW_COMMENT_LINES_MAX + 1),
            Err(ReviewCommentLinesError::TooMany)
        );
        let lines = ReviewCommentLines::try_new(1, REVIEW_COMMENT_LINES_MAX).unwrap();
        assert_eq!(lines.to_string(), format!("1-{REVIEW_COMMENT_LINES_MAX}"));
        assert_eq!(
            ReviewCommentLines::try_new(38, 38).unwrap().to_string(),
            "38"
        );
    }

    #[test]
    fn lines_decoding_restores_their_invariant() {
        assert!(serde_json::from_str::<ReviewCommentLines>(r#"{"first":9,"last":2}"#).is_err());
        let lines: ReviewCommentLines = serde_json::from_str(r#"{"first":2,"last":9}"#).unwrap();
        assert_eq!((lines.first().get(), lines.last().get()), (2, 9));
    }

    #[test]
    fn text_needs_a_visible_character_within_the_limit_and_stays_verbatim() {
        assert_eq!(
            ReviewCommentText::try_new(" \n\t".to_owned()),
            Err(ReviewCommentTextError::Blank)
        );
        assert_eq!(
            ReviewCommentText::try_new("é".repeat(REVIEW_COMMENT_TEXT_CHARACTERS_MAX + 1)),
            Err(ReviewCommentTextError::TooLong {
                characters_max: REVIEW_COMMENT_TEXT_CHARACTERS_MAX
            })
        );
        let text = ReviewCommentText::try_new("  keep `Eof`\n".to_owned()).unwrap();
        assert_eq!(text.as_str(), "  keep `Eof`\n");
        assert!(serde_json::from_str::<ReviewCommentText>(r#""  ""#).is_err());
    }

    #[test]
    fn excerpts_bound_rows_and_their_length_when_built_or_decoded() {
        let long = "+".to_owned() + &"x".repeat(REVIEW_COMMENT_EXCERPT_ROW_CHARACTERS_MAX);
        let excerpt = ReviewCommentExcerpt::from_rows([long.as_str(), "-a\n b"]);
        assert_eq!(excerpt.rows().len(), 3);
        assert!(excerpt.rows()[0].ends_with('…'));
        assert_eq!(
            excerpt.rows()[0].chars().count(),
            REVIEW_COMMENT_EXCERPT_ROW_CHARACTERS_MAX + 1
        );
        assert_eq!(&excerpt.rows()[1..], ["-a", " b"]);
        let many = vec![" row".to_owned(); REVIEW_COMMENT_EXCERPT_ROWS_MAX + 4];
        let decoded: ReviewCommentExcerpt =
            serde_json::from_value(serde_json::json!(many)).unwrap();
        assert_eq!(decoded.rows().len(), REVIEW_COMMENT_EXCERPT_ROWS_MAX);
    }
}
