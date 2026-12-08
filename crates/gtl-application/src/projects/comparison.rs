use gtl_models::{
    diffs::{CommitId, PinnedRange},
    failure::{Classification, Classified, ErrorClass, ProjectFailure},
    git::{GitRange, GitRevision, RemoteName},
    paths::RepositoryRoot,
    projects::comparison::{ComparisonBranch, ComparisonRef, describe_resolution},
};

use crate::ports::{GitClient, GitEffect, ProjectComparisonReader};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedComparison {
    Upstream {
        reference: GitRevision,
    },
    Branch {
        reference: ComparisonRef,
        tip: CommitId,
        ancestor: CommitId,
    },
}

impl ResolvedComparison {
    #[must_use]
    pub fn reference(&self) -> GitRevision {
        match self {
            Self::Upstream { reference } => reference.clone(),
            Self::Branch { reference, .. } => reference.revision(),
        }
    }

    /// Names the compared upstream or branch as a user writes it.
    #[must_use]
    pub fn name(&self) -> GitRevision {
        match self {
            Self::Upstream { reference } => reference.clone(),
            Self::Branch { reference, .. } => {
                GitRevision::try_new(reference.to_string()).unwrap_or_else(|_| reference.revision())
            }
        }
    }

    #[must_use]
    pub fn commit_range(&self) -> GitRange {
        GitRange::two_dot(&self.reference(), &GitRevision::head())
    }

    pub fn pin(&self, path: &RepositoryRoot, git: &impl GitClient) -> anyhow::Result<PinnedRange> {
        Ok(PinnedRange {
            base: match self {
                Self::Upstream { reference } => git.resolve_commit_id(path, reference)?,
                Self::Branch { ancestor, .. } => ancestor.clone(),
            },
            head: git.resolve_commit_id(path, &GitRevision::head())?,
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ComparisonError {
    #[error(
        "Comparison branch '{branch}' is missing in {path}, locally and on origin. Change the project's comparison branch in Projects."
    )]
    MissingBranch {
        path: RepositoryRoot,
        branch: ComparisonBranch,
        project: Option<RepositoryRoot>,
    },
    #[error("The repository at {path} has no commits to compare.")]
    Unborn { path: RepositoryRoot },
    #[error(
        "Comparison branch {} and HEAD have no common ancestor in {path}. Change the project's comparison branch in Projects.",
        describe_resolution(.branch, .reference)
    )]
    NoCommonAncestor {
        path: RepositoryRoot,
        branch: ComparisonBranch,
        /// What `branch` resolved to, boxed to keep comparison errors small.
        reference: Box<ComparisonRef>,
        project: Option<RepositoryRoot>,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

impl Classified for ComparisonError {
    fn classify(&self) -> Classification {
        let failure = match self {
            Self::MissingBranch {
                path,
                branch,
                project,
            } => ProjectFailure::ComparisonBranchMissing {
                path: path.clone(),
                branch: branch.clone(),
                project: project.clone(),
            },
            Self::Unborn { path } => ProjectFailure::RepositoryUnborn { path: path.clone() },
            Self::NoCommonAncestor {
                path,
                branch,
                reference,
                project,
            } => ProjectFailure::NoCommonAncestor {
                path: path.clone(),
                branch: branch.clone(),
                compared_with: reference.clone(),
                project: project.clone(),
            },
            Self::Unexpected(_) => return Classification::Private(ErrorClass::Internal),
        };
        Classification::Public(failure.into())
    }
}

impl ComparisonError {
    #[must_use]
    pub const fn is_unavailable(&self) -> bool {
        !matches!(self, Self::Unexpected(_))
    }
}

/// The comparison branch that applies to a repository and the project whose setting names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfiguredComparison {
    pub branch: ComparisonBranch,
    /// `None` when no catalogued project owns the repository, so the default applies.
    pub project: Option<RepositoryRoot>,
}

/// Reads the repository's own setting, then its primary worktree's, then the default.
pub fn configured_comparison(
    path: &RepositoryRoot,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> anyhow::Result<ConfiguredComparison> {
    if let Some(branch) = comparisons.comparison_branch(path)? {
        return Ok(ConfiguredComparison {
            branch,
            project: Some(path.clone()),
        });
    }
    let primary = git.primary_worktree(path)?;
    if primary != *path
        && let Some(branch) = comparisons.comparison_branch(&primary)?
    {
        return Ok(ConfiguredComparison {
            branch,
            project: Some(primary),
        });
    }
    Ok(ConfiguredComparison {
        branch: ComparisonBranch::default(),
        project: None,
    })
}

pub fn resolve(
    path: &RepositoryRoot,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<ResolvedComparison, ComparisonError> {
    if let GitEffect::Applied(reference) = git.upstream(path)? {
        return Ok(ResolvedComparison::Upstream {
            reference: GitRevision::from(&reference),
        });
    }
    resolve_local(path, git, comparisons)
}

pub(super) fn resolve_local(
    path: &RepositoryRoot,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<ResolvedComparison, ComparisonError> {
    let ConfiguredComparison { branch, project } = configured_comparison(path, git, comparisons)?;
    let Some(reference) = resolve_comparison_ref(path, &branch, git)? else {
        return Err(ComparisonError::MissingBranch {
            path: path.clone(),
            branch,
            project,
        });
    };
    if !git.revision_exists(path, &GitRevision::head())? {
        return Err(ComparisonError::Unborn { path: path.clone() });
    }
    let revision = reference.revision();
    let tip = git.resolve_commit_id(path, &revision)?;
    let ancestor = git
        .find_merge_base(path, &revision, &GitRevision::head())?
        .ok_or_else(|| ComparisonError::NoCommonAncestor {
            path: path.clone(),
            branch,
            reference: Box::new(reference.clone()),
            project,
        })?;
    Ok(ResolvedComparison::Branch {
        reference,
        tip,
        ancestor,
    })
}

/// The first branch the repository has among the local branch `branch` names, `origin`'s copy of
/// it, and `origin`'s default branch.
pub fn resolve_comparison_ref(
    path: &RepositoryRoot,
    branch: &ComparisonBranch,
    git: &impl GitClient,
) -> anyhow::Result<Option<ComparisonRef>> {
    let origin = RemoteName::origin();
    let local = ComparisonRef::Local(branch.branch_name());
    if git.revision_exists(path, &local.revision())? {
        return Ok(Some(local));
    }
    let copy = ComparisonRef::RemoteTracking {
        remote: origin.clone(),
        branch: branch.branch_name(),
    };
    if git.revision_exists(path, &copy.revision())? {
        return Ok(Some(copy));
    }
    let Some(default_branch) = git.remote_default_branch(path, &origin)? else {
        return Ok(None);
    };
    let default = ComparisonRef::RemoteTracking {
        remote: origin,
        branch: default_branch,
    };
    Ok(git
        .revision_exists(path, &default.revision())?
        .then_some(default))
}

/// The refs whose changes can change what [`resolve_comparison_ref`] returns for `branch`, apart
/// from the target of `origin`'s default-branch pointer.
#[must_use]
pub fn comparison_candidate_revisions(branch: &ComparisonBranch) -> [GitRevision; 3] {
    let origin = RemoteName::origin();
    [
        branch.revision(),
        GitRevision::remote_branch(&origin, &branch.branch_name()),
        GitRevision::remote_head(&origin),
    ]
}
