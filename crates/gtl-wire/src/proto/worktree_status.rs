use gtl_models::{
    diffs::CommitId,
    git::{AheadBehind, BranchName, CommitCount, GitHead, GitRefName, RemoteName},
    paths::RepositoryRoot,
    repository::worktree_status::{
        BaseDivergence, PrimaryComparison, UpstreamBranch, UpstreamDivergence, WorktreeBase,
        WorktreeStatus, WorktreeStatuses,
    },
};

use super::{
    comparison_ref::{decode_comparison_ref, encode_comparison_ref},
    repository_status::{decode_changes, encode_changes},
};
use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message holds an invalid worktree status")]
pub struct WorktreeStatusCodecError;

#[must_use]
pub fn encode_statuses(statuses: &WorktreeStatuses) -> v1::GetWorktreeStatusesResponse {
    v1::GetWorktreeStatusesResponse {
        base: Some(encode_base(statuses.base())),
        primary_comparison: encode_primary_comparison(statuses.primary_comparison()),
        worktrees: statuses.worktrees().iter().map(encode_status).collect(),
    }
}

fn encode_primary_comparison(
    comparison: &PrimaryComparison,
) -> Option<v1::get_worktree_statuses_response::PrimaryComparison> {
    use v1::get_worktree_statuses_response;
    match comparison {
        PrimaryComparison::Unregistered => None,
        PrimaryComparison::Branch(reference) => Some(
            get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonRef(
                encode_comparison_ref(reference),
            ),
        ),
        PrimaryComparison::Missing(branch) => Some(
            get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonMissing(
                branch.to_string(),
            ),
        ),
    }
}

fn decode_primary_comparison(
    comparison: Option<v1::get_worktree_statuses_response::PrimaryComparison>,
) -> Result<PrimaryComparison, WorktreeStatusCodecError> {
    use v1::get_worktree_statuses_response;
    let branch = |name: String| BranchName::try_new(name).map_err(|_| WorktreeStatusCodecError);
    Ok(match comparison {
        None => PrimaryComparison::Unregistered,
        Some(get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonRef(
            reference,
        )) => PrimaryComparison::Branch(
            decode_comparison_ref(reference).ok_or(WorktreeStatusCodecError)?,
        ),
        Some(get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonMissing(name)) => {
            PrimaryComparison::Missing(branch(name)?)
        }
    })
}

pub fn decode_statuses(
    response: v1::GetWorktreeStatusesResponse,
) -> Result<WorktreeStatuses, WorktreeStatusCodecError> {
    let base = decode_base(response.base.ok_or(WorktreeStatusCodecError)?)?;
    let primary_comparison = decode_primary_comparison(response.primary_comparison)?;
    let worktrees = response
        .worktrees
        .into_iter()
        .map(decode_status)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(WorktreeStatuses::new(base, primary_comparison, worktrees))
}

#[must_use]
pub fn encode_base(base: &WorktreeBase) -> v1::WorktreeBase {
    use v1::worktree_base::Base;
    v1::WorktreeBase {
        base: Some(match base {
            WorktreeBase::Branch { primary, branch } => {
                Base::PrimaryBranch(v1::WorktreePrimaryBranch {
                    primary: primary.to_string(),
                    branch: branch.to_string(),
                })
            }
            WorktreeBase::Detached { primary, commit } => {
                Base::PrimaryDetached(v1::WorktreePrimaryDetached {
                    primary: primary.to_string(),
                    commit: commit.to_string(),
                })
            }
            WorktreeBase::Comparison { reference } => {
                Base::ComparisonRef(encode_comparison_ref(reference))
            }
            WorktreeBase::MissingComparison { branch } => {
                Base::MissingComparison(branch.to_string())
            }
        }),
    }
}

