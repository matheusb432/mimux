use std::path::PathBuf;

use gtl_models::{
    diffs::DiffLineCount, git::CommitCount, paths::RepositoryRelativePath, repository::PathCount,
};

use crate::{
    terminal_diff::{
        SnapshotError,
        overview::{
            OVERVIEW_COMMITS_MAX, OVERVIEW_FILES_MAX, ReadTerminalOverview, TerminalChangeTotals,
            TerminalFileChange, TerminalFileChangeKind, TerminalFileChanges, TerminalLineChanges,
            TerminalOverview, TerminalOverviewCommit, TerminalOverviewCommits,
            TerminalOverviewParts, TerminalWorkingTree,
        },
    },
    v1,
    viewer::ViewerFileStatus,
};

#[must_use]
pub fn encode_read_terminal_overview(
    request: &ReadTerminalOverview,
) -> v1::ReadTerminalOverviewRequest {
    v1::ReadTerminalOverviewRequest {
        working_directory: request.working_directory.to_string_lossy().into_owned(),
        target: Some(crate::proto::diff_target::encode_diff_target(
            &request.target,
        )),
    }
}

#[must_use]
pub fn encode_overview(overview: &TerminalOverview) -> v1::ReadTerminalOverviewResponse {
    use v1::read_terminal_overview_response::WorkingTree;
    v1::ReadTerminalOverviewResponse {
        title: overview.title().to_owned(),
        notes: overview.notes().to_vec(),
        checkout: overview.checkout().map(super::encode_checkout),
        commits: overview
            .commits()
            .listed()
            .iter()
            .map(|commit| v1::TerminalOverviewCommit {
                commit: Some(super::encode_commit(commit.summary())),
                changes: Some(encode_file_changes(commit.changes())),
            })
            .collect(),
        commit_count: overview.commits().count().into_inner(),
        changes: Some(encode_file_changes(overview.changes())),
        working_tree: Some(match overview.working_tree() {
            TerminalWorkingTree::Clean => WorkingTree::Clean(v1::Empty {}),
            TerminalWorkingTree::Dirty(changes) => {
                WorkingTree::Uncommitted(encode_file_changes(changes))
            }
        }),
    }
}

