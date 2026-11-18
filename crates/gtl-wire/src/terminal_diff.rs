//! Complete terminal snapshots, independent of the desktop tab lifecycle.

use std::{collections::HashSet, path::PathBuf};

use gtl_models::{
    diffs::{CommitId, DiffTextId},
    git::BranchName,
    paths::RepositoryRoot,
};
use serde::{Deserialize, Serialize};

use crate::{
    diff_target::DiffTarget,
    viewer::{ViewerCodeSpan, ViewerCommitSummary, ViewerFileStatus},
};

pub mod overview;
pub mod pages;
pub mod text;

pub const SNAPSHOT_BYTES_MAX: usize = 64 * 1024 * 1024;
pub const SNAPSHOT_ROWS_MAX: usize = 500_000;
pub const SNAPSHOT_FILES_MAX: usize = 8192;
pub const SNAPSHOT_COMMITS_MAX: usize = 16_384;
pub const ROW_BYTES_MAX: usize = 256 * 1024;
pub const BATCH_ROWS_MAX: usize = 128;
pub const BATCH_COMMITS_MAX: usize = 128;
pub const MESSAGE_BYTES_MAX: usize = 512 * 1024;
pub const ROW_SYNTAX_SPANS_MAX: usize = 4096;

/// Selects the comparison a snapshot reads; the server validates the directory and label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadTerminalDiff {
    Repository {
        working_directory: PathBuf,
        target: DiffTarget,
        /// A commit the comparison no longer lists falls back to the whole comparison.
        changes: TerminalChanges,
    },
    Text {
        text_id: DiffTextId,
        label: String,
    },
}

/// What a repository snapshot's files show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TerminalChanges {
    #[default]
    Comparison,
    /// One listed commit's own changes against its first parent.
    Commit(CommitId),
    /// Staged, unstaged, and untracked changes against `HEAD`; the comparison's commits stay
    /// listed.
    Uncommitted,
}

impl TerminalChanges {
    #[must_use]
    pub const fn commit(&self) -> Option<&CommitId> {
        match self {
            Self::Commit(id) => Some(id),
            Self::Comparison | Self::Uncommitted => None,
        }
    }
}

/// The checked-out branch a repository snapshot showed; pager pushes require it to stay checked
/// out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCheckout {
    pub repository: RepositoryRoot,
    pub branch: BranchName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Meta,
    Hunk,
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub text: String,
    pub old_line_number: Option<u32>,
    pub new_line_number: Option<u32>,
    pub syntax: Vec<ViewerCodeSpan>,
}

impl Row {
    #[must_use]
    pub fn storage_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.text.len()
            + self.syntax.len() * std::mem::size_of::<ViewerCodeSpan>()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub status: ViewerFileStatus,
    pub added: u64,
    pub removed: u64,
    pub compact: Vec<Row>,
    pub full: Vec<Row>,
}

impl File {
    #[must_use]
    pub fn rows(&self, full: bool) -> &[Row] {
        if full && !self.full.is_empty() {
            &self.full
        } else {
            &self.compact
        }
    }
}

/// A comparison's commits, newest first, and what the files show: a shown commit is listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalCommits {
    list: Vec<ViewerCommitSummary>,
    shown: TerminalChanges,
}

