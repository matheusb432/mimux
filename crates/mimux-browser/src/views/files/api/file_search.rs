//! Pure file-search query classification, normalization, and ranking.

use mimux_models::{FileSearchMatch, FileSearchMatcher, FileSearchQuery, host_path};

use super::list_directory::FileEntry;

pub(in crate::views::files) fn is_absolute_query(query: &str) -> bool {
    host_path::is_absolute(query)
}

pub(in crate::views::files) fn normalized_absolute_submission(query: &str) -> Option<String> {
    let query = query.trim();
    host_path::is_absolute(query).then(|| query.to_string())
}

pub(in crate::views::files) struct RankedFileEntry {
    pub(in crate::views::files) index: usize,
    pub(in crate::views::files) matched: Option<FileSearchMatch>,
}

pub(in crate::views::files) fn ranked_entries(
    query: &str,
    entries: &[FileEntry],
) -> Vec<RankedFileEntry> {
    let Ok(query) = FileSearchQuery::try_new(query.to_owned()) else {
        return (0..entries.len())
            .map(|index| RankedFileEntry {
                index,
                matched: None,
            })
            .collect();
    };

    let matcher = FileSearchMatcher::default();
    let mut scored_entries = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            matcher
                .match_path(&query, &entry.name, &entry.name)
                .map(|matched| RankedFileEntry {
                    index,
                    matched: Some(matched),
                })
        })
        .collect::<Vec<_>>();
    scored_entries.sort_by(|left, right| match (&left.matched, &right.matched) {
        (Some(left_match), Some(right_match)) => right_match
            .kind()
            .precedence()
            .cmp(&left_match.kind().precedence())
            .then_with(|| right_match.score().cmp(&left_match.score()))
            .then_with(|| left.index.cmp(&right.index)),
        _ => left.index.cmp(&right.index),
    });
    scored_entries
}

pub(in crate::views::files) fn match_path(
    query: &str,
    name: &str,
    relative_path: &str,
) -> Option<FileSearchMatch> {
    let query = FileSearchQuery::try_new(query.to_owned()).ok()?;
    FileSearchMatcher::default().match_path(&query, name, relative_path)
}

pub(in crate::views::files) fn normalized_query(query: &str) -> Option<String> {
    FileSearchQuery::try_new(query.to_owned())
        .ok()
        .map(FileSearchQuery::into_inner)
}

#[cfg(test)]
mod tests {
    use super::{super::list_directory::FileEntryKind, *};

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

        assert_eq!(
            ranked_entries("", &entries)
                .into_iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![0, 1],
        );
    }

    #[test]
    fn fuzzy_query_is_case_insensitive_and_reports_match_offsets() {
        let entries = [
            entry("notes.md", FileEntryKind::File),
            entry("cache", FileEntryKind::Directory),
        ];

        let ranked = ranked_entries("NMD", &entries);

        assert_eq!(
            ranked.iter().map(|entry| entry.index).collect::<Vec<_>>(),
            vec![0]
        );
        assert_eq!(
            ranked[0].matched.as_ref().unwrap().name_indices(),
            &[0, 6, 7]
        );
    }

    #[test]
    fn equal_scores_preserve_server_order() {
        let entries = [
            entry("alpha", FileEntryKind::File),
            entry("alpha", FileEntryKind::Directory),
        ];

        assert_eq!(
            ranked_entries("a", &entries)
                .into_iter()
                .map(|entry| entry.index)
                .collect::<Vec<_>>(),
            vec![0, 1],
        );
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

    #[test]
    fn canonical_query_collapses_all_whitespace_runs() {
        assert_eq!(
            normalized_query("  my\t query   a "),
            Some("my query a".to_owned())
        );
    }
}
