//! The commits panel's rows and what each one scopes the files panel and diffs to.

use std::cmp::Reverse;

use gtl_models::diffs::{CommitId, CommitQuery};
use gtl_wire::{
    diff_target::DiffTarget, terminal_diff::TerminalChanges, viewer::ViewerCommitSummary,
};

use super::{
    history::{HistoryFiles, OverviewHistory},
    section::{FileList, Section, SectionSource, SectionState},
};

/// A row of the commits panel, by its place in the sections and history results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverviewRow {
    Header {
        section: usize,
    },
    Uncommitted {
        section: usize,
    },
    Commit {
        section: usize,
        commit: usize,
    },
    /// Ends a commit list that stops short of the comparison's count.
    MoreCommits {
        section: usize,
    },
    /// Loading, a failed read, or nothing pending.
    Notice {
        section: usize,
    },
    History {
        section: usize,
        result: usize,
    },
}

impl OverviewRow {
    pub const fn section(self) -> usize {
        match self {
            Self::Header { section }
            | Self::Uncommitted { section }
            | Self::Commit { section, .. }
            | Self::MoreCommits { section }
            | Self::Notice { section }
            | Self::History { section, .. } => section,
        }
    }
}

/// A row's identity across reloads and rearranged sections, which keep the highlight on it
/// while it survives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKey {
    Header(SectionSource),
    Uncommitted(SectionSource),
    Commit(SectionSource, CommitId),
    MoreCommits(SectionSource),
    Notice(SectionSource),
}

impl RowKey {
    pub const fn section(&self) -> &SectionSource {
        match self {
            Self::Header(section)
            | Self::Uncommitted(section)
            | Self::Commit(section, _)
            | Self::MoreCommits(section)
            | Self::Notice(section) => section,
        }
    }
}

/// The files a row shows.
pub(crate) enum RowFiles<'a> {
    Listed(&'a FileList),
    Loading,
    Failed(&'a str),
    Unavailable,
}

/// Lists each section's header, uncommitted changes, and commits, or only the commits matching
/// `filter`, or the history results while searching all commits.
pub(crate) fn build(
    sections: &[Section],
    filter: &str,
    history: Option<&OverviewHistory>,
) -> Vec<OverviewRow> {
    if let Some(history) = history {
        return (0..history.search.commits().len())
            .map(|result| OverviewRow::History {
                section: history.section,
                result,
            })
            .collect();
    }
    let query = CommitQuery::new(filter);
    let mut rows = Vec::new();
    for (section, entry) in sections.iter().enumerate() {
        rows.push(OverviewRow::Header { section });
        let content = match &entry.state {
            SectionState::Loaded(content) => content,
            SectionState::Loading | SectionState::Failed(_) => {
                rows.push(OverviewRow::Notice { section });
                continue;
            }
        };
        if !query.is_empty() {
            let mut scored = content
                .commits
                .iter()
                .enumerate()
                .filter_map(|(commit, entry)| {
                    let summary = &entry.summary;
                    query
                        .score(&summary.id, &summary.subject, &summary.body)
                        .map(|score| (Reverse(score), Reverse(&summary.committed_at), commit))
                })
                .collect::<Vec<_>>();
            scored.sort();
            rows.extend(
                scored
                    .into_iter()
                    .map(|(_, _, commit)| OverviewRow::Commit { section, commit }),
            );
            continue;
        }
        if content.uncommitted.is_some() {
            rows.push(OverviewRow::Uncommitted { section });
        }
        rows.extend(
            (0..content.commits.len()).map(|commit| OverviewRow::Commit { section, commit }),
        );
        if content.unlisted_commits() > 0 {
            rows.push(OverviewRow::MoreCommits { section });
        }
        if content.is_empty() {
            rows.push(OverviewRow::Notice { section });
        }
    }
    rows
}

pub(crate) fn key(
    row: OverviewRow,
    sections: &[Section],
    history: Option<&OverviewHistory>,
) -> RowKey {
    let source = sections[row.section()].source.clone();
    match row {
        OverviewRow::Uncommitted { .. } => RowKey::Uncommitted(source),
        OverviewRow::Commit { .. } | OverviewRow::History { .. } => {
            match commit(row, sections, history) {
                Some(summary) => RowKey::Commit(source, summary.id.clone()),
                None => RowKey::Header(source),
            }
        }
        OverviewRow::Header { .. } => RowKey::Header(source),
        OverviewRow::MoreCommits { .. } => RowKey::MoreCommits(source),
        OverviewRow::Notice { .. } => RowKey::Notice(source),
    }
}

/// The commit a commit or history row shows.
pub(crate) fn commit<'a>(
    row: OverviewRow,
    sections: &'a [Section],
    history: Option<&'a OverviewHistory>,
) -> Option<&'a ViewerCommitSummary> {
    match row {
        OverviewRow::Commit { section, commit } => sections
            .get(section)?
            .content()?
            .commits
            .get(commit)
            .map(|commit| &commit.summary),
        OverviewRow::History { result, .. } => history?.search.commits().get(result),
        OverviewRow::Header { .. }
        | OverviewRow::Uncommitted { .. }
        | OverviewRow::MoreCommits { .. }
        | OverviewRow::Notice { .. } => None,
    }
}