pub fn decode_base(base: v1::WorktreeBase) -> Result<WorktreeBase, WorktreeStatusCodecError> {
    use v1::worktree_base::Base;
    let root =
        |path: String| RepositoryRoot::try_new(path.into()).map_err(|_| WorktreeStatusCodecError);
    let branch = |name: String| BranchName::try_new(name).map_err(|_| WorktreeStatusCodecError);
    Ok(match base.base.ok_or(WorktreeStatusCodecError)? {
        Base::PrimaryBranch(base) => WorktreeBase::Branch {
            primary: root(base.primary)?,
            branch: branch(base.branch)?,
        },
        Base::PrimaryDetached(base) => WorktreeBase::Detached {
            primary: root(base.primary)?,
            commit: CommitId::try_new(base.commit).map_err(|_| WorktreeStatusCodecError)?,
        },
        Base::ComparisonRef(reference) => WorktreeBase::Comparison {
            reference: decode_comparison_ref(reference).ok_or(WorktreeStatusCodecError)?,
        },
        Base::MissingComparison(name) => WorktreeBase::MissingComparison {
            branch: branch(name)?,
        },
    })
}

#[must_use]
pub fn encode_status(status: &WorktreeStatus) -> v1::WorktreeStatus {
    v1::WorktreeStatus {
        path: status.path.to_string(),
        head: status.head.as_ref().map(ToString::to_string),
        base: Some(encode_base_divergence(status.base)),
        upstream: Some(encode_upstream(&status.upstream)),
        changes: Some(encode_changes(status.changes)),
    }
}

pub fn decode_status(
    status: v1::WorktreeStatus,
) -> Result<WorktreeStatus, WorktreeStatusCodecError> {
    Ok(WorktreeStatus {
        path: RepositoryRoot::try_new(status.path.into()).map_err(|_| WorktreeStatusCodecError)?,
        head: status
            .head
            .map(GitHead::try_from)
            .transpose()
            .map_err(|_| WorktreeStatusCodecError)?,
        base: decode_base_divergence(status.base.ok_or(WorktreeStatusCodecError)?)?,
        upstream: decode_upstream(status.upstream.ok_or(WorktreeStatusCodecError)?)?,
        changes: decode_changes(status.changes.ok_or(WorktreeStatusCodecError)?)
            .map_err(|_| WorktreeStatusCodecError)?,
    })
}

const fn encode_counts(counts: AheadBehind) -> v1::WorktreeDivergence {
    v1::WorktreeDivergence {
        ahead: counts.ahead.into_inner(),
        behind: counts.behind.into_inner(),
    }
}

const fn decode_counts(counts: &v1::WorktreeDivergence) -> AheadBehind {
    AheadBehind {
        ahead: CommitCount::new(counts.ahead),
        behind: CommitCount::new(counts.behind),
    }
}

fn encode_base_divergence(base: BaseDivergence) -> v1::WorktreeBaseDivergence {
    use v1::worktree_base_divergence::Divergence;
    v1::WorktreeBaseDivergence {
        divergence: Some(match base {
            BaseDivergence::Counted(counts) => Divergence::Counted(encode_counts(counts)),
            BaseDivergence::NoBase => Divergence::NoBase(v1::Empty {}),
            BaseDivergence::Unavailable => Divergence::Unavailable(v1::Empty {}),
        }),
    }
}

fn decode_base_divergence(
    base: v1::WorktreeBaseDivergence,
) -> Result<BaseDivergence, WorktreeStatusCodecError> {
    use v1::worktree_base_divergence::Divergence;
    Ok(match base.divergence.ok_or(WorktreeStatusCodecError)? {
        Divergence::Counted(counts) => BaseDivergence::Counted(decode_counts(&counts)),
        Divergence::NoBase(_) => BaseDivergence::NoBase,
        Divergence::Unavailable(_) => BaseDivergence::Unavailable,
    })
}

fn encode_upstream_branch(branch: &UpstreamBranch) -> v1::WorktreeUpstreamBranch {
    v1::WorktreeUpstreamBranch {
        remote: branch.remote.as_ref().map(ToString::to_string),
        name: branch.name.to_string(),
    }
}

