//! Which projects Home's Branches section gives a row, and what each row shows, from the git
//! module's branch state.

use std::collections::BTreeSet;

use gtl_models::{
    git::{AheadBehind, GitHead, RemoteName},
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, ProjectBranchesSnapshot, ProjectCheckout, RemoteBranch,
            RemoteDivergence,
        },
        catalogue::ProjectId,
    },
    repository::status::StatusChanges,
};

/// A remote as the rows name it: GitHub for `origin`, another box by its remote's name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RemoteLabel {
    GitHub,
    OtherBox(String),
}

impl RemoteLabel {
    fn new(remote: &RemoteName) -> Self {
        if *remote == RemoteName::origin() {
            Self::GitHub
        } else {
            Self::OtherBox(remote.to_string())
        }
    }
}

/// One fact about a branch that needs a look.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BranchMark {
    /// Uncommitted files, changed and new together.
    Changes(u64),
    ChangesUnknown,
    /// Commits the branch has that the remote lacks, and the other way round, as of the
    /// remote's last fetch.
    Diverged {
        remote: RemoteLabel,
        ahead: u64,
        behind: u64,
    },
    NotOnRemote(RemoteLabel),
    RemoteUnknown(RemoteLabel),
}

/// What a checkout or worktree has checked out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum BranchHead {
    Branch(String),
    Detached,
    Unreadable,
}

/// A linked worktree with work in it, such as an agent's task branch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WorktreeLine {
    pub(crate) head: BranchHead,
    /// The local branch it is compared with.
    pub(crate) comparison: String,
    /// Commits ahead of and behind the comparison; absent when they could not be read.
    pub(crate) divergence: Option<(u64, u64)>,
    pub(crate) changes: Option<BranchMark>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BranchRow {
    pub(crate) project: ProjectId,
    pub(crate) name: String,
    pub(crate) head: BranchHead,
    pub(crate) marks: Vec<BranchMark>,
    /// Whether Push can send the branch to GitHub without forcing.
    pub(crate) pushable: bool,
    pub(crate) pushing: bool,
    pub(crate) worktrees: Vec<WorktreeLine>,
}

/// The section's rows, in project ID order, and how many checkouts have nothing to see.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct BranchRows {
    pub(crate) rows: Vec<BranchRow>,
    pub(crate) up_to_date: usize,
}

impl BranchRows {
    /// A row for each checkout on this machine with something to see, or whose push is under
    /// way, so its row stays until the push ends.
    pub(crate) fn new(snapshot: &ProjectBranchesSnapshot, pushing: &BTreeSet<ProjectId>) -> Self {
        let mut rows = Self::default();
        for project in snapshot.projects() {
            let ProjectCheckout::Present {
                head,
                changes,
                linked,
            } = &project.checkout
            else {
                continue;
            };
            let pushing = pushing.contains(&project.id);
            if !project.checkout.needs_look() && !pushing {
                rows.up_to_date += 1;
                continue;
            }
            let mut marks: Vec<_> = changes_mark(*changes).into_iter().collect();
            let head_shown = match head {
                CheckoutHead::Branch { name, remotes } => {
                    marks.extend(
                        remotes
                            .iter()
                            .filter(|remote| remote.needs_look())
                            .map(remote_mark),
                    );
                    BranchHead::Branch(name.to_string())
                }
                CheckoutHead::Detached => BranchHead::Detached,
                CheckoutHead::Unavailable => BranchHead::Unreadable,
            };
            rows.rows.push(BranchRow {
                project: project.id.clone(),
                name: project.name.to_string(),
                head: head_shown,
                marks,
                pushable: head.pushable_to_origin(),
                pushing,
                worktrees: linked.as_ref().map_or_else(Vec::new, worktree_lines),
            });
        }
        rows
    }

    /// How many branches Push all has to offer.
    pub(crate) fn pushable_count(&self) -> usize {
        self.rows.iter().filter(|row| row.pushable).count()
    }
}

/// Such as `↑2`, `↓1` or `↑2 ↓1`.
pub(crate) fn divergence_label(ahead: u64, behind: u64) -> String {
    match (ahead, behind) {
        (0, behind) => format!("↓{behind}"),
        (ahead, 0) => format!("↑{ahead}"),
        (ahead, behind) => format!("↑{ahead} ↓{behind}"),
    }
}

fn changes_mark(changes: StatusChanges) -> Option<BranchMark> {
    match changes {
        StatusChanges::Clean => None,
        StatusChanges::Changed { tracked, untracked } => {
            Some(BranchMark::Changes(tracked.value() + untracked.value()))
        }
        StatusChanges::Unavailable => Some(BranchMark::ChangesUnknown),
    }
}

