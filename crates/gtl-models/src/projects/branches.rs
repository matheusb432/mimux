//! Each project's branch state: its checkout's branch, uncommitted changes, divergence from the
//! remotes it is compared with, and its linked worktrees.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    git::{AheadBehind, BranchName, CommitCount, GitObjectId, RemoteName, TagName},
    paths::ProjectName,
    projects::catalogue::ProjectId,
    repository::{
        status::StatusChanges,
        worktree_status::{WorktreeBase, WorktreeStatus},
    },
};

/// A branch's place relative to one remote's copy of it, as that remote's last fetch recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteDivergence {
    /// The remote held no branch of this name when it was last fetched.
    Missing,
    Counted(AheadBehind),
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBranch {
    pub remote: RemoteName,
    pub divergence: RemoteDivergence,
}

impl RemoteBranch {
    /// Whether the comparison says something to see, rather than that both copies match.
    #[must_use]
    pub fn needs_look(&self) -> bool {
        !matches!(
            self.divergence,
            RemoteDivergence::Counted(AheadBehind { ahead, behind })
                if ahead.into_inner() == 0 && behind.into_inner() == 0
        )
    }
}

/// What a checkout has checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutHead {
    Unavailable,
    Detached,
    Branch {
        name: BranchName,
        /// One per configured remote among those compared, in comparison order.
        remotes: Vec<RemoteBranch>,
    },
}

impl CheckoutHead {
    /// Whether pushing the branch to `origin` sends commits without forcing: `origin` lacks
    /// commits the branch has and has none it lacks, or lacks the branch.
    #[must_use]
    pub fn pushable_to_origin(&self) -> bool {
        let Self::Branch { remotes, .. } = self else {
            return false;
        };
        remotes.iter().any(|remote| {
            remote.remote == RemoteName::origin()
                && match remote.divergence {
                    RemoteDivergence::Counted(AheadBehind { ahead, behind }) => {
                        ahead.into_inner() > 0 && behind.into_inner() == 0
                    }
                    RemoteDivergence::Missing => true,
                    RemoteDivergence::Unavailable => false,
                }
        })
    }
}

/// What the box sync does with a checkout's branch for one peer remote, the remote named after
/// another box, as that remote's last fetch recorded it. Each box only fast-forwards its own
/// checkouts, so a branch that is ahead is left for the peer to pull.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerSync {
    /// Both copies match, the peer lacks the branch, the branch is only ahead, or the counts
    /// could not be read.
    Idle,
    /// The branch is only behind and the checkout has no uncommitted change.
    FastForward { behind: CommitCount },
    /// The branch is only behind, but the checkout has uncommitted changes, tracked or
    /// untracked, or its changes could not be read.
    HeldByChanges { behind: CommitCount },
    /// Each copy has commits the other lacks.
    HeldByDivergence {
        ahead: CommitCount,
        behind: CommitCount,
    },
}

impl PeerSync {
    /// Decides what the sync does with a branch at `divergence` from a peer's copy, in a checkout
    /// with `changes`.
    #[must_use]
    pub fn decide(divergence: RemoteDivergence, changes: StatusChanges) -> Self {
        let RemoteDivergence::Counted(AheadBehind { ahead, behind }) = divergence else {
            return Self::Idle;
        };
        match (ahead.into_inner(), behind.into_inner(), changes) {
            (_, 0, _) => Self::Idle,
            (0, _, StatusChanges::Clean) => Self::FastForward { behind },
            (0, _, StatusChanges::Changed { .. } | StatusChanges::Unavailable) => {
                Self::HeldByChanges { behind }
            }
            _ => Self::HeldByDivergence { ahead, behind },
        }
    }

    /// Whether the sync holds the checkout back, which the checkout's owner resolves.
    #[must_use]
    pub const fn is_held(self) -> bool {
        matches!(
            self,
            Self::HeldByChanges { .. } | Self::HeldByDivergence { .. }
        )
    }
}

/// One peer remote's [`PeerSync`] for a checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemotePeerSync {
    pub remote: RemoteName,
    pub sync: PeerSync,
}

/// A checkout's branch tips and tag names: a peer's own, as the box sync's probe lists them, or
/// this box's record of that peer's, as its fetches from the peer left it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutRefs {
    pub branches: BTreeMap<BranchName, GitObjectId>,
    pub tags: BTreeSet<TagName>,
}

impl CheckoutRefs {
    /// Whether a fetch from the peer whose own refs are `peer` would change these, this box's
    /// record of them: the peer holds a branch at a tip, or a tag by a name, that the record
    /// lacks. What only the record holds does not count, since a fetch removes no branch or tag,
    /// and neither does a tag the peer moved, since a fetch keeps this box's.
    #[must_use]
    pub fn lacks_any_of(&self, peer: &Self) -> bool {
        peer.branches
            .iter()
            .any(|(branch, tip)| self.branches.get(branch) != Some(tip))
            || !peer.tags.is_subset(&self.tags)
    }
}

