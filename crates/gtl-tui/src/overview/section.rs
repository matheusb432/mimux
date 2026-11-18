//! One comparison's pending work as the Overview lists it, sanitized for the terminal once it
//! arrives.

use std::path::Path;

use gtl_models::{
    diffs::{CommitId, CommitIdAbbreviation, DiffLineCount, DiffTextId},
    git::{GitRange, GitRevision},
    repository::PathCount,
};
use gtl_wire::{
    diff_target::DiffTarget,
    terminal_diff::{
        ReadTerminalDiff, TerminalChanges, TerminalCheckout, TerminalDiff, TerminalDiffParts,
        overview::{
            ReadTerminalOverview, TerminalChangeTotals, TerminalFileChanges, TerminalLineChanges,
            TerminalOverview, TerminalOverviewParts, TerminalWorkingTree,
        },
    },
    viewer::{ViewerCommitSummary, ViewerFileStatus},
};

use crate::{
    document::{printable, sanitize_commit},
    push,
};

/// Where a section's commits and files come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SectionSource {
    Repository(ReadTerminalOverview),
    /// Stored diff text, summarized from its pages manifest.
    Text {
        text_id: DiffTextId,
        label: String,
    },
}

impl SectionSource {
    pub fn from_request(request: ReadTerminalDiff) -> Self {
        match request {
            ReadTerminalDiff::Repository {
                working_directory,
                target,
                ..
            } => Self::Repository(ReadTerminalOverview {
                working_directory,
                target,
            }),
            ReadTerminalDiff::Text { text_id, label } => Self::Text { text_id, label },
        }
    }

    /// The diff of `changes` within this comparison; text has only its whole comparison.
    pub fn diff_request(&self, changes: TerminalChanges) -> ReadTerminalDiff {
        match self {
            Self::Repository(request) => ReadTerminalDiff::Repository {
                working_directory: request.working_directory.clone(),
                target: request.target.clone(),
                changes,
            },
            Self::Text { text_id, label } => ReadTerminalDiff::Text {
                text_id: text_id.clone(),
                label: label.clone(),
            },
        }
    }

    /// The directory a repository section reads.
    pub fn working_directory(&self) -> Option<&Path> {
        match self {
            Self::Repository(request) => Some(&request.working_directory),
            Self::Text { .. } => None,
        }
    }

    /// The name shown until the section loads.
    pub fn name(&self) -> String {
        match self {
            Self::Repository(request) => directory_name(&request.working_directory),
            Self::Text { label, .. } => printable(label),
        }
    }

    /// Whether the comparison itself is the uncommitted changes, so no separate row lists them.
    fn compares_working_tree(&self) -> bool {
        matches!(
            self,
            Self::Repository(ReadTerminalOverview {
                target: DiffTarget::Base(revision),
                ..
            }) if *revision == GitRevision::head()
        )
    }
}

fn directory_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || printable(&path.to_string_lossy()),
        |name| printable(&name.to_string_lossy()),
    )
}

/// A changed file with a printable path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedFile {
    pub path: String,
    pub status: ViewerFileStatus,
    pub lines: TerminalLineChanges,
}

/// Listed files and the totals over every changed file, listed or not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FileList {
    files: Vec<ChangedFile>,
    totals: TerminalChangeTotals,
}

impl FileList {
    pub fn from_changes(changes: &TerminalFileChanges) -> Self {
        Self {
            files: changes
                .files()
                .iter()
                .map(|file| ChangedFile {
                    path: printable(&file.path.to_string_lossy()),
                    status: file.kind.status(),
                    lines: file.lines,
                })
                .collect(),
            totals: changes.totals(),
        }
    }

    pub fn files(&self) -> &[ChangedFile] {
        &self.files
    }

    pub const fn totals(&self) -> TerminalChangeTotals {
        self.totals
    }

