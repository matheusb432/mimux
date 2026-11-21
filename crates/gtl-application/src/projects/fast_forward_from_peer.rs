//! Fast-forwards one checkout's branch to a peer's copy of it, as the box sync's rule decides
//! from the checkout's status and refs read afresh.

use std::time::Duration;

use gtl_models::{
    git::{BranchName, CommitCount, GitHead, GitRevision, RemoteName},
    paths::RepositoryRoot,
    projects::branches::PeerSync,
    repository::{PathCount, status::StatusChanges},
};

use crate::{
    ports::{GitClient, GitEffect, PeerCheckouts},
    projects::branches::read_divergence,
};

/// A fast-forward, with its hooks and Git LFS checkout filters, gives up after this long.
pub const FAST_FORWARD_TIMEOUT: Duration = Duration::from_mins(5);

pub struct FastForwardFromPeer<'request> {
    pub checkout: &'request RepositoryRoot,
    pub peer: &'request RemoteName,
}

/// What became of the checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerFastForward {
    /// The checkout has no branch checked out, so there is nothing to sync.
    NotOnBranch,
    /// The rule left the checkout as it is: [`PeerSync::Idle`] or held.
    Left(PeerSync),
    FastForwarded {
        branch: BranchName,
        behind: CommitCount,
    },
    /// Git refused the fast-forward, as when it would overwrite a change made since the read;
    /// the detail is Git's last line.
    Refused(String),
}

/// Fast-forwards the checkout's branch to the peer's copy as its remote-tracking ref last
/// recorded it, when the branch is only behind and the checkout clean, after copying the peer's
/// missing Git LFS objects. Each Git process gives up after [`FAST_FORWARD_TIMEOUT`].
///
/// # Errors
///
/// Returns an error when the head cannot be read, the Git LFS objects cannot be copied, or Git
/// cannot run.
pub fn execute(
    request: &FastForwardFromPeer<'_>,
    git: &impl GitClient,
    peer_checkouts: &dyn PeerCheckouts,
) -> anyhow::Result<PeerFastForward> {
    let FastForwardFromPeer { checkout, peer } = *request;
    let GitHead::Branch(branch) = git.current_branch(checkout)? else {
        return Ok(PeerFastForward::NotOnBranch);
    };
    let sync = PeerSync::decide(
        read_divergence(git, checkout, peer, &branch),
        read_changes(git, checkout),
    );
    let PeerSync::FastForward { behind } = sync else {
        return Ok(PeerFastForward::Left(sync));
    };
    peer_checkouts
        .copy_lfs_objects(peer, checkout)
        .map_err(|error| error.context("copying the peer's Git LFS objects"))?;
    let tracking = GitRevision::remote_tracking(peer, &branch);
    Ok(
        match git.fast_forward_unattended(checkout, &tracking, FAST_FORWARD_TIMEOUT)? {
            GitEffect::Applied(_) => PeerFastForward::FastForwarded { branch, behind },
            GitEffect::Rejected(detail) => PeerFastForward::Refused(detail),
        },
    )
}

fn read_changes(git: &impl GitClient, checkout: &RepositoryRoot) -> StatusChanges {
    let Ok(GitEffect::Applied(working_tree)) = git.working_tree(checkout) else {
        return StatusChanges::Unavailable;
    };
    let untracked = working_tree
        .files
        .iter()
        .filter(|file| file.is_untracked())
        .count();
    let tracked = working_tree.files.len() - untracked;
    StatusChanges::from_counts(path_count(tracked), path_count(untracked))
}

fn path_count(count: usize) -> PathCount {
    PathCount::new(u64::try_from(count).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        sync::{Arc, Mutex},
    };

    use gtl_models::git::RemoteUrl;

    use super::*;
    use crate::{
        ports::{LfsCopy, PeerProbeError},
        projects::fast_forward_from_peer,
        utils::{ScriptedGitClient, branch_name, remote_name, repository_root},
    };

    #[derive(Default)]
    struct RecordedCopies(Arc<Mutex<Vec<RemoteName>>>);

    impl PeerCheckouts for RecordedCopies {
        fn checkout_url(&self, peer: &RemoteName, checkout: &RepositoryRoot) -> RemoteUrl {
            RemoteUrl::on_ssh_host(peer.as_ref(), checkout)
        }

        fn probe(
            &self,
            _peer: &RemoteName,
            _checkouts: &[RepositoryRoot],
        ) -> Result<BTreeSet<RepositoryRoot>, PeerProbeError> {
            Ok(BTreeSet::new())
        }

        fn copy_lfs_objects(
            &self,
            peer: &RemoteName,
            _checkout: &RepositoryRoot,
        ) -> anyhow::Result<LfsCopy> {
            self.0.lock().unwrap().push(peer.clone());
            Ok(LfsCopy::Copied)
        }
    }

    fn fast_forward(git: &ScriptedGitClient, copies: &RecordedCopies) -> PeerFastForward {
        fast_forward_from_peer::execute(
            &FastForwardFromPeer {
                checkout: &repository_root("/home/u/repo"),
                peer: &remote_name("tower"),
            },
            git,
            copies,
        )
        .unwrap()
    }

    #[test]
    fn a_clean_checkout_behind_its_peer_copies_lfs_objects_then_fast_forwards() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("main"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::applied("2\t0"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::applied("Fast-forward"),
        ]);
        let copies = RecordedCopies::default();
        assert_eq!(
            fast_forward(&git, &copies),
            PeerFastForward::FastForwarded {
                branch: branch_name("main"),
                behind: CommitCount::new(2),
            }
        );
        assert_eq!(*copies.0.lock().unwrap(), vec![remote_name("tower")]);
    }

    #[test]
    fn a_dirty_checkout_behind_its_peer_is_held_without_copying_or_merging() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("main"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::applied("2\t0"),
            ScriptedGitClient::applied("?? notes.txt"),
        ]);
        let copies = RecordedCopies::default();
        assert_eq!(
            fast_forward(&git, &copies),
            PeerFastForward::Left(PeerSync::HeldByChanges {
                behind: CommitCount::new(2)
            })
        );
        assert!(copies.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_refused_merge_reports_git_s_reason() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("main"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::applied("1\t0"),
            ScriptedGitClient::applied(""),
            ScriptedGitClient::rejected("fatal: Not possible to fast-forward, aborting."),
        ]);
        assert_eq!(
            fast_forward(&git, &RecordedCopies::default()),
            PeerFastForward::Refused("fatal: Not possible to fast-forward, aborting.".to_owned())
        );
    }

    #[test]
    fn a_detached_head_has_nothing_to_sync() {
        let git = ScriptedGitClient::new(vec![ScriptedGitClient::applied("HEAD")]);
        assert_eq!(
            fast_forward(&git, &RecordedCopies::default()),
            PeerFastForward::NotOnBranch
        );
    }
}
