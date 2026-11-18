//! Reads one comparison's commits and changed files with line counts, without diff text.

use std::path::PathBuf;

use gtl_models::{
    diffs::{AppliedExtensionFilter, ExtensionFilter, ExtensionSelection},
    failure::{ErrorMeta, Failure, RepositoryFailure},
    git::{CommitCount, GitDiffSpec, GitRange, GitRevision},
    paths::RepositoryRoot,
};
use gtl_wire::terminal_diff::{
    SnapshotError,
    overview::{
        OVERVIEW_COMMIT_FILES_MAX, OVERVIEW_COMMITS_MAX, OVERVIEW_FILES_MAX, OverviewBudget,
        TerminalChangeTotals, TerminalFileChange, TerminalFileChangeKind, TerminalFileChanges,
        TerminalLineChanges, TerminalOverview, TerminalOverviewCommit, TerminalOverviewCommits,
        TerminalOverviewParts, TerminalWorkingTree, commit_summary_bytes_max, header_bytes_max,
    },
};

use super::{
    DiffTarget, assemble, diff_computation, extension_filter_note, read_terminal_diff,
    view::compare_path_tree_order,
};
use crate::{
    ports::{
        GitClient, GitCommitChanges, GitFileChange, GitFileChangeKind, GitLineChanges,
        RepositoryPreferenceReader,
    },
    viewer::project_commit,
};

