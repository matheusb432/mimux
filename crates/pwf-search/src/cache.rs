use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak},
};

use pwf_text_query::{EmptyTextQueryError, TextMatch, TextQuery};

use super::{Candidate, Evaluation, SearchDocument, SearchField, SearchResults, evaluate, rank};

const BYTES_MAX: usize = 8 * 1024 * 1024;
const QUERIES_MAX: usize = 32;

/// Retains per-document evaluations for recent queries within an 8 MiB accounted budget.
///
/// Documents are immutable revisions. Replacing an `Arc` invalidates only that document;
/// request filters and limits are applied again on every search. Weak references release text
/// when its owner evicts or replaces a document.
pub struct SearchCache {
    queries: VecDeque<CachedQuery>,
    bytes_max: usize,
}

impl Default for SearchCache {
    fn default() -> Self {
        Self {
            queries: VecDeque::new(),
            bytes_max: BYTES_MAX,
        }
    }
}

struct CachedQuery {
    text: String,
    field: SearchField,
    evaluations: HashMap<String, CachedEvaluation>,
    bytes: usize,
}

struct CachedEvaluation {
    document: Weak<SearchDocument>,
    evaluation: Evaluation,
}

impl SearchCache {
    /// Searches current document revisions, reusing evaluations of unchanged text.
    ///
    /// # Errors
    /// Returns an error when the query contains no words.
    pub fn search<'a, T: 'a>(
        &mut self,
        text: &str,
        field: SearchField,
        documents: impl IntoIterator<Item = (&'a Arc<SearchDocument>, T)>,
        limit: usize,
        include_unmatched: bool,
    ) -> Result<SearchResults<T>, EmptyTextQueryError> {
        let mut query = TextQuery::parse(text)?;
        let mut cached = self
            .queries
            .iter()
            .position(|query| query.text == text && query.field == field)
            .and_then(|index| self.queries.remove(index))
            .unwrap_or_else(|| CachedQuery {
                text: text.to_owned(),
                field,
                evaluations: HashMap::new(),
                bytes: 0,
            });
        cached
            .evaluations
            .retain(|_, entry| entry.document.strong_count() > 0);
        let candidates = documents.into_iter().map(|(document, value)| {
            let existing = cached
                .evaluations
                .get(&document.id)
                .filter(|entry| std::ptr::eq(entry.document.as_ptr(), Arc::as_ptr(document)))
                .map(|entry| entry.evaluation.clone());
            let evaluation = existing.unwrap_or_else(|| {
                let evaluation = evaluate(&mut query, document, field);
                cached.evaluations.insert(
                    document.id.clone(),
                    CachedEvaluation {
                        document: Arc::downgrade(document),
                        evaluation: evaluation.clone(),
                    },
                );
                evaluation
            });
            Candidate {
                document,
                value,
                evaluation,
            }
        });
        let results = rank(candidates, limit, include_unmatched);
        cached.bytes = size_of::<CachedQuery>()
            + cached.text.capacity()
            + (cached.evaluations.capacity() + 1).next_power_of_two()
                * (size_of::<(String, CachedEvaluation)>() + 1)
            + cached
                .evaluations
                .iter()
                .map(|(id, entry)| {
                    // A weak reference can retain the Arc allocation after its text is dropped.
                    id.capacity()
                        + size_of::<SearchDocument>()
                        + 2 * size_of::<usize>()
                        + entry
                            .evaluation
                            .found
                            .as_ref()
                            .map_or(0, TextMatch::allocated_bytes)
                })
                .sum::<usize>();
        if cached.bytes <= self.bytes_max {
            while self.queries.len() >= QUERIES_MAX
                || self
                    .queries
                    .iter()
                    .map(|entry| entry.bytes)
                    .sum::<usize>()
                    .saturating_add(cached.bytes)
                    > self.bytes_max
            {
                self.queries.pop_front();
            }
            self.queries.push_back(cached);
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(
        cache: &mut SearchCache,
        documents: &[Arc<SearchDocument>],
        text: &str,
        field: SearchField,
        limit: usize,
    ) {
        let expected = super::super::search(
            text,
            field,
            documents
                .iter()
                .enumerate()
                .map(|(index, document)| (document.as_ref(), index)),
            limit,
            false,
        )
        .unwrap();
        let actual = cache
            .search(
                text,
                field,
                documents
                    .iter()
                    .enumerate()
                    .map(|(index, document)| (document, index)),
                limit,
                false,
            )
            .unwrap();
        assert_eq!(actual.matches, expected.matches);
        let values = |results: SearchResults<usize>| {
            results
                .candidates
                .into_iter()
                .map(|found| {
                    (
                        found.value,
                        found.indices,
                        found.matched,
                        found.heading_matched,
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(values(actual), values(expected));
    }

    #[test]
    fn cached_evaluations_follow_revisions_membership_fields_and_limits() {
        let mut cache = SearchCache::default();
        let mut documents = vec![
            Arc::new(SearchDocument::new("FOO-0001", "Session", "café", None)),
            Arc::new(SearchDocument::new("FOO-0002", "Other", "session", None)),
            Arc::new(SearchDocument::new("FOO-0003", "Sessoin", "other", None)),
        ];
        for query in ["session", "sesion", "cafe", "absent"] {
            for (field, limit) in [
                (SearchField::All, 1),
                (SearchField::All, 5),
                (SearchField::Title, 1),
                (SearchField::Title, 5),
                (SearchField::Body, 1),
                (SearchField::Body, 5),
                (SearchField::All, 1),
            ] {
                compare(&mut cache, &documents, query, field, limit);
            }
        }
        let previous = Arc::downgrade(&documents[0]);
        documents[0] = Arc::new(SearchDocument::new(
            "FOO-0001",
            "Rewritten",
            "no match",
            None,
        ));
        assert!(
            previous.upgrade().is_none(),
            "evaluation caches must release old text"
        );
        compare(&mut cache, &documents, "session", SearchField::All, 1);
        documents.remove(1);
        documents.push(Arc::new(SearchDocument::new(
            "FOO-0004", "Session", "new", None,
        )));
        compare(&mut cache, &documents, "session", SearchField::All, 5);
        compare(&mut cache, &documents[1..], "session", SearchField::All, 5);
    }

    #[test]
    fn eviction_and_oversized_evaluations_preserve_results() {
        let documents = [Arc::new(SearchDocument::new(
            "FOO-0001", "session", "body", None,
        ))];
        let mut cache = SearchCache::default();
        for index in 0..=QUERIES_MAX {
            compare(
                &mut cache,
                &documents,
                &format!("session {index}"),
                SearchField::All,
                5,
            );
        }
        assert_eq!(cache.queries.len(), QUERIES_MAX);
        compare(&mut cache, &documents, "session 0", SearchField::All, 5);
        cache.bytes_max = 1;
        cache.queries.clear();
        compare(&mut cache, &documents, "session", SearchField::All, 5);
        assert!(cache.queries.is_empty());
    }
}