impl TerminalCommits {
    pub fn try_new(
        list: Vec<ViewerCommitSummary>,
        shown: TerminalChanges,
    ) -> Result<Self, SnapshotError> {
        let mut ids = HashSet::new();
        if !list.iter().all(|commit| ids.insert(&commit.id))
            || shown.commit().is_some_and(|id| !ids.contains(id))
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self { list, shown })
    }

    #[must_use]
    pub fn list(&self) -> &[ViewerCommitSummary] {
        &self.list
    }

    #[must_use]
    pub const fn shown(&self) -> &TerminalChanges {
        &self.shown
    }

    #[must_use]
    pub fn into_parts(self) -> (Vec<ViewerCommitSummary>, TerminalChanges) {
        (self.list, self.shown)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalDiff {
    title: String,
    notes: Vec<String>,
    checkout: Option<TerminalCheckout>,
    commits: TerminalCommits,
    files: Vec<File>,
}

impl TerminalDiff {
    pub fn try_new(
        title: String,
        notes: Vec<String>,
        checkout: Option<TerminalCheckout>,
        commits: TerminalCommits,
        files: Vec<File>,
    ) -> Result<Self, SnapshotError> {
        let mut budget = SnapshotBudget::default();
        budget.add_header(&title, &notes)?;
        budget.add_checkout(checkout.as_ref())?;
        for commit in commits.list() {
            budget.add_commit(commit)?;
        }
        let mut paths = HashSet::new();
        for file in &files {
            budget.add_file(&file.path)?;
            if !paths.insert(&file.path) {
                return Err(SnapshotError::Invalid);
            }
            for row in file.compact.iter().chain(&file.full) {
                budget.add_row(row)?;
            }
        }
        Ok(Self {
            title,
            notes,
            checkout,
            commits,
            files,
        })
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }
    #[must_use]
    pub fn notes(&self) -> &[String] {
        &self.notes
    }
    #[must_use]
    pub const fn checkout(&self) -> Option<&TerminalCheckout> {
        self.checkout.as_ref()
    }
    #[must_use]
    pub const fn commits(&self) -> &TerminalCommits {
        &self.commits
    }
    #[must_use]
    pub fn files(&self) -> &[File] {
        &self.files
    }

    #[must_use]
    pub fn into_parts(self) -> TerminalDiffParts {
        TerminalDiffParts {
            title: self.title,
            notes: self.notes,
            checkout: self.checkout,
            commits: self.commits,
            files: self.files,
        }
    }
}

pub struct TerminalDiffParts {
    pub title: String,
    pub notes: Vec<String>,
    pub checkout: Option<TerminalCheckout>,
    pub commits: TerminalCommits,
    pub files: Vec<File>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotError {
    Invalid,
    TooLarge,
}

impl std::fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "invalid or incomplete terminal diff snapshot",
            Self::TooLarge => {
                "terminal diff exceeds the snapshot limit; select a smaller revision range"
            }
        })
    }
}
impl std::error::Error for SnapshotError {}

#[derive(Default)]
pub struct SnapshotBudget {
    bytes: usize,
    rows: usize,
    files: usize,
    commits: usize,
}

impl SnapshotBudget {
    pub fn add_header(&mut self, title: &str, notes: &[String]) -> Result<(), SnapshotError> {
        if notes.len() > SNAPSHOT_FILES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        self.add_text(title)?;
        for note in notes {
            self.add_text(note)?;
        }
        Ok(())
    }
    pub fn add_checkout(
        &mut self,
        checkout: Option<&TerminalCheckout>,
    ) -> Result<(), SnapshotError> {
        if let Some(checkout) = checkout {
            self.add_text(&checkout.repository.to_string())?;
            self.add_text(checkout.branch.as_ref())?;
        }
        Ok(())
    }
    pub fn add_commit(&mut self, commit: &ViewerCommitSummary) -> Result<(), SnapshotError> {
        self.commits += 1;
        if self.commits > SNAPSHOT_COMMITS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        self.bytes = self
            .bytes
            .saturating_add(std::mem::size_of::<ViewerCommitSummary>());
        self.add_text(commit.id.as_ref())?;
        self.add_text(&commit.subject)?;
        self.add_text(&commit.body)
    }
    pub fn add_file(&mut self, path: &str) -> Result<(), SnapshotError> {
        if path.is_empty() {
            return Err(SnapshotError::Invalid);
        }
        self.files += 1;
        if self.files > SNAPSHOT_FILES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        self.add_text(path)
    }
    pub fn add_row(&mut self, row: &Row) -> Result<(), SnapshotError> {
        if row.syntax.len() > ROW_SYNTAX_SPANS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        let mut end = 0;
        for span in &row.syntax {
            if span.byte_start != end
                || span.byte_end <= span.byte_start
                || row.text.get(span.byte_start..span.byte_end).is_none()
            {
                return Err(SnapshotError::Invalid);
            }
            end = span.byte_end;
        }
        if !row.syntax.is_empty() && end != row.text.len() {
            return Err(SnapshotError::Invalid);
        }
        self.rows += 1;
        self.bytes = self.bytes.saturating_add(
            std::mem::size_of::<Row>() + row.syntax.len() * std::mem::size_of::<ViewerCodeSpan>(),
        );
        if self.rows > SNAPSHOT_ROWS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        self.add_text(&row.text)
    }
    fn add_text(&mut self, text: &str) -> Result<(), SnapshotError> {
        self.bytes = self.bytes.saturating_add(text.len());
        if text.len() > ROW_BYTES_MAX || self.bytes > SNAPSHOT_BYTES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        Ok(())
    }
}
