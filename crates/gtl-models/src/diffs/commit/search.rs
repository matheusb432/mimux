use super::CommitId;

/// Commit search terms; every term must match a subject, a body, or a hexadecimal ID prefix.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommitQuery {
    terms: Vec<String>,
}

impl CommitQuery {
    #[must_use]
    pub fn new(query: &str) -> Self {
        Self {
            terms: query
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Ranks how closely a commit matches every term, higher first, or `None` when one misses.
    #[must_use]
    pub fn score(&self, id: &CommitId, subject: &str, body: &str) -> Option<u64> {
        let subject = subject.to_lowercase();
        let body = body.to_lowercase();
        let id = id.as_ref();
        self.terms.iter().try_fold(0, |score, term| {
            let hash = (term.len() >= 4
                && term.bytes().all(|character| character.is_ascii_hexdigit())
                && id.starts_with(term))
            .then_some(4000);
            let subject = fuzzy_score(&subject, term).map(|score| score + 1000);
            let body = fuzzy_score(&body, term);
            hash.into_iter()
                .chain(subject)
                .chain(body)
                .max()
                .map(|value| score + value)
        })
    }
}

fn fuzzy_score(text: &str, term: &str) -> Option<u64> {
    if let Some(position) = text.find(term) {
        return Some(2000_u64.saturating_sub(position as u64));
    }
    let mut characters = text.chars().enumerate();
    let mut first = None;
    let mut last = 0;
    for wanted in term.chars() {
        let (position, _) = characters.find(|(_, character)| *character == wanted)?;
        first.get_or_insert(position);
        last = position;
    }
    Some(500_u64.saturating_sub((last + first.unwrap_or_default()) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seed: char) -> CommitId {
        seed.to_string().repeat(40).parse().unwrap()
    }

    #[test]
    fn contiguous_subject_matches_outrank_scattered_body_matches() {
        let query = CommitQuery::new("FIX auth");
        let subject = query.score(&id('a'), "Fix authorization", "").unwrap();
        let body = query
            .score(&id('b'), "Finally index x", "authentication")
            .unwrap();
        assert!(subject > body);
        assert_eq!(query.score(&id('c'), "unrelated", ""), None);
        assert!(CommitQuery::new("").is_empty());
    }

    #[test]
    fn hexadecimal_terms_match_id_prefixes_of_four_or_more_characters() {
        for (term, matches) in [("bbbb", true), ("bbb", false), ("cccc", false)] {
            assert_eq!(
                CommitQuery::new(term)
                    .score(&id('b'), "Subject", "")
                    .is_some(),
                matches,
                "{term}"
            );
        }
    }

    #[test]
    fn unicode_subsequences_match_without_matching_reversed_letters() {
        assert!(fuzzy_score("ação rápida", "ãrá").is_some());
        assert!(fuzzy_score("fix", "xf").is_none());
    }
}