    /// Changed files the totals count but the list leaves out.
    pub fn unlisted(&self) -> u64 {
        self.totals
            .files
            .value()
            .saturating_sub(PathCount::from_len(self.files.len()).value())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionCommit {
    pub summary: ViewerCommitSummary,
    /// The commit's own changes against its first parent.
    pub files: FileList,
}

/// A loaded comparison, newest commit first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionContent {
    pub name: String,
    pub branch: Option<String>,
    pub notes: Vec<String>,
    pub checkout: Option<TerminalCheckout>,
    pub commits: Vec<SectionCommit>,
    pub commit_count: u64,
    pub changes: FileList,
    /// Dirty working-tree changes, unless the comparison already shows exactly them.
    pub uncommitted: Option<FileList>,
}

impl SectionContent {
    pub fn from_overview(overview: TerminalOverview, source: &SectionSource) -> Self {
        let TerminalOverviewParts {
            title: _,
            notes,
            checkout,
            commits,
            changes,
            working_tree,
        } = overview.into_parts();
        let name = checkout.as_ref().map_or_else(
            || source.name(),
            |checkout| printable(checkout.repository.project_name().as_ref()),
        );
        let (listed, count) = commits.into_parts();
        let uncommitted = match working_tree {
            TerminalWorkingTree::Dirty(changes) if !source.compares_working_tree() => {
                Some(FileList::from_changes(&changes))
            }
            TerminalWorkingTree::Dirty(_) | TerminalWorkingTree::Clean => None,
        };
        Self {
            name,
            branch: checkout
                .as_ref()
                .map(|checkout| printable(checkout.branch.as_ref())),
            notes: notes.iter().map(|note| printable(note)).collect(),
            checkout,
            commits: listed
                .into_iter()
                .map(|commit| {
                    let (mut summary, files) = commit.into_parts();
                    sanitize_commit(&mut summary);
                    SectionCommit {
                        summary,
                        files: FileList::from_changes(&files),
                    }
                })
                .collect(),
            commit_count: count.into_inner(),
            changes: FileList::from_changes(&changes),
            uncommitted,
        }
    }

    /// A text comparison's files from its pages manifest; text has no commits or checkout.
    pub fn from_text(summary: TerminalDiff, label: &str) -> Self {
        let TerminalDiffParts { notes, files, .. } = summary.into_parts();
        let mut totals = TerminalChangeTotals::default();
        let files = files
            .into_iter()
            .map(|file| {
                let lines = TerminalLineChanges::Text {
                    added: DiffLineCount::new(file.added),
                    removed: DiffLineCount::new(file.removed),
                };
                totals.add(lines);
                ChangedFile {
                    path: printable(&file.path),
                    status: file.status,
                    lines,
                }
            })
            .collect();
        Self {
            name: printable(label),
            branch: None,
            notes: notes.iter().map(|note| printable(note)).collect(),
            checkout: None,
            commits: Vec::new(),
            commit_count: 0,
            changes: FileList { files, totals },
            uncommitted: None,
        }
    }

    /// Commits the comparison holds beyond the listed ones.
    pub fn unlisted_commits(&self) -> u64 {
        self.commit_count
            .saturating_sub(u64::try_from(self.commits.len()).unwrap_or(u64::MAX))
    }

    /// Nothing to review: no commits, no changed files, and no uncommitted row.
    pub fn is_empty(&self) -> bool {
        self.commit_count == 0
            && self.changes.totals().files.is_zero()
            && self.uncommitted.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SectionState {
    Loading,
    Loaded(Box<SectionContent>),
    Failed(String),
}

/// Identifies one read of a section, so only the latest read's result applies.
pub(crate) type ReadId = u64;

/// What pushes left in a repository section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SectionPush {
    /// The newest pushed commit; it and every commit listed after it are on the remote.
    pub tip: CommitId,
    pub kept: Option<KeptComparison>,
}

/// The comparison an unpushed section reads once a push lands: its commits from before the
/// push through `HEAD`, so the pushed ones stay listed while `checkout` stays checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeptComparison {
    pub source: SectionSource,
    pub checkout: TerminalCheckout,
}

/// One project or text comparison.
#[derive(Debug)]
pub(crate) struct Section {
    pub source: SectionSource,
    /// The managed project's name, which names the section ahead of its directory.
    pub label: Option<String>,
    pub state: SectionState,
    /// Whether the runtime should read the source, again when already loaded.
    pub wanted: bool,
    /// The read in flight, so the header can say so while older content stays shown.
    pub reading: Option<ReadId>,
    /// Reads in a row that the repository changed under, each read again.
    pub raced_reads: u8,
    pub pushed: Option<SectionPush>,
}

impl Section {
    pub const fn new(source: SectionSource, label: Option<String>) -> Self {
        Self {
            source,
            label,
            state: SectionState::Loading,
            wanted: true,
            reading: None,
            raced_reads: 0,
            pushed: None,
        }
    }

    /// The comparison reads and diffs use: the kept one after a push, else the source.
    pub fn comparison(&self) -> &SectionSource {
        self.pushed
            .as_ref()
            .and_then(|pushed| pushed.kept.as_ref())
            .map_or(&self.source, |kept| &kept.source)
    }