fn remote_mark(remote: &RemoteBranch) -> BranchMark {
    let label = RemoteLabel::new(&remote.remote);
    match remote.divergence {
        RemoteDivergence::Counted(AheadBehind { ahead, behind }) => BranchMark::Diverged {
            remote: label,
            ahead: ahead.into_inner(),
            behind: behind.into_inner(),
        },
        RemoteDivergence::Missing => BranchMark::NotOnRemote(label),
        RemoteDivergence::Unavailable => BranchMark::RemoteUnknown(label),
    }
}

fn worktree_lines(linked: &LinkedWorktrees) -> Vec<WorktreeLine> {
    linked
        .worktrees
        .iter()
        .map(|worktree| WorktreeLine {
            head: match &worktree.head {
                Some(GitHead::Branch(branch)) => BranchHead::Branch(branch.to_string()),
                Some(GitHead::Detached) => BranchHead::Detached,
                None => BranchHead::Unreadable,
            },
            comparison: linked.comparison.to_string(),
            divergence: worktree
                .divergence
                .map(|counts| (counts.ahead.into_inner(), counts.behind.into_inner())),
            changes: changes_mark(worktree.changes),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::{BranchName, CommitCount},
        paths::ProjectName,
        projects::branches::ProjectBranches,
        repository::PathCount,
    };

    use super::*;

    fn counted(ahead: u64, behind: u64) -> RemoteDivergence {
        RemoteDivergence::Counted(AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        })
    }

    fn project(id: &str, remotes: Vec<(&str, RemoteDivergence)>, changed: u64) -> ProjectBranches {
        ProjectBranches {
            id: ProjectId::try_new(id).unwrap(),
            name: ProjectName::try_new(id.to_lowercase()).unwrap(),
            checkout: ProjectCheckout::Present {
                head: CheckoutHead::Branch {
                    name: BranchName::try_new("main").unwrap(),
                    remotes: remotes
                        .into_iter()
                        .map(|(remote, divergence)| RemoteBranch {
                            remote: RemoteName::try_new(remote).unwrap(),
                            divergence,
                        })
                        .collect(),
                },
                changes: StatusChanges::from_counts(PathCount::new(changed), PathCount::new(0)),
                linked: None,
            },
        }
    }

    #[test]
    fn rows_show_what_needs_a_look_and_count_the_rest_as_up_to_date() {
        let snapshot = ProjectBranchesSnapshot::new(vec![
            project(
                "AB",
                vec![("origin", counted(2, 0)), ("gus", counted(0, 0))],
                3,
            ),
            project("CD", vec![("origin", counted(0, 0))], 0),
            ProjectBranches {
                id: ProjectId::try_new("EF").unwrap(),
                name: ProjectName::try_new("ef").unwrap(),
                checkout: ProjectCheckout::Absent,
            },
        ]);

        let rows = BranchRows::new(&snapshot, &BTreeSet::new());

        assert_eq!(rows.up_to_date, 1, "an absent checkout is not counted");
        assert_eq!(rows.rows.len(), 1);
        let row = &rows.rows[0];
        assert_eq!(row.head, BranchHead::Branch("main".to_owned()));
        assert_eq!(
            row.marks,
            [
                BranchMark::Changes(3),
                BranchMark::Diverged {
                    remote: RemoteLabel::GitHub,
                    ahead: 2,
                    behind: 0
                },
            ],
            "the box whose copy matches has no mark"
        );
        assert!(row.pushable);
        assert_eq!(rows.pushable_count(), 1);
    }

    #[test]
    fn a_branch_being_pushed_keeps_its_row_once_it_matches_github() {
        let snapshot =
            ProjectBranchesSnapshot::new(vec![project("AB", vec![("origin", counted(0, 0))], 0)]);
        let pushing = BTreeSet::from([ProjectId::try_new("AB").unwrap()]);

        let rows = BranchRows::new(&snapshot, &pushing);

        assert_eq!(rows.up_to_date, 0);
        assert!(rows.rows[0].pushing);
        assert_eq!(rows.pushable_count(), 0);
    }

    #[test]
    fn divergence_names_only_the_directions_that_differ() {
        assert_eq!(divergence_label(2, 0), "↑2");
        assert_eq!(divergence_label(0, 1), "↓1");
        assert_eq!(divergence_label(2, 1), "↑2 ↓1");
    }
}