fn decode_upstream_branch(
    branch: Option<v1::WorktreeUpstreamBranch>,
) -> Result<UpstreamBranch, WorktreeStatusCodecError> {
    let branch = branch.ok_or(WorktreeStatusCodecError)?;
    Ok(UpstreamBranch {
        remote: branch
            .remote
            .map(RemoteName::try_new)
            .transpose()
            .map_err(|_| WorktreeStatusCodecError)?,
        name: GitRefName::try_new(branch.name).map_err(|_| WorktreeStatusCodecError)?,
    })
}

fn encode_upstream(upstream: &UpstreamDivergence) -> v1::WorktreeUpstream {
    use v1::worktree_upstream::State;
    v1::WorktreeUpstream {
        state: Some(match upstream {
            UpstreamDivergence::Tracked { upstream, counts } => {
                State::Tracked(v1::WorktreeTrackedUpstream {
                    branch: Some(encode_upstream_branch(upstream)),
                    counts: Some(encode_counts(*counts)),
                })
            }
            UpstreamDivergence::Gone {
                upstream,
                local_only,
            } => State::Gone(v1::WorktreeGoneUpstream {
                branch: Some(encode_upstream_branch(upstream)),
                local_only: local_only.into_inner(),
            }),
            UpstreamDivergence::NoUpstream { local_only } => {
                State::NoUpstream(v1::WorktreeNoUpstream {
                    local_only: local_only.into_inner(),
                })
            }
            UpstreamDivergence::Unavailable => State::Unavailable(v1::Empty {}),
        }),
    }
}

fn decode_upstream(
    upstream: v1::WorktreeUpstream,
) -> Result<UpstreamDivergence, WorktreeStatusCodecError> {
    use v1::worktree_upstream::State;
    Ok(match upstream.state.ok_or(WorktreeStatusCodecError)? {
        State::Tracked(tracked) => UpstreamDivergence::Tracked {
            upstream: decode_upstream_branch(tracked.branch)?,
            counts: decode_counts(&tracked.counts.ok_or(WorktreeStatusCodecError)?),
        },
        State::Gone(gone) => UpstreamDivergence::Gone {
            upstream: decode_upstream_branch(gone.branch)?,
            local_only: CommitCount::new(gone.local_only),
        },
        State::NoUpstream(none) => UpstreamDivergence::NoUpstream {
            local_only: CommitCount::new(none.local_only),
        },
        State::Unavailable(_) => UpstreamDivergence::Unavailable,
    })
}

#[cfg(test)]
mod tests {
    use gtl_models::repository::status::StatusChanges;
    use v1::get_worktree_statuses_response;

    use super::*;

    fn counted(ahead: u64, behind: u64) -> v1::WorktreeDivergence {
        v1::WorktreeDivergence { ahead, behind }
    }

    fn status(path: &str, upstream: v1::worktree_upstream::State) -> v1::WorktreeStatus {
        v1::WorktreeStatus {
            path: format!("//fixture.invalid/repositories/{path}"),
            head: Some(path.into()),
            base: Some(v1::WorktreeBaseDivergence {
                divergence: Some(v1::worktree_base_divergence::Divergence::Counted(counted(
                    2, 1,
                ))),
            }),
            upstream: Some(v1::WorktreeUpstream {
                state: Some(upstream),
            }),
            changes: Some(encode_changes(StatusChanges::Clean)),
        }
    }

    fn response() -> v1::GetWorktreeStatusesResponse {
        use v1::worktree_upstream::State;
        let branch = |remote: Option<&str>, name: &str| v1::WorktreeUpstreamBranch {
            remote: remote.map(Into::into),
            name: name.into(),
        };
        v1::GetWorktreeStatusesResponse {
            base: Some(v1::WorktreeBase {
                base: Some(v1::worktree_base::Base::PrimaryBranch(
                    v1::WorktreePrimaryBranch {
                        primary: "//fixture.invalid/repositories/primary".into(),
                        branch: "main".into(),
                    },
                )),
            }),
            primary_comparison: Some(
                get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonRef(
                    v1::ComparisonRef {
                        branch: "main".into(),
                        remote: Some("origin".into()),
                    },
                ),
            ),
            worktrees: vec![
                status(
                    "primary",
                    State::Tracked(v1::WorktreeTrackedUpstream {
                        branch: Some(branch(Some("origin"), "origin/main")),
                        counts: Some(counted(0, 3)),
                    }),
                ),
                status(
                    "gone",
                    State::Gone(v1::WorktreeGoneUpstream {
                        branch: Some(branch(None, "trunk")),
                        local_only: 4,
                    }),
                ),
                status(
                    "local",
                    State::NoUpstream(v1::WorktreeNoUpstream { local_only: 1 }),
                ),
                status("unread", State::Unavailable(v1::Empty {})),
            ],
        }
    }

