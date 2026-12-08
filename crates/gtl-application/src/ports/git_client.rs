use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use gtl_models::{
    diffs::{Commit, CommitId, DiffLineCount, ExtensionSelection},
    git::{
        AheadBehind, BranchName, CommitCount, GitConfigKey, GitDiffSpec, GitEffectMode, GitHead,
        GitObjectId, GitRange, GitRefName, GitRevision, RemoteName, RemoteUrl, TagName,
    },
    paths::{RepositoryRelativePath, RepositoryRoot},
    projects::branches::CheckoutRefs,
    repository::{PathCount, working_tree::CommitFile, worktree_status::UpstreamBranch},
    tags::Tag,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitDiffFormat {
    NamesOnly,
    Unified,
    FullContext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitDiffRequest {
    pub spec: GitDiffSpec,
    pub format: GitDiffFormat,
    pub paths: ExtensionSelection,
}

/// How Git's raw diff classified one changed path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitFileChangeKind {
    Added,
    Deleted,
    /// Content, mode, or type changes, and unmerged paths.
    Modified,
    Renamed {
        from: RepositoryRelativePath,
    },
    Copied {
        from: RepositoryRelativePath,
    },
}

/// Lines Git's numstat counted for one path; binary content has no line counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLineChanges {
    Text {
        added: DiffLineCount,
        removed: DiffLineCount,
    },
    Binary,
}

/// One changed path without its diff text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFileChange {
    pub path: RepositoryRelativePath,
    pub kind: GitFileChangeKind,
    pub lines: GitLineChanges,
}

/// A commit and its own changed paths against its first parent, or the empty tree for a root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitChanges {
    pub commit: Commit,
    pub files: Vec<GitFileChange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitEffect<T> {
    Applied(T),
    Rejected(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitReceipt {
    pub detail: String,
    pub id: CommitId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitPushReceipt {
    UpToDate { detail: String },
    Updated { detail: String },
}

impl GitPushReceipt {
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::UpToDate { detail } | Self::Updated { detail } => detail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GitWorkingTree {
    pub files: Vec<CommitFile>,
    pub staged: PathCount,
    pub unprepared: PathCount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitWorktree {
    pub path: RepositoryRoot,
    /// Whether it is the repository's primary checkout rather than a linked worktree.
    pub is_primary: bool,
    pub head: Option<GitHead>,
    pub commit: Option<CommitId>,
}

/// Each local branch's configured upstream, and the remote-tracking branch tips, from one
/// listing of the repository's refs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitBranchUpstreams {
    pub upstreams: BTreeMap<BranchName, GitUpstreamTarget>,
    pub remote_tips: RemoteTipsFingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitUpstreamTarget {
    pub branch: UpstreamBranch,
    /// Absent when the upstream branch no longer exists.
    pub tip: Option<CommitId>,
}

/// Identifies the set of remote-tracking branch tips, which decides which commits are on no
/// remote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RemoteTipsFingerprint(u64);

impl RemoteTipsFingerprint {
    #[must_use]
    pub fn from_tips<'a>(tips: impl IntoIterator<Item = &'a CommitId>) -> Self {
        use std::hash::{Hash as _, Hasher as _};
        let tips = tips
            .into_iter()
            .map(AsRef::<str>::as_ref)
            .collect::<BTreeSet<_>>();
        let mut hasher = std::hash::DefaultHasher::new();
        for tip in tips {
            tip.hash(&mut hasher);
        }
        Self(hasher.finish())
    }
}

/// Whether a completed repository snapshot found working-tree changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitWorkingTreeSummary {
    /// No staged, unstaged, or untracked files were found.
    Clean,
    /// At least one staged, unstaged, or untracked file was found.
    Dirty,
}

impl GitWorkingTreeSummary {
    /// Collapses a completed working-tree snapshot to clean or dirty.
    #[must_use]
    pub fn from_working_tree(working_tree: &GitWorkingTree) -> Self {
        if working_tree.files.is_empty() {
            Self::Clean
        } else {
            Self::Dirty
        }
    }

    /// Returns whether the snapshot contained any working-tree changes.
    #[must_use]
    pub const fn is_dirty(self) -> bool {
        matches!(self, Self::Dirty)
    }
}

/// Upstream facts collected with a repository status snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusUpstream {
    pub reference: GitRefName,
    pub ahead: CommitCount,
}

/// Branch, upstream, and working-tree facts collected by one Git status operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatusSnapshot {
    pub head: GitHead,
    pub upstream: Option<GitStatusUpstream>,
    pub working_tree: GitWorkingTree,
}

/// Classification of a path as a working-tree repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitRepositoryState {
    /// A repository, identified by its canonical top-level directory.
    Repository { top_level: RepositoryRoot },
    /// The candidate directory does not exist.
    NotFound,
    /// The directory exists but is not inside a Git worktree.
    NotARepository,
}

