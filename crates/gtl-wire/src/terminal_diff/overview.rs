//! Commits and changed-file statistics for one repository comparison, without diff rows.

use std::{collections::HashSet, path::PathBuf};

use gtl_models::{
    diffs::DiffLineCount, git::CommitCount, paths::RepositoryRelativePath, repository::PathCount,
};

use super::{SnapshotError, TerminalCheckout};
use crate::{
    diff_target::DiffTarget,
    viewer::{ViewerCommitSummary, ViewerFileStatus},
};

/// Newest commits listed with their files; `TerminalOverviewCommits::count` reports the rest.
pub const OVERVIEW_COMMITS_MAX: usize = 256;
/// Files listed for one commit; its totals still cover every changed file.
pub const OVERVIEW_COMMIT_FILES_MAX: usize = 256;
/// Files listed for the whole comparison or for the uncommitted changes.
pub const OVERVIEW_FILES_MAX: usize = 2048;
pub const OVERVIEW_NOTES_MAX: usize = 64;
/// Upper bound for the encoded overview; listing stops at whatever no longer fits.
pub const OVERVIEW_BYTES_MAX: usize = 2 * 1024 * 1024;

const ITEM_BYTES: usize = 64;
const TEXT_BYTES: usize = 8;

/// Selects one repository comparison; the server validates the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadTerminalOverview {
    pub working_directory: PathBuf,
    pub target: DiffTarget,
}

/// Lines one file adds and removes; Git counts no lines for binary content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalLineChanges {
    Text {
        added: DiffLineCount,
        removed: DiffLineCount,
    },
    Binary,
}

impl TerminalLineChanges {
    #[must_use]
    pub const fn added(self) -> DiffLineCount {
        match self {
            Self::Text { added, .. } => added,
            Self::Binary => DiffLineCount::new(0),
        }
    }

    #[must_use]
    pub const fn removed(self) -> DiffLineCount {
        match self {
            Self::Text { removed, .. } => removed,
            Self::Binary => DiffLineCount::new(0),
        }
    }
}

/// How a file changed; only a rename names the path it replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalFileChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed { from: RepositoryRelativePath },
}

impl TerminalFileChangeKind {
    #[must_use]
    pub const fn status(&self) -> ViewerFileStatus {
        match self {
            Self::Added => ViewerFileStatus::Added,
            Self::Deleted => ViewerFileStatus::Deleted,
            Self::Modified => ViewerFileStatus::Modified,
            Self::Renamed { .. } => ViewerFileStatus::Renamed,
        }
    }

    #[must_use]
    pub const fn previous_path(&self) -> Option<&RepositoryRelativePath> {
        match self {
            Self::Renamed { from } => Some(from),
            Self::Added | Self::Deleted | Self::Modified => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalFileChange {
    pub path: RepositoryRelativePath,
    pub kind: TerminalFileChangeKind,
    pub lines: TerminalLineChanges,
}

impl TerminalFileChange {
    /// An upper bound for this file's encoded size.
    #[must_use]
    pub fn encoded_bytes_max(&self) -> usize {
        ITEM_BYTES
            + text_bytes(path_len(&self.path))
            + self
                .kind
                .previous_path()
                .map_or(0, |path| text_bytes(path_len(path)))
    }
}

/// Changed files and their line totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TerminalChangeTotals {
    pub files: PathCount,
    pub added: DiffLineCount,
    pub removed: DiffLineCount,
}

impl TerminalChangeTotals {
    pub fn add(&mut self, lines: TerminalLineChanges) {
        self.files = PathCount::new(self.files.value().saturating_add(1));
        self.added = self.added.saturating_add(lines.added());
        self.removed = self.removed.saturating_add(lines.removed());
    }
}

/// Listed files in display order and totals over every changed file, listed or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalFileChanges {
    files: Vec<TerminalFileChange>,
    totals: TerminalChangeTotals,
}

impl TerminalFileChanges {
    pub fn try_new(
        files: Vec<TerminalFileChange>,
        totals: TerminalChangeTotals,
    ) -> Result<Self, SnapshotError> {
        if files.len() > OVERVIEW_FILES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        let mut paths = HashSet::new();
        let mut listed = TerminalChangeTotals::default();
        for file in &files {
            if !paths.insert(&file.path) {
                return Err(SnapshotError::Invalid);
            }
            listed.add(file.lines);
        }
        if listed.files > totals.files
            || listed.added > totals.added
            || listed.removed > totals.removed
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self { files, totals })
    }