    #[test]
    fn preserves_bases_counts_upstreams_and_explicitly_unavailable_facts() {
        let original = response();
        assert_eq!(
            encode_statuses(&decode_statuses(original.clone()).unwrap()),
            original
        );
        let mut unavailable = original;
        unavailable.base = Some(v1::WorktreeBase {
            base: Some(v1::worktree_base::Base::PrimaryDetached(
                v1::WorktreePrimaryDetached {
                    primary: "//fixture.invalid/repositories/primary".into(),
                    commit: "1234567890123456789012345678901234567890".into(),
                },
            )),
        });
        unavailable.primary_comparison = None;
        unavailable.worktrees[0].head = None;
        unavailable.worktrees[0].base = Some(v1::WorktreeBaseDivergence {
            divergence: Some(v1::worktree_base_divergence::Divergence::NoBase(
                v1::Empty {},
            )),
        });
        unavailable.worktrees[1].base = Some(v1::WorktreeBaseDivergence {
            divergence: Some(v1::worktree_base_divergence::Divergence::Unavailable(
                v1::Empty {},
            )),
        });
        unavailable.worktrees[1].changes = Some(encode_changes(StatusChanges::Unavailable));
        assert_eq!(
            encode_statuses(&decode_statuses(unavailable.clone()).unwrap()),
            unavailable
        );
        let mut missing = response();
        missing.base = Some(v1::WorktreeBase {
            base: Some(v1::worktree_base::Base::MissingComparison("main".into())),
        });
        missing.primary_comparison = Some(
            get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonMissing(
                "main".into(),
            ),
        );
        let decoded = decode_statuses(missing).unwrap();
        assert_eq!(
            decoded.base(),
            &WorktreeBase::MissingComparison {
                branch: BranchName::main()
            }
        );
        assert_eq!(
            decoded.primary_comparison(),
            &PrimaryComparison::Missing(BranchName::main())
        );
        assert_eq!(decode_statuses(encode_statuses(&decoded)).unwrap(), decoded);
    }

    #[test]
    fn rejects_invalid_paths_heads_and_missing_required_facts() {
        type Corruption = fn(&mut v1::GetWorktreeStatusesResponse);
        let corruptions: [Corruption; 10] = [
            |response| response.base = None,
            |response| response.base = Some(v1::WorktreeBase { base: None }),
            |response| {
                response.base = Some(v1::WorktreeBase {
                    base: Some(v1::worktree_base::Base::MissingComparison(String::new())),
                });
            },
            |response| {
                response.primary_comparison = Some(
                    get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonRef(
                        v1::ComparisonRef {
                            branch: " ".into(),
                            remote: None,
                        },
                    ),
                );
            },
            |response| {
                response.primary_comparison = Some(
                    get_worktree_statuses_response::PrimaryComparison::PrimaryComparisonMissing(
                        String::new(),
                    ),
                );
            },
            |response| response.worktrees[0].path = "relative".into(),
            |response| response.worktrees[0].head = Some(String::new()),
            |response| response.worktrees[0].base = None,
            |response| response.worktrees[0].upstream = None,
            |response| response.worktrees[0].changes = None,
        ];
        for corrupt in corruptions {
            let mut invalid = response();
            corrupt(&mut invalid);
            assert!(decode_statuses(invalid).is_err());
        }
    }
}
