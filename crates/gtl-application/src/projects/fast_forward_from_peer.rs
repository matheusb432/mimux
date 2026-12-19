//! Fast-forwards one checkout's branch to a peer's copy of it, as the box sync's rule decides
//! from the checkout's status and refs read afresh.

use std::time::Duration;

use gtl_models::{
    git::{
        BranchName, CommitCount, GitHead, GitHeadState, GitObjectId, GitRange, GitRevision,
        RemoteName,
    },
    paths::RepositoryRoot,
    projects::branches::{CheckoutRefs, PeerSync, RemoteDivergence},
    repository::status::StatusChanges,
};

use crate::ports::{GitClient, GitEffect, LfsCopy, PeerCheckouts};

/// A fast-forward, with its hooks and Git LFS checkout filters, gives up after this long.
pub const FAST_FORWARD_TIMEOUT: Duration = Duration::from_mins(5);

pub struct FastForwardFromPeer<'request> {
    pub checkout: &'request RepositoryRoot,
    pub peer: &'request RemoteName,
    pub listed: &'request CheckoutRefs,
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

/// Fast-forwards the checkout's branch to the peer's copy when the probe and fetched branch agree
/// on its tip, the branch is only behind and the checkout clean, after copying the peer's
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
    announce: impl FnOnce(&BranchName, CommitCount),
) -> anyhow::Result<PeerFastForward> {
    let FastForwardFromPeer {
        checkout,
        peer,
        listed,
    } = *request;
    let head = git.head_state(checkout)?;
    let GitHeadState::Commit {
        head: GitHead::Branch(branch),
        id,
    } = &head
    else {
        return Ok(PeerFastForward::NotOnBranch);
    };
    let Some(tip) = listed.branches.get(branch) else {
        return Ok(PeerFastForward::Left(PeerSync::Idle));
    };
    if *tip == GitObjectId::from(id) {
        return Ok(PeerFastForward::Left(PeerSync::Idle));
    }
    let tracking = GitRevision::remote_branch(peer, branch);
    let fetched = git.resolve_commit_id(checkout, &tracking)?;
    if *tip != GitObjectId::from(&fetched) {
        return Ok(PeerFastForward::Left(PeerSync::Idle));
    }
    let target = GitRevision::from(&fetched);
    let range = GitRange::three_dot(&target, &GitRevision::from(id));
    let divergence = git
        .ahead_behind(checkout, &range)?
        .map_or(RemoteDivergence::Unavailable, RemoteDivergence::Counted);
    let sync = PeerSync::decide(divergence, read_changes(git, checkout));
    let PeerSync::FastForward { behind } = sync else {
        return Ok(PeerFastForward::Left(sync));
    };
    announce(branch, behind);
    let copy = peer_checkouts
        .copy_lfs_objects(peer, checkout)
        .map_err(|error| error.context("copying the peer's Git LFS objects"))?;
    if matches!(copy, LfsCopy::Copied) && read_changes(git, checkout) != StatusChanges::Clean {
        return Ok(PeerFastForward::Left(PeerSync::HeldByChanges { behind }));
    }
    if git.head_state(checkout)? != head || git.resolve_commit_id(checkout, &tracking)? != fetched {
        return Ok(PeerFastForward::Left(PeerSync::Idle));
    }
    Ok(
        match git.fast_forward_unattended(checkout, &target, FAST_FORWARD_TIMEOUT)? {
            GitEffect::Applied(_) => PeerFastForward::FastForwarded {
                branch: branch.clone(),
                behind,
            },
            GitEffect::Rejected(detail) => PeerFastForward::Refused(detail),
        },
    )
}

fn read_changes(git: &impl GitClient, checkout: &RepositoryRoot) -> StatusChanges {
    let Ok(GitEffect::Applied(working_tree)) = git.working_tree(checkout) else {
        return StatusChanges::Unavailable;
    };
    StatusChanges::from_files(&working_tree.files)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    use gtl_models::git::RemoteUrl;

    use super::*;
    use crate::{
        ports::PeerProbeError,
        projects::fast_forward_from_peer,
        utils::{ScriptedGitClient, branch_name, commit_id_fixture, remote_name, repository_root},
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
        ) -> Result<BTreeMap<RepositoryRoot, Option<CheckoutRefs>>, PeerProbeError> {
            Ok(BTreeMap::new())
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
                listed: &CheckoutRefs {
                    branches: BTreeMap::from([(
                        branch_name("main"),
                        GitObjectId::from(&commit_id_fixture("bbb")),
                    )]),
                    ..CheckoutRefs::default()
                },
            },
            git,
            copies,
            |_, _| {},
        )
        .unwrap()
    }

    fn clean_checkout(merge: crate::utils::GitResponse) -> ScriptedGitClient {
        let mut results = ["main", "aaa", "bbb", "2\t0", "", "", "main", "aaa", "bbb"]
            .map(ScriptedGitClient::applied)
            .to_vec();
        results.push(merge);
        ScriptedGitClient::new(results)
    }

    #[test]
    fn a_fetched_commit_different_from_the_probe_waits_for_another_round() {
        let git = ScriptedGitClient::new(
            ["main", "aaa", "ccc"]
                .map(ScriptedGitClient::applied)
                .to_vec(),
        );
        let copies = RecordedCopies::default();
        assert_eq!(
            fast_forward(&git, &copies),
            PeerFastForward::Left(PeerSync::Idle)
        );
        assert!(copies.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_clean_checkout_behind_its_peer_copies_lfs_objects_then_fast_forwards() {
        let git = clean_checkout(ScriptedGitClient::applied("Fast-forward"));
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
            ScriptedGitClient::applied("aaa"),
            ScriptedGitClient::applied("bbb"),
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
        let git = clean_checkout(ScriptedGitClient::rejected(
            "fatal: Not possible to fast-forward, aborting.",
        ));
        assert_eq!(
            fast_forward(&git, &RecordedCopies::default()),
            PeerFastForward::Refused("fatal: Not possible to fast-forward, aborting.".to_owned())
        );
    }

    #[test]
    fn a_detached_head_has_nothing_to_sync() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("HEAD"),
            ScriptedGitClient::applied("aaa"),
        ]);
        assert_eq!(
            fast_forward(&git, &RecordedCopies::default()),
            PeerFastForward::NotOnBranch
        );
    }

    #[test]
    fn a_branch_switch_or_edit_during_lfs_copy_stops_the_merge() {
        for (changes, branch, expected) in [
            ("", "topic", PeerSync::Idle),
            (
                "?? draft",
                "main",
                PeerSync::HeldByChanges {
                    behind: CommitCount::new(1),
                },
            ),
        ] {
            let git = ScriptedGitClient::new(
                [
                    "main",
                    "aaa",
                    "bbb",
                    "1\t0",
                    "",
                    changes,
                    branch,
                    "aaa",
                    "bbb",
                    "Fast-forward",
                ]
                .into_iter()
                .map(ScriptedGitClient::applied)
                .collect(),
            );
            assert_eq!(
                fast_forward(&git, &RecordedCopies::default()),
                PeerFastForward::Left(expected)
            );
        }
    }
}