    #[must_use]
    pub fn files(&self) -> &[TerminalFileChange] {
        &self.files
    }

    #[must_use]
    pub const fn totals(&self) -> TerminalChangeTotals {
        self.totals
    }

    /// Whether some changed files are counted in the totals but not listed.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        PathCount::from_len(self.files.len()) < self.totals.files
    }

    /// An upper bound for the encoded files and totals.
    #[must_use]
    pub fn encoded_bytes_max(&self) -> usize {
        self.files
            .iter()
            .map(TerminalFileChange::encoded_bytes_max)
            .fold(ITEM_BYTES, usize::saturating_add)
    }
}

/// One commit and its own changes against its first parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOverviewCommit {
    summary: ViewerCommitSummary,
    changes: TerminalFileChanges,
}

impl TerminalOverviewCommit {
    pub fn try_new(
        summary: ViewerCommitSummary,
        changes: TerminalFileChanges,
    ) -> Result<Self, SnapshotError> {
        if changes.files().len() > OVERVIEW_COMMIT_FILES_MAX {
            return Err(SnapshotError::TooLarge);
        }
        Ok(Self { summary, changes })
    }

    #[must_use]
    pub const fn summary(&self) -> &ViewerCommitSummary {
        &self.summary
    }

    #[must_use]
    pub const fn changes(&self) -> &TerminalFileChanges {
        &self.changes
    }

    #[must_use]
    pub fn into_parts(self) -> (ViewerCommitSummary, TerminalFileChanges) {
        (self.summary, self.changes)
    }
}

/// An upper bound for one commit summary's encoded size.
#[must_use]
pub fn commit_summary_bytes_max(summary: &ViewerCommitSummary) -> usize {
    ITEM_BYTES
        + text_bytes(summary.id.as_ref().len())
        + text_bytes(summary.subject.len())
        + text_bytes(summary.body.len())
        + text_bytes(summary.committed_at.as_ref().len())
}

/// The newest commits of a comparison, newest first, and how many it has in total.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalOverviewCommits {
    listed: Vec<TerminalOverviewCommit>,
    count: CommitCount,
}

impl TerminalOverviewCommits {
    pub fn try_new(
        listed: Vec<TerminalOverviewCommit>,
        count: CommitCount,
    ) -> Result<Self, SnapshotError> {
        if listed.len() > OVERVIEW_COMMITS_MAX {
            return Err(SnapshotError::TooLarge);
        }
        let mut ids = HashSet::new();
        if !listed.iter().all(|commit| ids.insert(&commit.summary.id))
            || u64::try_from(listed.len()).map_or(true, |listed| listed > count.into_inner())
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self { listed, count })
    }

    #[must_use]
    pub fn listed(&self) -> &[TerminalOverviewCommit] {
        &self.listed
    }

    /// Every commit in the comparison, including unlisted older ones.
    #[must_use]
    pub const fn count(&self) -> CommitCount {
        self.count
    }

    #[must_use]
    pub fn is_truncated(&self) -> bool {
        u64::try_from(self.listed.len()).is_ok_and(|listed| listed < self.count.into_inner())
    }

    #[must_use]
    pub fn into_parts(self) -> (Vec<TerminalOverviewCommit>, CommitCount) {
        (self.listed, self.count)
    }
}

/// Staged, unstaged, and untracked changes against `HEAD` that the extension filter shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum TerminalWorkingTree {
    #[default]
    Clean,
    Dirty(TerminalFileChanges),
}

