//! Reads each project's branch state for the agents sidebar, and fetches the remotes it compares
//! branches with, so their remote-tracking refs say what is behind.

use std::time::Duration;

use gtl_models::{
    git::{BranchName, GitRange, GitRevision, RemoteName},
    paths::RepositoryRoot,
    projects::branches::{CheckoutHead, CheckoutRefs, RemoteBranch, RemoteDivergence},
    repository::status::StatusHead,
};

use crate::ports::{GitClient, GitEffect};

/// One fetch gives up after this long, so an unreachable remote holds a round back no longer.
pub const REMOTE_FETCH_TIMEOUT: Duration = Duration::from_secs(60);

/// The remotes each branch is compared with: `origin`, which is GitHub, then the remotes named
/// after the other boxes, as their peer remotes are named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchRemotes(Vec<RemoteName>);

impl BranchRemotes {
    #[must_use]
    pub fn new(peers: impl IntoIterator<Item = RemoteName>) -> Self {
        let mut remotes = vec![RemoteName::origin()];
        for peer in peers {
            if !remotes.contains(&peer) {
                remotes.push(peer);
            }
        }
        Self(remotes)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[RemoteName] {
        &self.0
    }

    /// The compared remotes the repository at `path` configures, in comparison order.
    fn configured(&self, git: &impl GitClient, path: &RepositoryRoot) -> Vec<RemoteName> {
        configured_remotes(git, path, &self.0)
    }
}

/// The ones among `remotes` the repository at `path` configures, in their order.
fn configured_remotes(
    git: &impl GitClient,
    path: &RepositoryRoot,
    remotes: &[RemoteName],
) -> Vec<RemoteName> {
    remotes
        .iter()
        .filter(|remote| matches!(git.remote_url(path, remote), Ok(Some(_))))
        .cloned()
        .collect()
}

/// The checkout's head with its branch compared with each configured remote's copy of it.
#[must_use]
pub fn read_checkout_head(
    git: &impl GitClient,
    path: &RepositoryRoot,
    head: &StatusHead,
    remotes: &BranchRemotes,
) -> CheckoutHead {
    match head {
        StatusHead::Unavailable => CheckoutHead::Unavailable,
        StatusHead::Detached => CheckoutHead::Detached,
        StatusHead::Branch { name, .. } => CheckoutHead::Branch {
            name: name.clone(),
            remotes: remotes
                .configured(git, path)
                .into_iter()
                .map(|remote| RemoteBranch {
                    divergence: read_divergence(git, path, &remote, name),
                    remote,
                })
                .collect(),
        },
    }
}

pub(crate) fn read_divergence(
    git: &impl GitClient,
    path: &RepositoryRoot,
    remote: &RemoteName,
    branch: &BranchName,
) -> RemoteDivergence {
    let tracking = GitRevision::remote_tracking(remote, branch);
    match git.revision_exists(path, &tracking) {
        Ok(false) => return RemoteDivergence::Missing,
        Ok(true) => {}
        Err(_) => return RemoteDivergence::Unavailable,
    }
    match git.ahead_behind(path, &GitRange::three_dot(&tracking, &GitRevision::head())) {
        Ok(Some(counts)) => RemoteDivergence::Counted(counts),
        Ok(None) | Err(_) => RemoteDivergence::Unavailable,
    }
}

/// Whether a fetch from `peer` may bring the repository at `path` something: `listed`, the refs
/// the box sync's probe read from the peer's copy, hold a branch tip or tag name this box has
/// not fetched from it. A peer whose refs the probe could not list, or whose fetched refs cannot
/// be read here, counts as holding one, and a tag a fetch cannot bring keeps its fetch due.
#[must_use]
pub fn peer_fetch_is_due(
    git: &impl GitClient,
    path: &RepositoryRoot,
    peer: &RemoteName,
    listed: Option<&CheckoutRefs>,
) -> bool {
    let Some(listed) = listed else {
        return true;
    };
    git.fetched_refs(path, peer)
        .map_or(true, |fetched| fetched.lacks_any_of(listed))
}

/// How one remote's fetch ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteFetch {
    Fetched,
    /// Git refused or the remote could not be reached; the detail is Git's last line.
    Failed(String),
}

