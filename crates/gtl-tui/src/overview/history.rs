//! The commits panel's search over a section's complete branch history.

use std::collections::HashMap;

use gtl_models::diffs::CommitId;
use gtl_wire::{
    diff_target::DiffTarget,
    terminal_diff::overview::{ReadTerminalOverview, TerminalOverview},
    viewer::{ViewerCommitSummary, commit_search::ViewerCommitSearchResult},
};

use super::section::FileList;
use crate::document::{printable, sanitize_commit};

/// The ranked branch search results, sanitized once they arrive.
#[derive(Default)]
pub(crate) struct CommitHistory {
    result: Option<ViewerCommitSearchResult>,
}

impl CommitHistory {
    pub fn loading(&self) -> bool {
        self.result.is_none()
    }

    pub fn count(&self) -> u64 {
        self.result
            .as_ref()
            .map_or(0, |result| result.total_matches)
    }

    pub fn commits(&self) -> &[ViewerCommitSummary] {
        self.result.as_ref().map_or(&[], |result| &result.commits)
    }

    pub fn replace(&mut self, mut result: ViewerCommitSearchResult) {
        for commit in &mut result.commits {
            sanitize_commit(commit);
        }
        self.result = Some(result);
    }

    /// Replaces a result with its full message, which search results may abbreviate.
    fn set_details(&mut self, commit: ViewerCommitSummary) {
        if let Some(result) = &mut self.result
            && let Some(existing) = result.commits.iter_mut().find(|item| item.id == commit.id)
        {
            *existing = commit;
        }
    }
}

/// A history result's own files, read only once the result is highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HistoryFiles {
    Loaded(FileList),
    Failed(String),
}

pub(crate) struct OverviewHistory {
    /// The section whose branch the search covers.
    pub section: usize,
    pub search: CommitHistory,
    files: HashMap<CommitId, HistoryFiles>,
}

impl OverviewHistory {
    pub fn new(section: usize) -> Self {
        Self {
            section,
            search: CommitHistory::default(),
            files: HashMap::new(),
        }
    }

    pub fn files(&self, id: &CommitId) -> Option<&HistoryFiles> {
        self.files.get(id)
    }

    /// Reads a result's own changes as a single-commit comparison.
    pub fn files_request(
        &self,
        repository: &std::path::Path,
        id: &CommitId,
    ) -> Option<ReadTerminalOverview> {
        (!self.files.contains_key(id)).then(|| ReadTerminalOverview {
            working_directory: repository.to_path_buf(),
            target: DiffTarget::Commit(id.into()),
        })
    }

    /// Keeps the commit's files and its full message, which search results may abbreviate.
    pub fn files_loaded(&mut self, id: CommitId, result: Result<TerminalOverview, String>) {
        let files = match result {
            Ok(overview) => {
                if let Some(commit) = overview
                    .commits()
                    .listed()
                    .iter()
                    .find(|commit| commit.summary().id == id)
                {
                    let mut summary = commit.summary().clone();
                    sanitize_commit(&mut summary);
                    self.search.set_details(summary);
                }
                HistoryFiles::Loaded(FileList::from_changes(overview.changes()))
            }
            Err(message) => HistoryFiles::Failed(printable(&message)),
        };
        self.files.insert(id, files);
    }
}
