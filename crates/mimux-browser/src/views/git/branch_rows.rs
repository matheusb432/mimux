//! Which projects Home's Branches section gives a row, and what each row shows, from the git
//! module's branch state.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use gtl_models::{
    git::{AheadBehind, CommitCount, GitHead, RemoteName},
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, ProjectBranches, ProjectBranchesSnapshot,
            ProjectCheckout, RemoteBranch, RemoteDivergence,
        },
        catalogue::ProjectId,
    },
    repository::{
        status::StatusChanges,
        worktree_status::{BaseDivergence, UpstreamBranch, UpstreamDivergence},
    },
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
    /// Commits of a worktree's branch on no remote, while it has no upstream or its upstream is
    /// gone.
    LocalOnly(u64),
    UpstreamUnknown,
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
    /// What it is compared with: the branch checked out in the primary checkout, or the
    /// comparison branch when no primary checkout holds a commit.
    pub(crate) base: String,
    /// Commits ahead of and behind the base; absent when they could not be read.
    pub(crate) divergence: Option<(u64, u64)>,
    /// How it compares with its upstream, or its commits on no remote.
    pub(crate) upstream: Vec<BranchMark>,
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

/// Branches whose push to GitHub succeeded, each with the state the watch showed when it did.
/// Until the watch reports another state for the project, its rows show GitHub matching the
/// branch, as a push without forcing leaves it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PushedBranches(BTreeMap<ProjectId, ProjectBranches>);

impl PushedBranches {
    /// Records that the pushes of the projects `states` describe succeeded while `states` were
    /// the watch's latest reports of them.
    pub(crate) fn record(&mut self, states: impl IntoIterator<Item = ProjectBranches>) {
        self.0
            .extend(states.into_iter().map(|state| (state.id.clone(), state)));
    }

    /// Forgets each push whose project the watch has reported another state for since; true
    /// when it forgot any.
    pub(crate) fn forget_superseded(&mut self, snapshot: &ProjectBranchesSnapshot) -> bool {
        let recorded = self.0.len();
        self.0.retain(|id, recorded| {
            snapshot
                .projects()
                .iter()
                .any(|state| state.id == *id && state == recorded)
        });
        self.0.len() != recorded
    }

    /// `project` as GitHub has it after a recorded push that the watch has not reported since.
    fn applied_to<'state>(&self, project: &'state ProjectBranches) -> Cow<'state, ProjectBranches> {
        if self.0.get(&project.id) != Some(project) {
            return Cow::Borrowed(project);
        }
        let mut pushed = project.clone();
        if let ProjectCheckout::Present {
            head: CheckoutHead::Branch { remotes, .. },
            ..
        } = &mut pushed.checkout
        {
            for remote in remotes
                .iter_mut()
                .filter(|remote| remote.remote == RemoteName::origin())
            {
                remote.divergence = RemoteDivergence::Counted(AheadBehind {
                    ahead: CommitCount::new(0),
                    behind: CommitCount::new(0),
                });
            }
        }
        Cow::Owned(pushed)
    }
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
    pub(crate) fn new(
        snapshot: &ProjectBranchesSnapshot,
        pushing: &BTreeSet<ProjectId>,
        pushed: &PushedBranches,
    ) -> Self {
        let mut rows = Self::default();
        for project in snapshot.projects() {
            let project = pushed.applied_to(project);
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
            base: linked.base.label(),
            divergence: match worktree.base {
                BaseDivergence::Counted(counts) => {
                    Some((counts.ahead.into_inner(), counts.behind.into_inner()))
                }
                // Nothing to count against shows no counts, as an even count does.
                BaseDivergence::NoBase => Some((0, 0)),
                BaseDivergence::Unavailable => None,
            },
            upstream: upstream_marks(&worktree.upstream),
            changes: changes_mark(worktree.changes),
        })
        .collect()
}

fn upstream_marks(upstream: &UpstreamDivergence) -> Vec<BranchMark> {
    let local = |local_only: CommitCount| {
        (local_only != CommitCount::default())
            .then(|| BranchMark::LocalOnly(local_only.into_inner()))
    };
    match upstream {
        UpstreamDivergence::Tracked { counts, .. } if *counts == AheadBehind::default() => {
            Vec::new()
        }
        UpstreamDivergence::Tracked { upstream, counts } => vec![BranchMark::Diverged {
            remote: upstream_label(upstream),
            ahead: counts.ahead.into_inner(),
            behind: counts.behind.into_inner(),
        }],
        UpstreamDivergence::Gone {
            upstream,
            local_only,
        } => std::iter::once(BranchMark::NotOnRemote(upstream_label(upstream)))
            .chain(local(*local_only))
            .collect(),
        UpstreamDivergence::NoUpstream { local_only } => local(*local_only).into_iter().collect(),
        UpstreamDivergence::Unavailable => vec![BranchMark::UpstreamUnknown],
    }
}

