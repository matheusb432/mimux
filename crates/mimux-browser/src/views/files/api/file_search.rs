//! Pure file-search query classification, normalization, and ranking.

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};

use super::get_file_listing::FileEntry;

pub(in crate::views::files) fn is_absolute_query(query: &str) -> bool {
    query.starts_with('/')
}

pub(in crate::views::files) fn normalized_absolute_submission(query: &str) -> Option<String> {
    let query = query.trim();
    query.starts_with('/').then(|| query.to_string())
}

pub(in crate::views::files) fn ranked_entry_indices(
    query: &str,
    entries: &[FileEntry],
) -> Vec<usize> {
    if query.is_empty() {
        return (0..entries.len()).collect();
    }

    let fuzzy_matcher = SkimMatcherV2::default();
    let mut scored_entries: Vec<(usize, i64)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            fuzzy_matcher
                .fuzzy_match(&entry.name, query)
                .map(|score| (index, score))
        })
        .collect();
    scored_entries.sort_by(|(left_index, left_score), (right_index, right_score)| {
        right_score
            .cmp(left_score)
            .then_with(|| left_index.cmp(right_index))
    });
    scored_entries.into_iter().map(|(index, _)| index).collect()
}

#[cfg(test)]
mod tests {
    use super::{super::get_file_listing::FileEntryKind, *};

    fn entry(name: &str, kind: FileEntryKind) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            kind,
            size: None,
            modified: None,
        }
    }

    #[test]
    fn empty_query_preserves_server_order() {
        let entries = [
            entry("zeta.txt", FileEntryKind::File),
            entry("alpha", FileEntryKind::Directory),
        ];

        assert_eq!(ranked_entry_indices("", &entries), vec![0, 1]);
    }

    #[test]
    fn fuzzy_query_ranks_matches_and_excludes_non_matches() {
        let entries = [
            entry("notes.md", FileEntryKind::File),
            entry("cache", FileEntryKind::Directory),
        ];

        assert_eq!(ranked_entry_indices("nmd", &entries), vec![0]);
    }

    #[test]
    fn equal_scores_preserve_server_order() {
        let entries = [
            entry("alpha", FileEntryKind::File),
            entry("alpha", FileEntryKind::Directory),
        ];

        assert_eq!(ranked_entry_indices("a", &entries), vec![0, 1]);
    }

    #[test]
    fn live_absolute_query_requires_an_untrimmed_leading_slash() {
        assert!(is_absolute_query("/tmp/file"));
        assert!(is_absolute_query("/"));
        assert!(!is_absolute_query(" /tmp/file"));
        assert!(!is_absolute_query("tmp/file"));
        assert!(!is_absolute_query(""));
    }

    #[test]
    fn submission_trims_only_surrounding_whitespace() {
        assert_eq!(
            normalized_absolute_submission("  /tmp/my file  "),
            Some("/tmp/my file".to_string())
        );
        assert_eq!(normalized_absolute_submission(" / "), Some("/".to_string()));
        assert_eq!(normalized_absolute_submission(""), None);
        assert_eq!(normalized_absolute_submission("  "), None);
        assert_eq!(normalized_absolute_submission("tmp/file"), None);
    }
}
