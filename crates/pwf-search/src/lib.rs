//! Pure task text matching and bounded ranking shared by server-side search operations.

use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
};

use pwf_text_query::{PreparedText, TextMatch, TextQuery};

mod cache;
pub use cache::SearchCache;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    All,
    Title,
    Body,
}

const ID_SECTION: usize = 0;
const TITLE_SECTION: usize = 1;
const BODY_SECTION: usize = 2;

/// Search text and ordering keys prepared once per task revision.
#[derive(Debug)]
pub struct SearchDocument {
    id: String,
    created_at: Option<String>,
    /// ID, title, and body sections joined by newlines.
    text: PreparedText,
}

impl SearchDocument {
    #[must_use]
    pub fn new(id: &str, title: &str, body: &str, created_at: Option<String>) -> Self {
        let title = if title.trim().is_empty() { id } else { title };
        Self {
            id: id.to_owned(),
            created_at,
            text: PreparedText::from_sections(&[id, title, body]),
        }
    }

    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        self.id.capacity()
            + self.created_at.as_ref().map_or(0, String::capacity)
            + self.text.allocated_bytes()
    }
}

#[derive(Debug)]
pub struct Found<T> {
    pub value: T,
    pub indices: Vec<u32>,
    pub matched: bool,
    /// Every query word matched within the document's ID and title.
    pub heading_matched: bool,
}

#[derive(Debug)]
pub struct SearchResults<T> {
    pub candidates: Vec<Found<T>>,
    pub matches: usize,
}

struct Candidate<'a, T> {
    document: &'a SearchDocument,
    value: T,
    evaluation: Evaluation,
}

#[derive(Clone)]
struct Evaluation {
    found: Option<TextMatch>,
    title_match: bool,
}

impl<T> PartialEq for Candidate<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl<T> Eq for Candidate<'_, T> {}
impl<T> PartialOrd for Candidate<'_, T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<T> Ord for Candidate<'_, T> {
    fn cmp(&self, other: &Self) -> Ordering {
        local_order(self).cmp(&local_order(other))
    }
}

/// Keeps the best candidates while counting every lexical match.
///
/// Unmatched candidates may be retained for an optional semantic ranker.
///
/// # Errors
/// Returns an error when the query contains no words.
pub fn search<'a, T>(
    text: &str,
    field: SearchField,
    documents: impl IntoIterator<Item = (&'a SearchDocument, T)>,
    limit: usize,
    include_unmatched: bool,
) -> Result<SearchResults<T>, pwf_text_query::EmptyTextQueryError> {
    let mut query = TextQuery::parse(text)?;
    Ok(rank(
        documents.into_iter().map(|(document, value)| Candidate {
            document,
            value,
            evaluation: evaluate(&mut query, document, field),
        }),
        limit,
        include_unmatched,
    ))
}

fn evaluate(query: &mut TextQuery, document: &SearchDocument, field: SearchField) -> Evaluation {
    let text = &document.text;
    let found = match field {
        SearchField::All => query.find_prepared(text),
        SearchField::Title => query.find_prepared_section(text, TITLE_SECTION),
        SearchField::Body => query.find_prepared_section(text, BODY_SECTION),
    };
    let title_match = found.is_some()
        && match field {
            SearchField::All => query.matches_prepared_sections(text, ID_SECTION..BODY_SECTION),
            SearchField::Title => true,
            SearchField::Body => false,
        };
    Evaluation { found, title_match }
}

fn rank<'a, T: 'a>(
    candidates: impl IntoIterator<Item = Candidate<'a, T>>,
    limit: usize,
    include_unmatched: bool,
) -> SearchResults<T> {
    let mut best = BinaryHeap::new();
    let mut matches = 0;
    for candidate in candidates {
        matches += usize::from(candidate.evaluation.found.is_some());
        if candidate.evaluation.found.is_none() && !include_unmatched {
            continue;
        }
        if best.len() < limit {
            best.push(candidate);
        } else if let Some(mut worst) = best.peek_mut()
            && candidate < *worst
        {
            *worst = candidate;
        }
    }
    SearchResults {
        candidates: best
            .into_sorted_vec()
            .into_iter()
            .map(|candidate| Found {
                value: candidate.value,
                matched: candidate.evaluation.found.is_some(),
                heading_matched: candidate.evaluation.title_match,
                indices: candidate
                    .evaluation
                    .found
                    .map_or_default(|found| found.indices().to_vec()),
            })
            .collect(),
        matches,
    }
}

fn local_order<'a, T>(candidate: &'a Candidate<'_, T>) -> impl Ord + 'a {
    (
        candidate.evaluation.found.is_none(),
        candidate.evaluation.found.as_ref().map(TextMatch::typos),
        !candidate.evaluation.title_match,
        Reverse(candidate.evaluation.found.as_ref().map(TextMatch::score)),
        Reverse(candidate.document.created_at.as_deref()),
        Reverse(candidate.document.id.as_str()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_title_matches_precede_bodies_and_typos_with_newest_ties_first() {
        let documents: Vec<_> = [
            ("PWF-0001", "body", "session", "2026-03-01T00:00:00Z"),
            ("PWF-0002", "session", "", "2026-01-01T00:00:00Z"),
            ("PWF-0003", "session", "", "2026-02-01T00:00:00Z"),
            ("PWF-0004", "sessoin", "", "2026-04-01T00:00:00Z"),
        ]
        .into_iter()
        .map(|(id, title, body, created)| {
            SearchDocument::new(id, title, body, Some(created.to_string()))
        })
        .collect();
        let result = search(
            "session",
            SearchField::All,
            documents
                .iter()
                .map(|document| (document, document.id.as_str())),
            10,
            false,
        )
        .unwrap();
        assert_eq!(
            result
                .candidates
                .iter()
                .map(|candidate| (candidate.value, candidate.heading_matched))
                .collect::<Vec<_>>(),
            [
                ("PWF-0003", true),
                ("PWF-0002", true),
                ("PWF-0001", false),
                ("PWF-0004", true)
            ]
        );
    }

    #[test]
    fn ranking_retains_late_winners_and_counts_matches_beyond_the_limit() {
        let documents: Vec<_> = [
            ("PWF-0001", "body match", "session"),
            ("PWF-0002", "session", ""),
            ("PWF-0003", "unrelated", ""),
            ("PWF-0004", "session", ""),
            ("PWF-0005", "session", ""),
            ("PWF-0006", "sessoin", ""),
        ]
        .into_iter()
        .map(|(id, title, body)| SearchDocument::new(id, title, body, None))
        .collect();
        for limit in [0, 1, 2, 10] {
            let result = search(
                "session",
                SearchField::All,
                documents
                    .iter()
                    .map(|document| (document, document.id.as_str())),
                limit,
                true,
            )
            .unwrap();
            assert_eq!(result.matches, 5);
            let expected = [
                "PWF-0005", "PWF-0004", "PWF-0002", "PWF-0001", "PWF-0006", "PWF-0003",
            ];
            assert_eq!(
                result
                    .candidates
                    .iter()
                    .map(|found| found.value)
                    .collect::<Vec<_>>(),
                expected[..limit.min(expected.len())]
            );
        }
    }
}