/// Git repository effects used by application operations.
pub trait GitClient: Clone + Send + Sync + 'static {
    fn list_worktrees(&self, path: &RepositoryRoot) -> anyhow::Result<Vec<RepositoryRoot>>;

    fn list_worktree_facts(&self, path: &RepositoryRoot) -> anyhow::Result<Vec<GitWorktree>> {
        Ok(self
            .list_worktrees(path)?
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                let head = self.current_branch(&path).ok();
                let commit = self.resolve_commit_id(&path, &GitRevision::head()).ok();
                GitWorktree {
                    path,
                    is_primary: index == 0,
                    head,
                    commit,
                }
            })
            .collect())
    }

    fn primary_worktree(&self, path: &RepositoryRoot) -> anyhow::Result<RepositoryRoot> {
        Ok(path.clone())
    }

    /// Whether listing worktrees could find more than the primary, without listing them.
    fn may_have_linked_worktrees(&self, _path: &RepositoryRoot) -> bool {
        true
    }

    fn repo_present(&self, repo_path: &RepositoryRoot) -> bool;

    /// Classifies `dir` as a worktree repository, missing path, or non-repository path.
    fn probe_repository(&self, dir: &Path) -> anyhow::Result<GitRepositoryState>;

    /// Returns the canonical worktree root containing `dir`, or `None` outside a repository.
    fn discover_top(&self, dir: &Path) -> anyhow::Result<Option<RepositoryRoot>>;

    /// Absolute path of the repository containing `dir`; errors when `dir` is not a git repo.
    fn top_level(&self, dir: &Path) -> anyhow::Result<RepositoryRoot>;

    /// The current branch name (`HEAD`'s `--abbrev-ref`).
    fn current_branch(&self, repo_path: &RepositoryRoot) -> anyhow::Result<GitHead>;

    fn head_state(
        &self,
        repo_path: &RepositoryRoot,
    ) -> anyhow::Result<gtl_models::git::GitHeadState> {
        Ok(gtl_models::git::GitHeadState::Commit {
            head: self.current_branch(repo_path)?,
            id: self.resolve_commit_id(repo_path, &GitRevision::head())?,
        })
    }

    /// The configured upstream tracking ref.
    fn upstream(&self, repo_path: &RepositoryRoot) -> anyhow::Result<GitEffect<GitRefName>>;

    fn branch_remote(
        &self,
        repo_path: &RepositoryRoot,
        branch: &BranchName,
    ) -> anyhow::Result<Option<RemoteName>>;

    fn remote_url(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
    ) -> anyhow::Result<Option<RemoteUrl>>;

    fn remote_push_urls(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
    ) -> anyhow::Result<Vec<RemoteUrl>>;

    fn revision_exists(
        &self,
        repo_path: &RepositoryRoot,
        revision: &GitRevision,
    ) -> anyhow::Result<bool>;

    /// The branch `refs/remotes/<remote>/HEAD` names, which records `remote`'s default branch when
    /// a clone or `git remote set-head` sets it; none without that symbolic ref.
    fn remote_default_branch(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
    ) -> anyhow::Result<Option<BranchName>>;

    fn commit_count(
        &self,
        repo_path: &RepositoryRoot,
        range: &GitRange,
    ) -> anyhow::Result<Option<CommitCount>>;

    /// Reads the facts needed to classify one repository status.
    fn status_snapshot(
        &self,
        repo_path: &RepositoryRoot,
    ) -> anyhow::Result<GitEffect<GitStatusSnapshot>> {
        let head = self.current_branch(repo_path)?;
        let upstream = match &head {
            GitHead::Detached => None,
            GitHead::Branch(_) => match self.upstream(repo_path) {
                Ok(GitEffect::Applied(reference)) => Some(GitStatusUpstream {
                    reference,
                    ahead: self
                        .commit_count(repo_path, &GitRange::upstream_to_head())
                        .ok()
                        .flatten()
                        .unwrap_or_default(),
                }),
                Ok(GitEffect::Rejected(_)) | Err(_) => None,
            },
        };
        match self.working_tree(repo_path)? {
            GitEffect::Applied(working_tree) => Ok(GitEffect::Applied(GitStatusSnapshot {
                head,
                upstream,
                working_tree,
            })),
            GitEffect::Rejected(detail) => Ok(GitEffect::Rejected(detail)),
        }
    }

    /// Reads one status snapshot while allowing adapters to reuse completed descendant states.
    fn status_snapshot_with_known_descendants(
        &self,
        repo_path: &RepositoryRoot,
        _known_descendants: &BTreeMap<RepositoryRoot, GitWorkingTreeSummary>,
    ) -> anyhow::Result<GitEffect<GitStatusSnapshot>> {
        self.status_snapshot(repo_path)
    }

    fn ahead_behind(
        &self,
        repo_path: &RepositoryRoot,
        range: &GitRange,
    ) -> anyhow::Result<Option<AheadBehind>>;

    fn branch_upstreams(&self, _repo_path: &RepositoryRoot) -> anyhow::Result<GitBranchUpstreams> {
        Ok(GitBranchUpstreams::default())
    }

    /// Commits reachable from `commit` and from no remote-tracking branch.
    fn local_only_commit_count(
        &self,
        _repo_path: &RepositoryRoot,
        _commit: &CommitId,
    ) -> anyhow::Result<CommitCount> {
        anyhow::bail!("local-only commit counts are unavailable")
    }

    fn working_tree(&self, repo_path: &RepositoryRoot)
    -> anyhow::Result<GitEffect<GitWorkingTree>>;

    fn local_tags(
        &self,
        repo_path: &RepositoryRoot,
    ) -> anyhow::Result<GitEffect<BTreeMap<TagName, Tag>>>;

    fn remote_tags(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
    ) -> anyhow::Result<GitEffect<BTreeMap<TagName, GitObjectId>>>;

    fn stage_all(&self, repo_path: &RepositoryRoot) -> anyhow::Result<GitEffect<()>>;

    fn commit(
        &self,
        repo_path: &RepositoryRoot,
        message: &str,
    ) -> anyhow::Result<GitEffect<GitCommitReceipt>>;

    fn fast_forward(
        &self,
        repo_path: &RepositoryRoot,
        revision: &GitRevision,
    ) -> anyhow::Result<GitEffect<String>>;

    fn push_branch(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
        branch: &BranchName,
        mode: GitEffectMode,
    ) -> anyhow::Result<GitEffect<GitPushReceipt>>;

    fn fetch(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
    ) -> anyhow::Result<GitEffect<String>>;

    /// Fetches `remote` with nothing to answer a prompt, giving up once `timeout` passes.
    fn fetch_unattended(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
        _timeout: std::time::Duration,
    ) -> anyhow::Result<GitEffect<()>> {
        Ok(match self.fetch(repo_path, remote)? {
            GitEffect::Applied(_) => GitEffect::Applied(()),
            GitEffect::Rejected(detail) => GitEffect::Rejected(detail),
        })
    }

    /// What fetches from `remote` left in the repository: its remote-tracking branches, under
    /// the names `remote` gives them, at the tips last fetched, and the name of every tag.
    fn fetched_refs(
        &self,
        _repo_path: &RepositoryRoot,
        _remote: &RemoteName,
    ) -> anyhow::Result<CheckoutRefs> {
        anyhow::bail!("fetched refs are unavailable")
    }

    /// Merges `revision` into the checked-out branch only when that fast-forwards it, with
    /// nothing to answer a prompt, giving up once `timeout` passes; hooks such as `post-merge`
    /// and checkout filters run as they do for a merge in a terminal.
    fn fast_forward_unattended(
        &self,
        repo_path: &RepositoryRoot,
        revision: &GitRevision,
        _timeout: std::time::Duration,
    ) -> anyhow::Result<GitEffect<String>> {
        self.fast_forward(repo_path, revision)
    }

    /// Every value of `key` in the repository's own configuration file, ignoring global, system
    /// and included files; none when it is unset.
    fn local_config_values(
        &self,
        _repo_path: &RepositoryRoot,
        _key: &GitConfigKey,
    ) -> anyhow::Result<Vec<String>> {
        anyhow::bail!("Git client does not read configuration")
    }

    /// Sets `key` to `value` alone in the repository's own configuration file.
    fn replace_local_config(
        &self,
        _repo_path: &RepositoryRoot,
        _key: &GitConfigKey,
        _value: &str,
    ) -> anyhow::Result<GitEffect<()>> {
        anyhow::bail!("Git client does not write configuration")
    }

    /// Removes every value of `key` from the repository's own configuration file.
    fn unset_local_config(
        &self,
        _repo_path: &RepositoryRoot,
        _key: &GitConfigKey,
    ) -> anyhow::Result<GitEffect<()>> {
        anyhow::bail!("Git client does not write configuration")
    }

    /// Adds a remote named `remote` fetching from `url`, with Git's default fetch refspec.
    fn add_remote(
        &self,
        _repo_path: &RepositoryRoot,
        _remote: &RemoteName,
        _url: &RemoteUrl,
    ) -> anyhow::Result<GitEffect<()>> {
        anyhow::bail!("Git client does not add remotes")
    }

    fn create_annotated_tag(
        &self,
        repo_path: &RepositoryRoot,
        tag: &TagName,
        message: &str,
    ) -> anyhow::Result<GitEffect<()>>;

    /// Creates an annotated tag at an explicit revision.
    ///
    /// Existing adapters safely reject non-`HEAD` revisions until they override this method.
    fn create_annotated_tag_at(
        &self,
        repo_path: &RepositoryRoot,
        tag: &TagName,
        revision: &GitRevision,
        message: &str,
    ) -> anyhow::Result<GitEffect<()>> {
        if revision.as_ref() == "HEAD" {
            self.create_annotated_tag(repo_path, tag, message)
        } else {
            Ok(GitEffect::Rejected(
                "Git client cannot create an annotated tag at an explicit revision".into(),
            ))
        }
    }

    fn create_lightweight_tag(
        &self,
        repo_path: &RepositoryRoot,
        tag: &TagName,
        revision: &GitRevision,
    ) -> anyhow::Result<GitEffect<()>>;

    fn push_tag_refs(
        &self,
        repo_path: &RepositoryRoot,
        remote: &RemoteName,
        tags: &BTreeSet<GitRefName>,
    ) -> anyhow::Result<GitEffect<String>>;

    /// Confirm `rev` resolves to a commit; errors when it does not.
    fn verify_commit(&self, repo_path: &RepositoryRoot, rev: &GitRevision) -> anyhow::Result<()>;

    /// The commits in `range`, newest first.
    fn log_commits(
        &self,
        repo_path: &RepositoryRoot,
        range: &GitRange,
    ) -> anyhow::Result<Vec<Commit>>;

    /// A unified diff or changed-path listing for a revision range.
    fn diff(&self, repo_path: &RepositoryRoot, request: &GitDiffRequest) -> anyhow::Result<String>;

    /// The paths `diff` would list for the same spec and selection, with line counts and no text.
    fn diff_changes(
        &self,
        _repo_path: &RepositoryRoot,
        _spec: &GitDiffSpec,
        _paths: &ExtensionSelection,
    ) -> anyhow::Result<Vec<GitFileChange>> {
        anyhow::bail!("Git client does not read change statistics")
    }

    /// At most `count_max` of the commits `log_commits` lists for `range`, in the same order,
    /// each with its own selected changes against its first parent.
    fn log_commit_changes(
        &self,
        _repo_path: &RepositoryRoot,
        _range: &GitRange,
        _paths: &ExtensionSelection,
        _count_max: usize,
    ) -> anyhow::Result<Vec<GitCommitChanges>> {
        anyhow::bail!("Git client does not read change statistics")
    }

    /// Resolves `rev` to its full validated commit ID.
    fn resolve_commit_id(
        &self,
        repo_path: &RepositoryRoot,
        rev: &GitRevision,
    ) -> anyhow::Result<CommitId>;

    /// The best common ancestor of two revisions.
    fn find_merge_base(
        &self,
        repo_path: &RepositoryRoot,
        left: &GitRevision,
        right: &GitRevision,
    ) -> anyhow::Result<Option<CommitId>> {
        self.merge_base(repo_path, left, right).map(Some)
    }

    /// The best common ancestor of two revisions; unrelated histories are an error.
    fn merge_base(
        &self,
        repo_path: &RepositoryRoot,
        left: &GitRevision,
        right: &GitRevision,
    ) -> anyhow::Result<CommitId>;
}