    pub fn pushed_tip(&self) -> Option<&CommitId> {
        self.pushed.as_ref().map(|pushed| &pushed.tip)
    }

    /// Where the newest pushed commit falls among the listed commits.
    pub fn pushed_from(&self) -> Option<usize> {
        let content = self.content()?;
        push::pushed_from(
            content.commits.iter().map(|commit| &commit.summary.id),
            self.pushed_tip(),
        )
    }

    /// Commits the comparison holds on the remote, listed or not.
    pub fn pushed_commits(&self) -> u64 {
        match (self.content(), self.pushed_from()) {
            (Some(content), Some(from)) => content
                .commit_count
                .saturating_sub(u64::try_from(from).unwrap_or(u64::MAX)),
            _ => 0,
        }
    }

    /// Marks `commit` pushed and reads the section again, keeping an unpushed comparison's
    /// commits listed; a tip older than the one already marked leaves the mark, and a section
    /// without content only reads again, since a read still running predates the push.
    pub fn push_landed(&mut self, commit: &CommitId) {
        let Some(content) = self.content() else {
            self.wanted = true;
            return;
        };
        let position = |id: &CommitId| {
            content
                .commits
                .iter()
                .position(|listed| listed.summary.id == *id)
        };
        let newer_pushed = self
            .pushed_tip()
            .and_then(position)
            .zip(position(commit))
            .is_some_and(|(pushed, landed)| pushed < landed);
        let kept = self.kept_comparison();
        let pushed = self.pushed.get_or_insert_with(|| SectionPush {
            tip: commit.clone(),
            kept: None,
        });
        if !newer_pushed {
            pushed.tip = commit.clone();
        }
        if pushed.kept.is_none() {
            pushed.kept = kept;
        }
        self.wanted = true;
    }

    /// From the oldest listed commit's parent through `HEAD`, when the unpushed comparison
    /// lists every commit.
    fn kept_comparison(&self) -> Option<KeptComparison> {
        let SectionSource::Repository(request) = &self.source else {
            return None;
        };
        let content = self.content()?;
        if request.target != DiffTarget::Unpushed || content.unlisted_commits() > 0 {
            return None;
        }
        let oldest = &content.commits.last()?.summary.id;
        let base = GitRevision::abbreviated_commit(oldest, CommitIdAbbreviation::TenCharacters)
            .first_parent();
        Some(KeptComparison {
            source: SectionSource::Repository(ReadTerminalOverview {
                working_directory: request.working_directory.clone(),
                target: DiffTarget::Range(GitRange::two_dot(&base, &GitRevision::head())),
            }),
            checkout: content.checkout.clone()?,
        })
    }

    /// Whether `result` read `comparison` as the kept comparison expects; a failure or another
    /// checkout drops it, so the section reads its own source again.
    pub fn keeps_comparison(
        &mut self,
        comparison: &SectionSource,
        result: &Result<SectionContent, String>,
    ) -> bool {
        let Some(pushed) = &mut self.pushed else {
            return true;
        };
        let Some(kept) = pushed
            .kept
            .as_ref()
            .filter(|kept| kept.source == *comparison)
        else {
            return true;
        };
        if result
            .as_ref()
            .is_ok_and(|content| content.checkout.as_ref() == Some(&kept.checkout))
        {
            return true;
        }
        pushed.kept = None;
        self.wanted = true;
        false
    }

    pub const fn content(&self) -> Option<&SectionContent> {
        match &self.state {
            SectionState::Loaded(content) => Some(content),
            SectionState::Loading | SectionState::Failed(_) => None,
        }
    }

    pub fn name(&self) -> String {
        self.label.clone().unwrap_or_else(|| {
            self.content()
                .map_or_else(|| self.source.name(), |content| content.name.clone())
        })
    }

    /// The repository's root once a read reports a checked-out branch.
    pub fn repository(&self) -> Option<&Path> {
        self.content()?
            .checkout
            .as_ref()
            .map(|checkout| checkout.repository.as_ref())
    }

    /// The first file in `sort` order among the comparison's listed files.
    pub fn first_file(&self, sort: gtl_models::settings::DiffFilesSort) -> Option<String> {
        let changes = &self.content()?.changes;
        super::file_entries(changes, sort)
            .into_iter()
            .find_map(|entry| match entry {
                super::FileEntry::File(index) => Some(changes.files()[index].path.clone()),
                super::FileEntry::Unlisted(_) => None,
            })
    }
}