/// The linked worktrees with work in them, each compared with the base and its upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktrees {
    pub base: WorktreeBase,
    pub worktrees: Vec<WorktreeStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectCheckout {
    /// The project's directory holds no repository on this machine.
    Absent,
    Present {
        head: CheckoutHead,
        changes: StatusChanges,
        /// Absent while the project has no linked worktree with work in it, or when they could
        /// not be read.
        linked: Option<LinkedWorktrees>,
    },
}

impl ProjectCheckout {
    /// Whether the checkout has something to see: uncommitted or unreadable changes, a head that
    /// is not a branch, a branch that differs from a remote's copy, or a linked worktree with
    /// work in it. An absent checkout has nothing to see on this machine.
    #[must_use]
    pub fn needs_look(&self) -> bool {
        let Self::Present {
            head,
            changes,
            linked,
        } = self
        else {
            return false;
        };
        let head_needs_look = match head {
            CheckoutHead::Branch { remotes, .. } => remotes.iter().any(RemoteBranch::needs_look),
            CheckoutHead::Detached | CheckoutHead::Unavailable => true,
        };
        *changes != StatusChanges::Clean
            || head_needs_look
            || linked
                .as_ref()
                .is_some_and(|linked| !linked.worktrees.is_empty())
    }
}

