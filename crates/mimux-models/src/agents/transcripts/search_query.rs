use std::fmt::Write as _;

use thiserror::Error;

pub const TRANSCRIPT_SEARCH_QUERY_CHARS_MAX: usize = 512;
pub const TRANSCRIPT_SEARCH_TERMS_MAX: usize = 16;

/// One part of a search: a word matches words it starts, and a phrase matches its words in
/// order.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TranscriptSearchTerm {
    Word(String),
    Phrase(String),
}

/// Text to find in prompts and answers: every term must match.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptSearchQuery(Vec<TranscriptSearchTerm>);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum TranscriptSearchQueryError {
    #[error("the search names no word to find")]
    Empty,
    #[error("searches are at most {TRANSCRIPT_SEARCH_QUERY_CHARS_MAX} characters")]
    TooLong,
    #[error("searches have at most {TRANSCRIPT_SEARCH_TERMS_MAX} words and phrases")]
    TooManyTerms,
}

impl TranscriptSearchQuery {
    /// Reads bare words and "quoted phrases"; an unclosed quote runs to the end. Terms with no
    /// letter or digit are dropped, so operators and punctuation only ever match as text.
    pub fn parse(text: &str) -> Result<Self, TranscriptSearchQueryError> {
        if text.chars().count() > TRANSCRIPT_SEARCH_QUERY_CHARS_MAX {
            return Err(TranscriptSearchQueryError::TooLong);
        }
        let mut terms = Vec::new();
        for (index, part) in text.split('"').enumerate() {
            let quoted = index % 2 == 1;
            if quoted {
                terms.push(TranscriptSearchTerm::Phrase(
                    part.split_whitespace().collect::<Vec<_>>().join(" "),
                ));
            } else {
                terms.extend(
                    part.split_whitespace()
                        .map(|word| TranscriptSearchTerm::Word(word.to_owned())),
                );
            }
        }
        terms.retain(|term| term.text().chars().any(char::is_alphanumeric));
        match terms.len() {
            0 => Err(TranscriptSearchQueryError::Empty),
            count if count > TRANSCRIPT_SEARCH_TERMS_MAX => {
                Err(TranscriptSearchQueryError::TooManyTerms)
            }
            _ => Ok(Self(terms)),
        }
    }

    #[must_use]
    pub fn terms(&self) -> &[TranscriptSearchTerm] {
        &self.0
    }

    /// The query as an FTS5 `MATCH` expression: each term quoted as a string, so none of its
    /// characters act as FTS5 syntax, words as prefixes, joined by `AND`.
    #[must_use]
    pub fn to_fts5_match(&self) -> String {
        let mut expression = String::new();
        for (index, term) in self.0.iter().enumerate() {
            if index > 0 {
                expression.push_str(" AND ");
            }
            let _ = write!(expression, "\"{}\"", term.text());
            if matches!(term, TranscriptSearchTerm::Word(_)) {
                expression.push('*');
            }
        }
        expression
    }
}

impl TranscriptSearchTerm {
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Word(text) | Self::Phrase(text) => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fts5(text: &str) -> String {
        TranscriptSearchQuery::parse(text).unwrap().to_fts5_match()
    }

    #[test]
    fn words_become_prefix_terms_and_quoted_phrases_stay_phrases() {
        assert_eq!(fts5("retry budget"), r#""retry"* AND "budget"*"#);
        assert_eq!(
            fts5(r#"deploy "rolled  back" now"#),
            r#""deploy"* AND "rolled back" AND "now"*"#
        );
        assert_eq!(
            fts5(r#"open "unclosed phrase"#),
            r#""open"* AND "unclosed phrase""#
        );
        assert_eq!(fts5("ação"), r#""ação"*"#);
    }

    #[test]
    fn operators_and_special_characters_match_only_as_text() {
        assert_eq!(fts5("a OR b"), r#""a"* AND "OR"* AND "b"*"#);
        assert_eq!(
            fts5("NOT NEAR(x) col:val"),
            r#""NOT"* AND "NEAR(x)"* AND "col:val"*"#
        );
        assert_eq!(fts5("x* - ^ + y"), r#""x*"* AND "y"*"#);
    }

    #[test]
    fn empty_oversized_or_crowded_queries_are_refused() {
        for text in ["", "   ", r#""""#, "- * ( )"] {
            assert_eq!(
                TranscriptSearchQuery::parse(text),
                Err(TranscriptSearchQueryError::Empty),
                "{text:?}"
            );
        }
        assert_eq!(
            TranscriptSearchQuery::parse(&"a".repeat(TRANSCRIPT_SEARCH_QUERY_CHARS_MAX + 1)),
            Err(TranscriptSearchQueryError::TooLong)
        );
        let crowded = vec!["w"; TRANSCRIPT_SEARCH_TERMS_MAX + 1].join(" ");
        assert_eq!(
            TranscriptSearchQuery::parse(&crowded),
            Err(TranscriptSearchQueryError::TooManyTerms)
        );
    }
}