pub fn decode_overview(
    response: v1::ReadTerminalOverviewResponse,
) -> Result<TerminalOverview, SnapshotError> {
    use v1::read_terminal_overview_response::WorkingTree;
    if response.commits.len() > OVERVIEW_COMMITS_MAX {
        return Err(SnapshotError::TooLarge);
    }
    let commits = response
        .commits
        .into_iter()
        .map(|commit| {
            TerminalOverviewCommit::try_new(
                super::decode_commit(commit.commit.ok_or(SnapshotError::Invalid)?)?,
                decode_file_changes(commit.changes.ok_or(SnapshotError::Invalid)?)?,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    TerminalOverview::try_new(TerminalOverviewParts {
        title: response.title,
        notes: response.notes,
        checkout: response.checkout.map(super::decode_checkout).transpose()?,
        commits: TerminalOverviewCommits::try_new(
            commits,
            CommitCount::new(response.commit_count),
        )?,
        changes: decode_file_changes(response.changes.ok_or(SnapshotError::Invalid)?)?,
        working_tree: match response.working_tree.ok_or(SnapshotError::Invalid)? {
            WorkingTree::Clean(_) => TerminalWorkingTree::Clean,
            WorkingTree::Uncommitted(changes) => {
                TerminalWorkingTree::Dirty(decode_file_changes(changes)?)
            }
        },
    })
}

fn encode_file_changes(changes: &TerminalFileChanges) -> v1::TerminalFileChanges {
    let totals = changes.totals();
    v1::TerminalFileChanges {
        files: changes.files().iter().map(encode_file_change).collect(),
        file_count: totals.files.value(),
        added: totals.added.value(),
        removed: totals.removed.value(),
    }
}

fn encode_file_change(file: &TerminalFileChange) -> v1::TerminalFileChange {
    use v1::terminal_file_change::Lines;
    v1::TerminalFileChange {
        path: file.path.to_string_lossy().into_owned(),
        status: crate::proto::viewer::encode_file_status(file.kind.status()),
        previous_path: file
            .kind
            .previous_path()
            .map(|path| path.to_string_lossy().into_owned()),
        lines: Some(match file.lines {
            TerminalLineChanges::Text { added, removed } => Lines::Text(v1::TerminalLineCounts {
                added: added.value(),
                removed: removed.value(),
            }),
            TerminalLineChanges::Binary => Lines::Binary(v1::Empty {}),
        }),
    }
}

fn decode_file_changes(
    changes: v1::TerminalFileChanges,
) -> Result<TerminalFileChanges, SnapshotError> {
    if changes.files.len() > OVERVIEW_FILES_MAX {
        return Err(SnapshotError::TooLarge);
    }
    TerminalFileChanges::try_new(
        changes
            .files
            .into_iter()
            .map(decode_file_change)
            .collect::<Result<_, _>>()?,
        TerminalChangeTotals {
            files: PathCount::new(changes.file_count),
            added: DiffLineCount::new(changes.added),
            removed: DiffLineCount::new(changes.removed),
        },
    )
}

fn decode_file_change(file: v1::TerminalFileChange) -> Result<TerminalFileChange, SnapshotError> {
    use v1::terminal_file_change::Lines;
    let status = crate::proto::viewer::decode_file_status(file.status)
        .map_err(|_| SnapshotError::Invalid)?;
    let kind = match (status, file.previous_path) {
        (ViewerFileStatus::Renamed, Some(from)) => TerminalFileChangeKind::Renamed {
            from: decode_path(from)?,
        },
        (ViewerFileStatus::Added, None) => TerminalFileChangeKind::Added,
        (ViewerFileStatus::Deleted, None) => TerminalFileChangeKind::Deleted,
        (ViewerFileStatus::Modified, None) => TerminalFileChangeKind::Modified,
        _ => return Err(SnapshotError::Invalid),
    };
    Ok(TerminalFileChange {
        path: decode_path(file.path)?,
        kind,
        lines: match file.lines.ok_or(SnapshotError::Invalid)? {
            Lines::Text(counts) => TerminalLineChanges::Text {
                added: DiffLineCount::new(counts.added),
                removed: DiffLineCount::new(counts.removed),
            },
            Lines::Binary(_) => TerminalLineChanges::Binary,
        },
    })
}

fn decode_path(path: String) -> Result<RepositoryRelativePath, SnapshotError> {
    RepositoryRelativePath::try_new(PathBuf::from(path)).map_err(|_| SnapshotError::Invalid)
}

#[cfg(test)]
mod tests {
    use prost::Message as _;

    use super::*;
    use crate::{
        terminal_diff::{TerminalCheckout, overview::OVERVIEW_BYTES_MAX},
        viewer::ViewerCommitSummary,
    };

    fn path(value: &str) -> RepositoryRelativePath {
        RepositoryRelativePath::try_new(value.into()).unwrap()
    }

    fn changes(files: Vec<TerminalFileChange>, file_count: u64) -> TerminalFileChanges {
        let mut totals = TerminalChangeTotals::default();
        for file in &files {
            totals.add(file.lines);
        }
        totals.files = PathCount::new(file_count);
        TerminalFileChanges::try_new(files, totals).unwrap()
    }

    fn overview() -> TerminalOverview {
        let renamed = TerminalFileChange {
            path: path("src/new.rs"),
            kind: TerminalFileChangeKind::Renamed {
                from: path("src/old.rs"),
            },
            lines: TerminalLineChanges::Text {
                added: DiffLineCount::new(3),
                removed: DiffLineCount::new(1),
            },
        };
        let binary = TerminalFileChange {
            path: path("image.png"),
            kind: TerminalFileChangeKind::Added,
            lines: TerminalLineChanges::Binary,
        };
        let commit = TerminalOverviewCommit::try_new(
            ViewerCommitSummary {
                id: "a".repeat(40).parse().unwrap(),
                subject: "Rename the parser".into(),
                body: "Body\n".into(),
                committed_at: "2026-10-06T12:00:00-03:00".try_into().unwrap(),
                is_merge: false,
            },
            changes(vec![renamed.clone()], 2),
        )
        .unwrap();
        TerminalOverview::try_new(TerminalOverviewParts {
            title: "example · main · 1 unpushed commit(s)".into(),
            notes: vec!["note".into()],
            checkout: Some(TerminalCheckout {
                repository: PathBuf::from("//fixture.invalid/repositories/example")
                    .try_into()
                    .unwrap(),
                branch: "main".to_owned().try_into().unwrap(),
            }),
            commits: TerminalOverviewCommits::try_new(vec![commit], CommitCount::new(3)).unwrap(),
            changes: changes(vec![renamed, binary.clone()], 2),
            working_tree: TerminalWorkingTree::Dirty(changes(vec![binary], 1)),
        })
        .unwrap()
    }

    #[test]
    fn the_overview_round_trips_with_its_truncation_and_working_tree() {
        let overview = overview();
        assert_eq!(decode_overview(encode_overview(&overview)), Ok(overview));
        let mut clean = encode_overview(&self::overview());
        clean.working_tree = Some(v1::read_terminal_overview_response::WorkingTree::Clean(
            v1::Empty {},
        ));
        assert_eq!(
            decode_overview(clean).unwrap().working_tree(),
            &TerminalWorkingTree::Clean
        );
    }

    #[test]
    fn decoding_rejects_missing_parts_and_inconsistent_renames() {
        let mut missing = encode_overview(&overview());
        missing.working_tree = None;
        assert_eq!(decode_overview(missing), Err(SnapshotError::Invalid));
        let mut missing = encode_overview(&overview());
        missing.changes = None;
        assert_eq!(decode_overview(missing), Err(SnapshotError::Invalid));
        let mut uncounted = encode_overview(&overview());
        uncounted.commit_count = 0;
        assert_eq!(decode_overview(uncounted), Err(SnapshotError::Invalid));
        let renamed = encode_overview(&overview()).commits[0]
            .changes
            .clone()
            .unwrap()
            .files[0]
            .clone();
        for file in [
            v1::TerminalFileChange {
                previous_path: None,
                ..renamed.clone()
            },
            v1::TerminalFileChange {
                status: v1::ViewerFileStatus::Modified as i32,
                ..renamed.clone()
            },
            v1::TerminalFileChange {
                lines: None,
                ..renamed.clone()
            },
            v1::TerminalFileChange {
                path: "../outside".into(),
                ..renamed
            },
        ] {
            assert_eq!(decode_file_change(file), Err(SnapshotError::Invalid));
        }
    }

    #[test]
    fn size_bounds_cover_the_encoded_overview() {
        let overview = overview();
        assert!(encode_overview(&overview).encoded_len() <= overview.encoded_bytes_max());
        let long = "x".repeat(300);
        let files = (0..OVERVIEW_FILES_MAX)
            .map(|index| TerminalFileChange {
                path: path(&format!("{long}/{index}")),
                kind: TerminalFileChangeKind::Renamed {
                    from: path(&format!("{index}/{long}")),
                },
                lines: TerminalLineChanges::Text {
                    added: DiffLineCount::new(u64::MAX / 4),
                    removed: DiffLineCount::new(u64::MAX / 4),
                },
            })
            .collect::<Vec<_>>();
        let file_count = files.len() as u64;
        let large = TerminalOverview::try_new(TerminalOverviewParts {
            changes: changes(files, file_count),
            ..overview.into_parts()
        })
        .unwrap();
        let encoded = encode_overview(&large).encoded_len();
        assert!(encoded <= large.encoded_bytes_max());
        assert!(large.encoded_bytes_max() <= OVERVIEW_BYTES_MAX);
    }
}
