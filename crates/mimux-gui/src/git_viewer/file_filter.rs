//! The Files sidebar's filters the window applies itself: change kinds, unreviewed files, and the
//! files a text search matched, and the order the sidebar and the diff show files in. The git
//! module applies the extension filter before the files reach the window.

use std::collections::HashSet;

use gtl_models::settings::DiffFilesSort;
use gtl_wire::viewer::{ViewerDiffFileId, ViewerFileStatus, ViewerFileSummary};

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "independent filter switches")]
pub struct FileFilters {
    /// Shows only the files whose rows contain this text, once a search found them.
    pub text: String,
    pub added: bool,
    pub removed: bool,
    /// Modified and renamed files.
    pub modified: bool,
    pub unreviewed_only: bool,
}

impl Default for FileFilters {
    fn default() -> Self {
        Self {
            text: String::new(),
            added: true,
            removed: true,
            modified: true,
            unreviewed_only: false,
        }
    }
}

impl FileFilters {
    #[must_use]
    pub fn is_active(&self) -> bool {
        *self != Self::default()
    }

    fn shows(&self, file: &ViewerFileSummary) -> bool {
        let kind = match file.status {
            ViewerFileStatus::Added => self.added,
            ViewerFileStatus::Deleted => self.removed,
            ViewerFileStatus::Modified | ViewerFileStatus::Renamed => self.modified,
        };
        let reviewed = file.review.as_ref().is_some_and(|review| review.reviewed);
        kind && !(self.unreviewed_only && reviewed)
    }

    /// The files to show, in `sort` order: the module's order by path, or the most changed lines
    /// first. `matched` lists the files the text search found, when it ran.
    #[must_use]
    pub fn apply(
        &self,
        files: &[ViewerFileSummary],
        matched: Option<&[ViewerDiffFileId]>,
        sort: DiffFilesSort,
    ) -> Vec<ViewerFileSummary> {
        let matched: Option<HashSet<&str>> = matched
            .filter(|_| !self.text.trim().is_empty())
            .map(|matched| matched.iter().map(ViewerDiffFileId::as_str).collect());
        let mut shown: Vec<ViewerFileSummary> = files
            .iter()
            .filter(|file| self.shows(file))
            .filter(|file| {
                matched
                    .as_ref()
                    .is_none_or(|matched| matched.contains(file.id.as_str()))
            })
            .cloned()
            .collect();
        if sort == DiffFilesSort::Changes {
            shown.sort_by_key(|file| std::cmp::Reverse(file.added.value() + file.removed.value()));
        }
        shown
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        diffs::{DiffFileReviewReference, DiffLineCount, DiffReviewContentId, DiffReviewScope},
        paths::RepositoryRelativePath,
    };

    use super::*;

    fn file(index: usize, status: ViewerFileStatus, changed: u64) -> ViewerFileSummary {
        ViewerFileSummary {
            review: None,
            review_comments: Vec::new(),
            source_id: None,
            id: ViewerDiffFileId::for_index(index),
            path: RepositoryRelativePath::try_new(format!("f{index}.rs").into()).unwrap(),
            absolute_path: None,
            anchor_id: format!("file-{index}"),
            added: DiffLineCount::new(changed),
            removed: DiffLineCount::new(0),
            status,
            can_open_in_editor: false,
            initially_expanded: true,
            row_count: 1,
        }
    }

    fn ids(files: &[ViewerFileSummary]) -> Vec<&str> {
        files.iter().map(|file| file.id.as_str()).collect()
    }

    #[test]
    fn kinds_and_sort_choose_and_order_the_files() {
        let files = [
            file(0, ViewerFileStatus::Added, 1),
            file(1, ViewerFileStatus::Deleted, 5),
            file(2, ViewerFileStatus::Renamed, 3),
        ];
        let filters = FileFilters {
            removed: false,
            ..FileFilters::default()
        };

        assert!(filters.is_active());
        assert_eq!(
            ids(&filters.apply(&files, None, DiffFilesSort::Path)),
            ["file-0", "file-2"]
        );
        assert_eq!(
            ids(&FileFilters::default().apply(&files, None, DiffFilesSort::Changes)),
            ["file-1", "file-2", "file-0"]
        );
    }

    #[test]
    fn a_text_search_keeps_the_files_it_matched() {
        let files = [
            file(0, ViewerFileStatus::Added, 1),
            file(1, ViewerFileStatus::Added, 1),
        ];
        let filters = FileFilters {
            text: "needle".to_owned(),
            ..FileFilters::default()
        };
        let matched = [ViewerDiffFileId::for_index(1)];

        assert_eq!(
            ids(&filters.apply(&files, Some(&matched), DiffFilesSort::Path)),
            ["file-1"]
        );
        assert_eq!(
            ids(&filters.apply(&files, None, DiffFilesSort::Path)).len(),
            2,
            "before the search answers"
        );
    }

    #[test]
    fn unreviewed_only_hides_reviewed_files() {
        let mut reviewed = file(0, ViewerFileStatus::Modified, 1);
        let reference = DiffFileReviewReference {
            scope: DiffReviewScope::Text,
            path: reviewed.path.clone(),
            content_id: DiffReviewContentId::from_digest([0; 32]),
        };
        reviewed.review = Some(gtl_wire::diff_review::DiffFileReview {
            reference,
            reviewed: true,
        });
        let files = [reviewed, file(1, ViewerFileStatus::Modified, 1)];
        let filters = FileFilters {
            unreviewed_only: true,
            ..FileFilters::default()
        };

        assert_eq!(
            ids(&filters.apply(&files, None, DiffFilesSort::Path)),
            ["file-1"]
        );
    }
}