/// GitHub or the other box for a remote upstream, or the branch's name for a local one.
fn upstream_label(upstream: &UpstreamBranch) -> RemoteLabel {
    upstream.remote.as_ref().map_or_else(
        || RemoteLabel::OtherBox(upstream.name.to_string()),
        RemoteLabel::new,
    )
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
            box_sync: None,
            box_sync_default: false,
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
                box_sync: None,
                box_sync_default: false,
                id: ProjectId::try_new("EF").unwrap(),
                name: ProjectName::try_new("ef").unwrap(),
                checkout: ProjectCheckout::Absent,
            },
        ]);

        let rows = BranchRows::new(&snapshot, &BTreeSet::new(), &PushedBranches::default());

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

        let rows = BranchRows::new(&snapshot, &pushing, &PushedBranches::default());

        assert_eq!(rows.up_to_date, 0);
        assert!(rows.rows[0].pushing);
        assert_eq!(rows.pushable_count(), 0);
    }

    #[test]
    fn a_pushed_branch_matches_github_until_the_watch_reports_it_again() {
        let before_push = ProjectBranchesSnapshot::new(vec![
            project(
                "AB",
                vec![("origin", counted(2, 0)), ("gus", counted(1, 0))],
                3,
            ),
            project("CD", vec![("origin", RemoteDivergence::Missing)], 0),
        ]);
        let mut pushed = PushedBranches::default();
        pushed.record([before_push.projects()[0].clone()]);

        let rows = BranchRows::new(&before_push, &BTreeSet::new(), &pushed);

        assert!(!rows.rows[0].pushable);
        assert_eq!(
            rows.rows[0].marks,
            [
                BranchMark::Changes(3),
                BranchMark::Diverged {
                    remote: RemoteLabel::OtherBox("gus".to_owned()),
                    ahead: 1,
                    behind: 0
                },
            ],
            "only GitHub caught up"
        );
        assert!(rows.rows[1].pushable, "another project's push is its own");

        let committed_again =
            ProjectBranchesSnapshot::new(vec![project("AB", vec![("origin", counted(3, 0))], 3)]);
        assert!(!pushed.forget_superseded(&before_push));
        assert!(pushed.forget_superseded(&committed_again));
        let rows = BranchRows::new(&committed_again, &BTreeSet::new(), &pushed);
        assert!(rows.rows[0].pushable, "the watch's newer state stands");
    }

    #[test]
    fn a_pushed_branch_with_nothing_else_to_see_counts_as_up_to_date() {
        let snapshot =
            ProjectBranchesSnapshot::new(vec![project("AB", vec![("origin", counted(2, 0))], 0)]);
        let mut pushed = PushedBranches::default();
        pushed.record(snapshot.projects().to_vec());

        let rows = BranchRows::new(&snapshot, &BTreeSet::new(), &pushed);

        assert_eq!(rows.rows, []);
        assert_eq!(rows.up_to_date, 1);
    }

    #[test]
    fn a_worktree_s_upstream_marks_count_unpushed_commits_or_commits_on_no_remote() {
        use gtl_models::git::GitRefName;
        let origin = UpstreamBranch {
            remote: Some(RemoteName::origin()),
            name: GitRefName::try_new("origin/feature").unwrap(),
        };
        let counts = |ahead, behind| AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        };
        assert_eq!(
            upstream_marks(&UpstreamDivergence::Tracked {
                upstream: origin.clone(),
                counts: counts(0, 0),
            }),
            []
        );
        assert_eq!(
            upstream_marks(&UpstreamDivergence::Tracked {
                upstream: origin.clone(),
                counts: counts(2, 1),
            }),
            [BranchMark::Diverged {
                remote: RemoteLabel::GitHub,
                ahead: 2,
                behind: 1,
            }]
        );
        assert_eq!(
            upstream_marks(&UpstreamDivergence::Gone {
                upstream: origin,
                local_only: CommitCount::new(3),
            }),
            [
                BranchMark::NotOnRemote(RemoteLabel::GitHub),
                BranchMark::LocalOnly(3)
            ]
        );
        assert_eq!(
            upstream_marks(&UpstreamDivergence::NoUpstream {
                local_only: CommitCount::new(0),
            }),
            []
        );
        assert_eq!(
            upstream_marks(&UpstreamDivergence::Unavailable),
            [BranchMark::UpstreamUnknown]
        );
    }

    #[test]
    fn divergence_names_only_the_directions_that_differ() {
        assert_eq!(divergence_label(2, 0), "↑2");
        assert_eq!(divergence_label(0, 1), "↓1");
        assert_eq!(divergence_label(2, 1), "↑2 ↓1");
    }
}