/// Fetches each of `remotes` the repository at `path` configures, without prompting, each
/// bounded by [`REMOTE_FETCH_TIMEOUT`].
pub fn fetch_remotes(
    git: &impl GitClient,
    path: &RepositoryRoot,
    remotes: &[RemoteName],
) -> Vec<(RemoteName, RemoteFetch)> {
    configured_remotes(git, path, remotes)
        .into_iter()
        .map(|remote| {
            let fetched = match git.fetch_unattended(path, &remote, REMOTE_FETCH_TIMEOUT) {
                Ok(GitEffect::Applied(())) => RemoteFetch::Fetched,
                Ok(GitEffect::Rejected(detail)) => RemoteFetch::Failed(detail),
                Err(error) => RemoteFetch::Failed(format!("{error:#}")),
            };
            (remote, fetched)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::{AheadBehind, CommitCount},
        repository::status::StatusUpstream,
    };

    use super::*;
    use crate::utils::{ScriptedGitClient, branch_name, repository_root};

    fn peer(name: &str) -> RemoteName {
        RemoteName::try_new(name).unwrap()
    }

    fn on_main() -> StatusHead {
        StatusHead::Branch {
            name: branch_name("main"),
            upstream: StatusUpstream::Missing,
        }
    }

    #[test]
    fn remotes_start_with_origin_and_keep_each_peer_once() {
        let remotes = BranchRemotes::new([peer("gus"), peer("origin"), peer("gus")]);
        assert_eq!(remotes.as_slice(), &[RemoteName::origin(), peer("gus")]);
    }

    #[test]
    fn a_branch_is_compared_with_each_configured_remote_and_unconfigured_ones_are_left_out() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("git@github.com:owner/repo.git"),
            ScriptedGitClient::rejected("error: No such remote 'gus'"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::applied("1\t3"),
        ]);
        let head = read_checkout_head(
            &git,
            &repository_root("/repo"),
            &on_main(),
            &BranchRemotes::new([peer("gus")]),
        );
        assert_eq!(
            head,
            CheckoutHead::Branch {
                name: branch_name("main"),
                remotes: vec![RemoteBranch {
                    remote: RemoteName::origin(),
                    divergence: RemoteDivergence::Counted(AheadBehind {
                        behind: CommitCount::new(1),
                        ahead: CommitCount::new(3),
                    }),
                }],
            }
        );
    }

    #[test]
    fn a_remote_without_the_branch_reads_missing() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("gus:/repo"),
            ScriptedGitClient::rejected("fatal: Needed a single revision"),
        ]);
        let head = read_checkout_head(
            &git,
            &repository_root("/repo"),
            &on_main(),
            &BranchRemotes(vec![peer("gus")]),
        );
        assert_eq!(
            head,
            CheckoutHead::Branch {
                name: branch_name("main"),
                remotes: vec![RemoteBranch {
                    remote: peer("gus"),
                    divergence: RemoteDivergence::Missing,
                }],
            }
        );
    }

    #[test]
    fn a_peer_fetch_is_due_while_either_sides_refs_are_unknown() {
        let git = ScriptedGitClient::new(Vec::new());
        let path = repository_root("/repo");
        assert!(peer_fetch_is_due(&git, &path, &peer("gus"), None));
        assert!(
            peer_fetch_is_due(&git, &path, &peer("gus"), Some(&CheckoutRefs::default())),
            "this box's fetched refs could not be read"
        );
    }

    #[test]
    fn a_detached_checkout_compares_nothing() {
        let git = ScriptedGitClient::new(Vec::new());
        let head = read_checkout_head(
            &git,
            &repository_root("/repo"),
            &StatusHead::Detached,
            &BranchRemotes::new([]),
        );
        assert_eq!(head, CheckoutHead::Detached);
    }
}