/// One comparison's commits and changed files, sized for listing many repositories at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOverview {
    title: String,
    notes: Vec<String>,
    checkout: Option<TerminalCheckout>,
    commits: TerminalOverviewCommits,
    changes: TerminalFileChanges,
    working_tree: TerminalWorkingTree,
}

pub struct TerminalOverviewParts {
    pub title: String,
    pub notes: Vec<String>,
    /// Absent for a detached or unborn `HEAD`.
    pub checkout: Option<TerminalCheckout>,
    pub commits: TerminalOverviewCommits,
    /// The whole comparison's files, as `TerminalChanges::Comparison` shows them.
    pub changes: TerminalFileChanges,
    /// The uncommitted files, as `TerminalChanges::Uncommitted` shows them.
    pub working_tree: TerminalWorkingTree,
}

impl TerminalOverview {
    pub fn try_new(parts: TerminalOverviewParts) -> Result<Self, SnapshotError> {
        let overview = Self {
            title: parts.title,
            notes: parts.notes,
            checkout: parts.checkout,
            commits: parts.commits,
            changes: parts.changes,
            working_tree: parts.working_tree,
        };
        if overview.notes.len() > OVERVIEW_NOTES_MAX
            || !OverviewBudget::default().admit(overview.encoded_bytes_max())
        {
            return Err(SnapshotError::TooLarge);
        }
        Ok(overview)
    }

