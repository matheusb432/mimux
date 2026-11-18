use gtl_models::{
    git::{AheadBehind, BranchName, CommitCount, GitHead, RemoteName},
    paths::{ProjectName, RepositoryRoot},
    projects::{
        branches::{
            CheckoutHead, LinkedWorktrees, ProjectBranches, ProjectBranchesSnapshot,
            ProjectCheckout, RemoteBranch, RemoteDivergence,
        },
        catalogue::ProjectId,
    },
    repository::worktree_status::WorktreeStatus,
};

use super::repository_status::{decode_changes, encode_changes};
use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message holds an invalid project branch state")]
pub struct ProjectBranchesCodecError;

#[must_use]
pub fn encode_snapshot(snapshot: &ProjectBranchesSnapshot) -> v1::WatchProjectBranchesResponse {
    v1::WatchProjectBranchesResponse {
        projects: snapshot.projects().iter().map(encode_project).collect(),
    }
}

pub fn decode_snapshot(
    response: v1::WatchProjectBranchesResponse,
) -> Result<ProjectBranchesSnapshot, ProjectBranchesCodecError> {
    Ok(ProjectBranchesSnapshot::new(
        response
            .projects
            .into_iter()
            .map(decode_project)
            .collect::<Result<_, _>>()?,
    ))
}

fn encode_project(project: &ProjectBranches) -> v1::ProjectBranches {
    v1::ProjectBranches {
        project_id: project.id.to_string(),
        project_name: project.name.to_string(),
        checkout: Some(match &project.checkout {
            ProjectCheckout::Absent => {
                v1::project_branches::Checkout::Absent(v1::RepositoryAbsentStatus {})
            }
            ProjectCheckout::Present {
                head,
                changes,
                linked,
            } => v1::project_branches::Checkout::Present(v1::ProjectCheckout {
                head: Some(encode_head(head)),
                changes: Some(encode_changes(*changes)),
                linked: linked.as_ref().map(encode_linked),
            }),
        }),
    }
}

fn decode_project(
    project: v1::ProjectBranches,
) -> Result<ProjectBranches, ProjectBranchesCodecError> {
    let checkout = match project.checkout.ok_or(ProjectBranchesCodecError)? {
        v1::project_branches::Checkout::Absent(_) => ProjectCheckout::Absent,
        v1::project_branches::Checkout::Present(checkout) => ProjectCheckout::Present {
            head: decode_head(checkout.head.ok_or(ProjectBranchesCodecError)?)?,
            changes: decode_changes(checkout.changes.ok_or(ProjectBranchesCodecError)?)
                .map_err(|_| ProjectBranchesCodecError)?,
            linked: checkout.linked.map(decode_linked).transpose()?,
        },
    };
    Ok(ProjectBranches {
        id: ProjectId::try_new(project.project_id).map_err(|_| ProjectBranchesCodecError)?,
        name: ProjectName::try_new(project.project_name).map_err(|_| ProjectBranchesCodecError)?,
        checkout,
    })
}

fn encode_head(head: &CheckoutHead) -> v1::project_checkout::Head {
    match head {
        CheckoutHead::Unavailable => {
            v1::project_checkout::Head::Unavailable(v1::RepositoryStatusUnavailable {})
        }
        CheckoutHead::Detached => {
            v1::project_checkout::Head::Detached(v1::RepositoryStatusDetached {})
        }
        CheckoutHead::Branch { name, remotes } => {
            v1::project_checkout::Head::Branch(v1::CheckoutBranch {
                name: name.to_string(),
                remotes: remotes.iter().map(encode_remote).collect(),
            })
        }
    }
}

fn decode_head(
    head: v1::project_checkout::Head,
) -> Result<CheckoutHead, ProjectBranchesCodecError> {
    Ok(match head {
        v1::project_checkout::Head::Unavailable(_) => CheckoutHead::Unavailable,
        v1::project_checkout::Head::Detached(_) => CheckoutHead::Detached,
        v1::project_checkout::Head::Branch(branch) => CheckoutHead::Branch {
            name: BranchName::try_new(branch.name).map_err(|_| ProjectBranchesCodecError)?,
            remotes: branch
                .remotes
                .into_iter()
                .map(decode_remote)
                .collect::<Result<_, _>>()?,
        },
    })
}

fn encode_remote(remote: &RemoteBranch) -> v1::RemoteBranch {
    use v1::remote_branch::Divergence;
    v1::RemoteBranch {
        remote: remote.remote.to_string(),
        divergence: Some(match remote.divergence {
            RemoteDivergence::Missing => Divergence::Missing(v1::Empty {}),
            RemoteDivergence::Counted(counts) => Divergence::Counted(v1::WorktreeDivergence {
                ahead: counts.ahead.into_inner(),
                behind: counts.behind.into_inner(),
            }),
            RemoteDivergence::Unavailable => Divergence::Unavailable(v1::Empty {}),
        }),
    }
}