pub struct ReadTerminalOverview {
    pub cwd: PathBuf,
    pub target: DiffTarget,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ReadTerminalOverviewError {
    #[error(transparent)]
    #[meta(transparent)]
    Comparison(#[from] crate::projects::comparison::ComparisonError),
    #[error(transparent)]
    #[meta(failure)]
    Repository(#[from] RepositoryFailure),
    #[error("checkout changed while reading the overview")]
    #[meta(failure = Failure::Changed)]
    CheckoutChanged,
    #[error("overview exceeds its contract")]
    #[meta(private(Internal))]
    Overview(#[from] SnapshotError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

/// Lists what `ReadTerminalDiff` shows for the comparison, each listed commit, and the
/// uncommitted changes, through the same ranges, extension filter, and rename detection.
#[cqrsy::query]
pub fn execute(
    request: &ReadTerminalOverview,
    git: &impl GitClient,
    preferences: &impl RepositoryPreferenceReader,
) -> Result<TerminalOverview, ReadTerminalOverviewError> {
    gtl_stage_trace::mark!("overview.execute.start");
    let root =
        git.discover_top(&request.cwd)?
            .ok_or_else(|| RepositoryFailure::NotARepository {
                path: request.cwd.clone(),
            })?;
    let head = git.head_state(&root)?;
    let filter = preferences.extension_filter(&root)?;
    let branch = git.current_branch(&root)?;
    gtl_stage_trace::mark!("overview.head.read");
    let mut notes = Vec::new();
    let target = diff_computation::resolve_target_ranges(
        git,
        &root,
        &request.target,
        &mut notes,
        preferences,
    )?;
    gtl_stage_trace::mark!("overview.target.resolved");
    let hidden = assemble::hidden_paths(git, &root, &target.io_ranges.diff, &filter)?;
    notes.extend(
        AppliedExtensionFilter::from_hidden(&filter, hidden)
            .map(|applied| extension_filter_note::applied_note(&applied)),
    );
    let shown = filter.shown();
    gtl_stage_trace::mark!("overview.changes.start");
    let uncommitted_spec = GitDiffSpec::AgainstWorkingTree(GitRevision::head());
    let comparison = shown_files(
        git.diff_changes(&root, &target.io_ranges.diff, &shown)?,
        &filter,
    );
    let uncommitted = if target.io_ranges.diff == uncommitted_spec {
        comparison.clone()
    } else {
        shown_files(git.diff_changes(&root, &uncommitted_spec, &shown)?, &filter)
    };
    gtl_stage_trace::mark!("overview.changes.end");
    let (commits, commit_count) = read_commits(git, &root, target.io_ranges.log.as_ref(), &shown)?;
    gtl_stage_trace::mark!("overview.commits.end");
    let summary = diff_computation::summary(
        &request.target,
        &target.base_ref,
        target.fallback_to_branch,
        usize::try_from(commit_count.into_inner()).unwrap_or(usize::MAX),
    );
    let title = format!("{} · {branch} · {summary}", root.project_name());
    let notes = notes.into_iter().map(|note| note.text).collect::<Vec<_>>();
    if git.head_state(&root)? != head {
        return Err(ReadTerminalOverviewError::CheckoutChanged);
    }
    let checkout = read_terminal_diff::checkout(root, head);

    gtl_stage_trace::mark!("overview.head.checked");
    let empty = TerminalFileChanges::default().encoded_bytes_max();
    let mut budget = OverviewBudget::default();
    if !budget.admit(header_bytes_max(&title, &notes, checkout.as_ref()) + empty * 2) {
        return Err(SnapshotError::TooLarge.into());
    }
    // Commit rows come first; files are listed while the rest of the budget lasts.
    let mut summaries = Vec::with_capacity(commits.len());
    for commit in commits {
        let summary = project_commit(&commit.commit);
        if !budget.admit(commit_summary_bytes_max(&summary) + empty) {
            break;
        }
        summaries.push((summary, commit.files));
    }
    let changes = listed_changes(comparison, OVERVIEW_FILES_MAX, &mut budget)?;
    let working_tree = if uncommitted.is_empty() {
        TerminalWorkingTree::Clean
    } else {
        TerminalWorkingTree::Dirty(listed_changes(
            uncommitted,
            OVERVIEW_FILES_MAX,
            &mut budget,
        )?)
    };
    let listed = summaries
        .into_iter()
        .map(|(summary, files)| {
            let files = shown_files(files, &filter);
            TerminalOverviewCommit::try_new(
                summary,
                listed_changes(files, OVERVIEW_COMMIT_FILES_MAX, &mut budget)?,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    gtl_stage_trace::mark!("overview.execute.end");
    Ok(TerminalOverview::try_new(TerminalOverviewParts {
        title,
        notes,
        checkout,
        commits: TerminalOverviewCommits::try_new(listed, commit_count)?,
        changes,
        working_tree,
    })?)
}

/// The newest commits with their changes, and how many the range holds.
fn read_commits(
    git: &impl GitClient,
    root: &RepositoryRoot,
    range: Option<&GitRange>,
    shown: &ExtensionSelection,
) -> anyhow::Result<(Vec<GitCommitChanges>, CommitCount)> {
    let Some(range) = range else {
        return Ok((Vec::new(), CommitCount::default()));
    };
    let commits = git.log_commit_changes(root, range, shown, OVERVIEW_COMMITS_MAX)?;
    let listed = CommitCount::new(u64::try_from(commits.len())?);
    let count = if commits.len() < OVERVIEW_COMMITS_MAX {
        listed
    } else {
        git.commit_count(root, range)?.unwrap_or(listed).max(listed)
    };
    Ok((commits, count))
}

/// The files the paged diff shows, in its tree order; a copy shows as its modified target.
fn shown_files(files: Vec<GitFileChange>, filter: &ExtensionFilter) -> Vec<TerminalFileChange> {
    let mut shown = files
        .into_iter()
        .filter(|file| !filter.hides(&file.path))
        .map(|file| TerminalFileChange {
            path: file.path,
            kind: match file.kind {
                GitFileChangeKind::Added => TerminalFileChangeKind::Added,
                GitFileChangeKind::Deleted => TerminalFileChangeKind::Deleted,
                GitFileChangeKind::Modified | GitFileChangeKind::Copied { .. } => {
                    TerminalFileChangeKind::Modified
                }
                GitFileChangeKind::Renamed { from } => TerminalFileChangeKind::Renamed { from },
            },
            lines: match file.lines {
                GitLineChanges::Text { added, removed } => {
                    TerminalLineChanges::Text { added, removed }
                }
                GitLineChanges::Binary => TerminalLineChanges::Binary,
            },
        })
        .collect::<Vec<_>>();
    shown.sort_by(|left, right| compare_path_tree_order(&left.path, &right.path));
    shown
}

/// Totals every file and lists the leading files that fit the caps and the budget, which already
/// holds the empty collection.
fn listed_changes(
    files: Vec<TerminalFileChange>,
    files_max: usize,
    budget: &mut OverviewBudget,
) -> Result<TerminalFileChanges, SnapshotError> {
    let mut totals = TerminalChangeTotals::default();
    for file in &files {
        totals.add(file.lines);
    }
    let mut listed = Vec::new();
    for file in files.into_iter().take(files_max) {
        if !budget.admit(file.encoded_bytes_max()) {
            break;
        }
        listed.push(file);
    }
    TerminalFileChanges::try_new(listed, totals)
}

#[cfg(test)]
mod tests {
    use gtl_models::{diffs::DiffLineCount, git::GitRange};
    use gtl_wire::terminal_diff::overview::OVERVIEW_BYTES_MAX;

    use super::*;
    use crate::{
        diffs::read_terminal_overview,
        utils::{
            FakeGitClient, SavedExtensionFilters, SavedRepositoryPreferences, diffs::commit_with,
            hiding_extensions, repository_relative_path,
        },
    };

    const ROOT: &str = "//fixture.invalid/repositories/example";

    fn change(path: &str, kind: GitFileChangeKind, added: u64) -> GitFileChange {
        GitFileChange {
            path: repository_relative_path(path),
            kind,
            lines: GitLineChanges::Text {
                added: DiffLineCount::new(added),
                removed: DiffLineCount::new(1),
            },
        }
    }

    fn client(commits: usize, files: usize) -> FakeGitClient {
        let commit_changes = (0..commits)
            .map(|index| GitCommitChanges {
                commit: commit_with(&format!("{index:040x}"), &format!("Commit {index}"), &[]),
                files: (0..files)
                    .map(|file| {
                        change(
                            &format!("src/module_{file:04}.rs"),
                            GitFileChangeKind::Modified,
                            2,
                        )
                    })
                    .collect(),
            })
            .collect::<Vec<GitCommitChanges>>();
        FakeGitClient {
            top_level: Some(ROOT.into()),
            branch: "feature".into(),
            known_revs: vec!["base".into(), "HEAD".into()],
            commits: commit_changes
                .iter()
                .map(|commit| commit.commit.clone())
                .collect(),
            commit_changes,
            ..Default::default()
        }
    }

    fn read(
        git: &FakeGitClient,
        filters: &SavedRepositoryPreferences,
    ) -> Result<TerminalOverview, ReadTerminalOverviewError> {
        read_terminal_overview::execute(
            &ReadTerminalOverview {
                cwd: ROOT.into(),
                target: DiffTarget::Range {
                    range: GitRange::try_new("base..HEAD").unwrap(),
                    pinned: None,
                },
            },
            git,
            filters,
        )
    }

    #[test]
    fn long_comparisons_list_their_newest_commits_and_count_the_rest() {
        let overview = read(
            &client(OVERVIEW_COMMITS_MAX + 44, 300),
            &SavedRepositoryPreferences::default(),
        )
        .unwrap();

        let commits = overview.commits();
        assert_eq!(commits.listed().len(), OVERVIEW_COMMITS_MAX);
        assert_eq!(commits.count(), CommitCount::new(300));
        assert!(commits.is_truncated());
        assert_eq!(commits.listed()[0].summary().subject, "Commit 0");
        assert!(overview.encoded_bytes_max() <= OVERVIEW_BYTES_MAX);
        for commit in commits.listed() {
            let totals = commit.changes().totals();
            assert_eq!(totals.files.value(), 300);
            assert_eq!(totals.added, DiffLineCount::new(600));
            assert!(commit.changes().files().len() <= OVERVIEW_COMMIT_FILES_MAX);
        }
        assert_eq!(
            commits.listed()[0].changes().files().len(),
            OVERVIEW_COMMIT_FILES_MAX
        );
        assert_eq!(commits.listed().last().unwrap().changes().files(), []);
    }

    #[test]
    fn files_follow_the_extension_filter_and_tree_order_and_copies_show_as_modified() {
        let mut git = client(1, 0);
        git.file_changes = vec![
            change(
                "z.rs",
                GitFileChangeKind::Copied {
                    from: repository_relative_path("a.rs"),
                },
                1,
            ),
            change("Cargo.lock", GitFileChangeKind::Modified, 9),
            change(
                "dir/new.rs",
                GitFileChangeKind::Renamed {
                    from: repository_relative_path("old.rs"),
                },
                3,
            ),
        ];
        let filters = SavedRepositoryPreferences::from(SavedExtensionFilters::new([(
            crate::utils::repository_root(ROOT),
            hiding_extensions(&["lock"]),
        )]));

        let overview = read(&git, &filters).unwrap();

        let files = overview
            .changes()
            .files()
            .iter()
            .map(|file| (file.path.to_string_lossy().into_owned(), file.kind.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            files,
            [
                (
                    "dir/new.rs".to_owned(),
                    TerminalFileChangeKind::Renamed {
                        from: repository_relative_path("old.rs")
                    }
                ),
                ("z.rs".to_owned(), TerminalFileChangeKind::Modified),
            ]
        );
        assert_eq!(overview.changes().totals().added, DiffLineCount::new(4));
        assert_eq!(
            overview.working_tree(),
            &TerminalWorkingTree::Dirty(overview.changes().clone())
        );
        assert!(
            overview.title().ends_with(" · feature · base..HEAD"),
            "{}",
            overview.title()
        );

        git.file_changes = vec![change("Cargo.lock", GitFileChangeKind::Modified, 9)];
        assert_eq!(
            read(&git, &filters).unwrap().working_tree(),
            &TerminalWorkingTree::Clean
        );
    }
}