    /// An upper bound for the encoded overview.
    #[must_use]
    pub fn encoded_bytes_max(&self) -> usize {
        let working_tree = match &self.working_tree {
            TerminalWorkingTree::Clean => 0,
            TerminalWorkingTree::Dirty(changes) => changes.encoded_bytes_max(),
        };
        let commits = self.commits.listed().iter().map(|commit| {
            commit_summary_bytes_max(commit.summary()) + commit.changes().encoded_bytes_max()
        });
        header_bytes_max(&self.title, &self.notes, self.checkout.as_ref())
            .saturating_add(self.changes.encoded_bytes_max())
            .saturating_add(working_tree)
            .saturating_add(commits.fold(0, usize::saturating_add))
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
    pub const fn commits(&self) -> &TerminalOverviewCommits {
        &self.commits
    }
    #[must_use]
    pub const fn changes(&self) -> &TerminalFileChanges {
        &self.changes
    }
    #[must_use]
    pub const fn working_tree(&self) -> &TerminalWorkingTree {
        &self.working_tree
    }

    #[must_use]
    pub fn into_parts(self) -> TerminalOverviewParts {
        TerminalOverviewParts {
            title: self.title,
            notes: self.notes,
            checkout: self.checkout,
            commits: self.commits,
            changes: self.changes,
            working_tree: self.working_tree,
        }
    }
}

/// An upper bound for the title, notes, and checkout's encoded size.
#[must_use]
pub fn header_bytes_max(
    title: &str,
    notes: &[String],
    checkout: Option<&TerminalCheckout>,
) -> usize {
    ITEM_BYTES
        + text_bytes(title.len())
        + notes
            .iter()
            .map(|note| text_bytes(note.len()))
            .sum::<usize>()
        + checkout.map_or(0, |checkout| {
            ITEM_BYTES
                + text_bytes(checkout.repository.as_ref().as_os_str().len())
                + text_bytes(checkout.branch.as_ref().len())
        })
}

/// Spends `OVERVIEW_BYTES_MAX` on encoded-size upper bounds.
#[derive(Debug, Default)]
pub struct OverviewBudget {
    bytes: usize,
}

impl OverviewBudget {
    /// Spends `bytes` only when they still fit.
    pub fn admit(&mut self, bytes: usize) -> bool {
        match self.bytes.checked_add(bytes) {
            Some(total) if total <= OVERVIEW_BYTES_MAX => {
                self.bytes = total;
                true
            }
            _ => false,
        }
    }
}

const fn text_bytes(length: usize) -> usize {
    TEXT_BYTES + length
}

fn path_len(path: &RepositoryRelativePath) -> usize {
    path.as_os_str().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> RepositoryRelativePath {
        RepositoryRelativePath::try_new(value.into()).unwrap()
    }

    fn file(value: &str, added: u64) -> TerminalFileChange {
        TerminalFileChange {
            path: path(value),
            kind: TerminalFileChangeKind::Modified,
            lines: TerminalLineChanges::Text {
                added: DiffLineCount::new(added),
                removed: DiffLineCount::new(0),
            },
        }
    }

    fn totals(files: u64, added: u64) -> TerminalChangeTotals {
        TerminalChangeTotals {
            files: PathCount::new(files),
            added: DiffLineCount::new(added),
            removed: DiffLineCount::new(0),
        }
    }

    fn summary(seed: char) -> ViewerCommitSummary {
        ViewerCommitSummary {
            id: seed.to_string().repeat(40).parse().unwrap(),
            subject: "Subject".into(),
            body: String::new(),
            committed_at: "2026-10-06T12:00:00-03:00".try_into().unwrap(),
            is_merge: false,
        }
    }

    #[test]
    fn file_changes_list_at_most_their_totals_without_duplicates() {
        let listed = TerminalFileChanges::try_new(vec![file("a.rs", 2)], totals(3, 5)).unwrap();
        assert!(listed.is_truncated());
        assert!(
            !TerminalFileChanges::try_new(vec![file("a.rs", 2)], totals(1, 2))
                .unwrap()
                .is_truncated()
        );
        for (files, totals) in [
            (vec![file("a.rs", 1), file("a.rs", 1)], totals(2, 2)),
            (vec![file("a.rs", 1), file("b.rs", 1)], totals(1, 2)),
            (vec![file("a.rs", 3)], totals(1, 2)),
        ] {
            assert_eq!(
                TerminalFileChanges::try_new(files, totals),
                Err(SnapshotError::Invalid)
            );
        }
        let many = (0..=OVERVIEW_FILES_MAX)
            .map(|index| file(&format!("{index}.rs"), 0))
            .collect::<Vec<_>>();
        assert_eq!(
            TerminalFileChanges::try_new(many, totals(u64::MAX, 0)),
            Err(SnapshotError::TooLarge)
        );
    }

    #[test]
    fn commits_list_unique_ids_within_their_count() {
        let commit = |seed| {
            TerminalOverviewCommit::try_new(summary(seed), TerminalFileChanges::default()).unwrap()
        };
        let listed =
            TerminalOverviewCommits::try_new(vec![commit('a')], CommitCount::new(4)).unwrap();
        assert!(listed.is_truncated());
        assert_eq!(
            TerminalOverviewCommits::try_new(vec![commit('a'), commit('b')], CommitCount::new(1)),
            Err(SnapshotError::Invalid)
        );
        assert_eq!(
            TerminalOverviewCommits::try_new(vec![commit('a'), commit('a')], CommitCount::new(2)),
            Err(SnapshotError::Invalid)
        );
        let files = (0..=OVERVIEW_COMMIT_FILES_MAX)
            .map(|index| file(&format!("{index}.rs"), 0))
            .collect::<Vec<_>>();
        let changes = TerminalFileChanges::try_new(files, totals(u64::MAX, 0)).unwrap();
        assert_eq!(
            TerminalOverviewCommit::try_new(summary('a'), changes),
            Err(SnapshotError::TooLarge)
        );
    }

    #[test]
    fn the_overview_rejects_content_beyond_its_byte_budget() {
        let parts = |title: String| TerminalOverviewParts {
            title,
            notes: Vec::new(),
            checkout: None,
            commits: TerminalOverviewCommits::default(),
            changes: TerminalFileChanges::default(),
            working_tree: TerminalWorkingTree::Clean,
        };
        assert!(TerminalOverview::try_new(parts("Review".into())).is_ok());
        assert_eq!(
            TerminalOverview::try_new(parts("x".repeat(OVERVIEW_BYTES_MAX))),
            Err(SnapshotError::TooLarge)
        );
        let mut budget = OverviewBudget::default();
        assert!(budget.admit(OVERVIEW_BYTES_MAX));
        assert!(!budget.admit(1));
        assert!(budget.admit(0));
    }
}