fn decode_remote(remote: v1::RemoteBranch) -> Result<RemoteBranch, ProjectBranchesCodecError> {
    use v1::remote_branch::Divergence;
    Ok(RemoteBranch {
        remote: RemoteName::try_new(remote.remote).map_err(|_| ProjectBranchesCodecError)?,
        divergence: match remote.divergence.ok_or(ProjectBranchesCodecError)? {
            Divergence::Missing(_) => RemoteDivergence::Missing,
            Divergence::Counted(counts) => RemoteDivergence::Counted(AheadBehind {
                ahead: CommitCount::new(counts.ahead),
                behind: CommitCount::new(counts.behind),
            }),
            Divergence::Unavailable(_) => RemoteDivergence::Unavailable,
        },
    })
}

fn encode_linked(linked: &LinkedWorktrees) -> v1::LinkedWorktrees {
    v1::LinkedWorktrees {
        comparison: linked.comparison.to_string(),
        worktrees: linked
            .worktrees
            .iter()
            .map(|status| v1::WorktreeStatus {
                path: status.path.to_string(),
                head: status.head.as_ref().map(ToString::to_string),
                divergence: status.divergence.map(|counts| v1::WorktreeDivergence {
                    ahead: counts.ahead.into_inner(),
                    behind: counts.behind.into_inner(),
                }),
                changes: Some(encode_changes(status.changes)),
            })
            .collect(),
    }
}

fn decode_linked(
    linked: v1::LinkedWorktrees,
) -> Result<LinkedWorktrees, ProjectBranchesCodecError> {
    Ok(LinkedWorktrees {
        comparison: BranchName::try_new(linked.comparison)
            .map_err(|_| ProjectBranchesCodecError)?,
        worktrees: linked
            .worktrees
            .into_iter()
            .map(|status| {
                Ok(WorktreeStatus {
                    path: RepositoryRoot::try_new(status.path.into())
                        .map_err(|_| ProjectBranchesCodecError)?,
                    head: status
                        .head
                        .map(GitHead::try_from)
                        .transpose()
                        .map_err(|_| ProjectBranchesCodecError)?,
                    divergence: status.divergence.map(|counts| AheadBehind {
                        ahead: CommitCount::new(counts.ahead),
                        behind: CommitCount::new(counts.behind),
                    }),
                    changes: decode_changes(status.changes.ok_or(ProjectBranchesCodecError)?)
                        .map_err(|_| ProjectBranchesCodecError)?,
                })
            })
            .collect::<Result<_, ProjectBranchesCodecError>>()?,
    })
}

#[cfg(test)]
mod tests {
    use gtl_models::repository::status::StatusChanges;

    use super::*;

    fn snapshot() -> ProjectBranchesSnapshot {
        let counts = |ahead, behind| AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        };
        ProjectBranchesSnapshot::new(vec![
            ProjectBranches {
                id: ProjectId::try_new("MUX".to_owned()).unwrap(),
                name: ProjectName::try_new("mimux".to_owned()).unwrap(),
                checkout: ProjectCheckout::Present {
                    head: CheckoutHead::Branch {
                        name: BranchName::try_new("main".to_owned()).unwrap(),
                        remotes: vec![
                            RemoteBranch {
                                remote: RemoteName::origin(),
                                divergence: RemoteDivergence::Counted(counts(3, 1)),
                            },
                            RemoteBranch {
                                remote: RemoteName::try_new("gus".to_owned()).unwrap(),
                                divergence: RemoteDivergence::Missing,
                            },
                        ],
                    },
                    changes: StatusChanges::Unavailable,
                    linked: Some(LinkedWorktrees {
                        comparison: BranchName::try_new("main".to_owned()).unwrap(),
                        worktrees: vec![WorktreeStatus {
                            path: RepositoryRoot::try_new(
                                "//fixture.invalid/repositories/feature".into(),
                            )
                            .unwrap(),
                            head: Some(GitHead::try_from("feature".to_owned()).unwrap()),
                            divergence: Some(counts(4, 0)),
                            changes: StatusChanges::Clean,
                        }],
                    }),
                },
            },
            ProjectBranches {
                id: ProjectId::try_new("LOOM".to_owned()).unwrap(),
                name: ProjectName::try_new("loom".to_owned()).unwrap(),
                checkout: ProjectCheckout::Absent,
            },
        ])
    }

    #[test]
    fn a_snapshot_survives_encoding() {
        let original = snapshot();
        assert_eq!(
            decode_snapshot(encode_snapshot(&original)).unwrap(),
            original
        );
    }

    #[test]
    fn a_project_without_its_checkout_or_a_remote_without_divergence_is_refused()
    -> Result<(), &'static str> {
        let mut response = encode_snapshot(&snapshot());
        response.projects[0].checkout = None;
        assert!(decode_snapshot(response).is_err());
        let mut response = encode_snapshot(&snapshot());
        let Some(v1::project_branches::Checkout::Present(checkout)) =
            response.projects[1].checkout.as_mut()
        else {
            return Err("the second project is present");
        };
        let Some(v1::project_checkout::Head::Branch(branch)) = checkout.head.as_mut() else {
            return Err("the checkout is on a branch");
        };
        branch.remotes[0].divergence = None;
        assert!(decode_snapshot(response).is_err());
        Ok(())
    }
}