pub(crate) fn files<'a>(
    row: OverviewRow,
    sections: &'a [Section],
    history: Option<&'a OverviewHistory>,
) -> RowFiles<'a> {
    let Some(content) = sections.get(row.section()).and_then(Section::content) else {
        return RowFiles::Unavailable;
    };
    match row {
        OverviewRow::Header { .. }
        | OverviewRow::MoreCommits { .. }
        | OverviewRow::Notice { .. } => RowFiles::Listed(&content.changes),
        OverviewRow::Uncommitted { .. } => content
            .uncommitted
            .as_ref()
            .map_or(RowFiles::Unavailable, RowFiles::Listed),
        OverviewRow::Commit { commit, .. } => content
            .commits
            .get(commit)
            .map_or(RowFiles::Unavailable, |commit| {
                RowFiles::Listed(&commit.files)
            }),
        OverviewRow::History { .. } => {
            let (Some(history), Some(summary)) = (history, commit(row, sections, history)) else {
                return RowFiles::Unavailable;
            };
            match history.files(&summary.id) {
                Some(HistoryFiles::Loaded(files)) => RowFiles::Listed(files),
                Some(HistoryFiles::Failed(message)) => RowFiles::Failed(message),
                None => RowFiles::Loading,
            }
        }
    }
}

/// Where a row's diff reads from: the comparison with the row's changes, or a history result's
/// own commit.
pub(crate) fn diff_request(
    row: OverviewRow,
    sections: &[Section],
    history: Option<&OverviewHistory>,
) -> Option<gtl_wire::terminal_diff::ReadTerminalDiff> {
    let source = sections.get(row.section())?.comparison();
    let changes = match row {
        OverviewRow::Header { .. }
        | OverviewRow::MoreCommits { .. }
        | OverviewRow::Notice { .. } => TerminalChanges::Comparison,
        OverviewRow::Uncommitted { .. } => TerminalChanges::Uncommitted,
        OverviewRow::Commit { .. } => {
            TerminalChanges::Commit(commit(row, sections, history)?.id.clone())
        }
        OverviewRow::History { .. } => {
            let id = commit(row, sections, history)?.id.clone();
            let SectionSource::Repository(request) = source else {
                return None;
            };
            return Some(gtl_wire::terminal_diff::ReadTerminalDiff::Repository {
                working_directory: request.working_directory.clone(),
                target: DiffTarget::Commit((&id).into()),
                changes: TerminalChanges::Commit(id),
            });
        }
    };
    Some(source.diff_request(changes))
}