impl ProjectCheckout {
    /// What the box sync does with the checked-out branch for each compared remote other than
    /// `origin`, in comparison order. An absent checkout, or a head that is not a branch, has
    /// nothing to sync; linked worktrees are left alone.
    #[must_use]
    pub fn peer_syncs(&self) -> Vec<RemotePeerSync> {
        let Self::Present {
            head: CheckoutHead::Branch { remotes, .. },
            changes,
            ..
        } = self
        else {
            return Vec::new();
        };
        remotes
            .iter()
            .filter(|remote| remote.remote != RemoteName::origin())
            .map(|remote| RemotePeerSync {
                remote: remote.remote.clone(),
                sync: PeerSync::decide(remote.divergence, *changes),
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectBranches {
    pub id: ProjectId,
    pub name: ProjectName,
    pub checkout: ProjectCheckout,
    /// This machine's override. None inherits its configured default.
    pub box_sync: Option<bool>,
    pub box_sync_default: bool,
}

/// Every followed project's branch state, ordered by project ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectBranchesSnapshot(Vec<ProjectBranches>);

impl ProjectBranchesSnapshot {
    #[must_use]
    pub fn new(mut projects: Vec<ProjectBranches>) -> Self {
        projects.sort_by(|left, right| left.id.cmp(&right.id));
        projects.dedup_by(|right, left| left.id == right.id);
        Self(projects)
    }

    #[must_use]
    pub fn projects(&self) -> &[ProjectBranches] {
        &self.0
    }

    #[must_use]
    pub fn into_projects(self) -> Vec<ProjectBranches> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(name: &str, divergence: RemoteDivergence) -> RemoteBranch {
        RemoteBranch {
            remote: RemoteName::try_new(name).unwrap(),
            divergence,
        }
    }

    fn counted(ahead: u64, behind: u64) -> RemoteDivergence {
        RemoteDivergence::Counted(AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        })
    }

    fn on_branch(remotes: Vec<RemoteBranch>) -> ProjectCheckout {
        ProjectCheckout::Present {
            head: CheckoutHead::Branch {
                name: BranchName::try_new("main").unwrap(),
                remotes,
            },
            changes: StatusChanges::Clean,
            linked: None,
        }
    }

    #[test]
    fn a_clean_branch_matching_its_remotes_needs_no_look() {
        let checkout = on_branch(vec![
            remote("origin", counted(0, 0)),
            remote("gus", counted(0, 0)),
        ]);
        assert!(!checkout.needs_look());
        assert!(!ProjectCheckout::Absent.needs_look());
    }

    #[test]
    fn divergence_from_any_remote_or_a_head_off_a_branch_needs_a_look() {
        assert!(
            on_branch(vec![
                remote("origin", counted(0, 0)),
                remote("gus", counted(0, 2))
            ])
            .needs_look()
        );
        assert!(on_branch(vec![remote("origin", RemoteDivergence::Missing)]).needs_look());
        assert!(
            ProjectCheckout::Present {
                head: CheckoutHead::Detached,
                changes: StatusChanges::Clean,
                linked: None,
            }
            .needs_look()
        );
    }

    #[test]
    fn a_peer_copy_is_fast_forwarded_only_when_the_branch_is_only_behind_and_clean() {
        use crate::repository::PathCount;
        let changed = StatusChanges::Changed {
            tracked: PathCount::new(0),
            untracked: PathCount::new(1),
        };
        let count = CommitCount::new;
        let cases = [
            (counted(0, 0), StatusChanges::Clean, PeerSync::Idle),
            (counted(0, 0), changed, PeerSync::Idle),
            (counted(3, 0), changed, PeerSync::Idle),
            (
                RemoteDivergence::Missing,
                StatusChanges::Clean,
                PeerSync::Idle,
            ),
            (RemoteDivergence::Unavailable, changed, PeerSync::Idle),
            (
                counted(0, 2),
                StatusChanges::Clean,
                PeerSync::FastForward { behind: count(2) },
            ),
            (
                counted(0, 2),
                changed,
                PeerSync::HeldByChanges { behind: count(2) },
            ),
            (
                counted(0, 2),
                StatusChanges::Unavailable,
                PeerSync::HeldByChanges { behind: count(2) },
            ),
            (
                counted(1, 2),
                StatusChanges::Clean,
                PeerSync::HeldByDivergence {
                    ahead: count(1),
                    behind: count(2),
                },
            ),
            (
                counted(1, 2),
                changed,
                PeerSync::HeldByDivergence {
                    ahead: count(1),
                    behind: count(2),
                },
            ),
        ];
        for (divergence, changes, expected) in cases {
            assert_eq!(
                PeerSync::decide(divergence, changes),
                expected,
                "{divergence:?} with {changes:?}"
            );
        }
        assert!(PeerSync::HeldByChanges { behind: count(1) }.is_held());
        assert!(!PeerSync::FastForward { behind: count(1) }.is_held());
    }

    #[test]
    fn peer_syncs_cover_each_peer_remote_of_a_checked_out_branch_but_not_origin() {
        let checkout = on_branch(vec![
            remote("origin", counted(0, 4)),
            remote("tower", counted(0, 1)),
        ]);
        assert_eq!(
            checkout.peer_syncs(),
            vec![RemotePeerSync {
                remote: RemoteName::try_new("tower").unwrap(),
                sync: PeerSync::FastForward {
                    behind: CommitCount::new(1)
                },
            }]
        );
        let detached = ProjectCheckout::Present {
            head: CheckoutHead::Detached,
            changes: StatusChanges::Clean,
            linked: None,
        };
        assert_eq!(detached.peer_syncs(), Vec::new());
        assert_eq!(ProjectCheckout::Absent.peer_syncs(), Vec::new());
    }

    fn refs(branches: &[(&str, char)], tags: &[&str]) -> CheckoutRefs {
        CheckoutRefs {
            branches: branches
                .iter()
                .map(|(name, tip)| {
                    (
                        BranchName::try_new(*name).unwrap(),
                        GitObjectId::try_new(tip.to_string().repeat(40)).unwrap(),
                    )
                })
                .collect(),
            tags: tags
                .iter()
                .map(|name| TagName::try_new(*name).unwrap())
                .collect(),
        }
    }

    #[test]
    fn a_record_lacks_a_peers_refs_once_the_peer_moves_or_adds_a_branch_or_adds_a_tag() {
        let fetched = refs(
            &[("main", 'a'), ("deleted-on-the-peer", 'b')],
            &["v1", "only-here"],
        );
        for (peer, lacks) in [
            (refs(&[("main", 'a')], &["v1"]), false),
            (refs(&[], &[]), false),
            (refs(&[("main", 'c')], &["v1"]), true),
            (refs(&[("main", 'a'), ("task", 'a')], &["v1"]), true),
            (refs(&[("main", 'a')], &["v1", "v2"]), true),
        ] {
            assert_eq!(fetched.lacks_any_of(&peer), lacks, "{peer:?}");
        }
    }

    #[test]
    fn push_is_offered_only_when_origin_lacks_commits_and_has_none_the_branch_lacks() {
        let head = |divergence| CheckoutHead::Branch {
            name: BranchName::try_new("main").unwrap(),
            remotes: vec![remote("origin", divergence)],
        };
        assert!(head(counted(2, 0)).pushable_to_origin());
        assert!(head(RemoteDivergence::Missing).pushable_to_origin());
        assert!(!head(counted(2, 1)).pushable_to_origin());
        assert!(!head(counted(0, 0)).pushable_to_origin());
        assert!(!head(RemoteDivergence::Unavailable).pushable_to_origin());
        assert!(!CheckoutHead::Detached.pushable_to_origin());
    }
}
