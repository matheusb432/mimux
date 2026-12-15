//! The box sync, which runs inside each fetch round: before the fetch it asks each reachable peer
//! which active projects it holds at the same path and which branches and tags each copy holds,
//! and converges those checkouts' box remotes; the fetch then takes from a peer's copy only when
//! it holds something this box has not fetched; and after the fetch it fast-forwards the checkouts
//! from the peers' copies as [`PeerSync`] decides. Each box pulls into its own checkouts only, so
//! the boxes together cover both directions.
//!
//! [`PeerSync`]: gtl_models::projects::branches::PeerSync

use std::collections::BTreeMap;

use futures_util::{StreamExt as _, stream};
use gtl_application::{
    ports::{GitClient as _, PeerProbeError},
    projects::{
        converge_peer_remotes::{self, ConvergePeerRemotes},
        fast_forward_from_peer::{self, FastForwardFromPeer, PeerFastForward},
    },
};
use gtl_models::{
    git::RemoteName,
    paths::RepositoryRoot,
    projects::{branches::CheckoutRefs, catalogue::ProjectId},
};
use gtl_wire::viewer::projects::ViewerProject;

use crate::state::AppState;

const CHECKOUTS_CONCURRENT_MAX: usize = 4;

/// An active project checked out on this box and the reachable peers that hold it too.
#[derive(Clone)]
pub(crate) struct SharedCheckout {
    project: ProjectId,
    path: RepositoryRoot,
    peers: Vec<PeerCopy>,
}

impl SharedCheckout {
    fn peer_names(&self) -> Vec<RemoteName> {
        self.peers.iter().map(|copy| copy.peer.clone()).collect()
    }
}

/// A peer's copy of a shared checkout as the round's probe found it.
#[derive(Clone)]
pub(crate) struct PeerCopy {
    pub(crate) peer: RemoteName,
    /// The copy's branch tips and tag names, absent when the peer could not list them.
    pub(crate) refs: Option<CheckoutRefs>,
}

/// The peers' copies of each shared checkout, by the checkout's path on this box.
pub(crate) fn peer_copies(shared: &[SharedCheckout]) -> BTreeMap<RepositoryRoot, Vec<PeerCopy>> {
    shared
        .iter()
        .map(|checkout| (checkout.path.clone(), checkout.peers.clone()))
        .collect()
}

/// Asks each peer which of `projects`' checkouts on this box it holds too, and which branches
/// and tags each holds, once per peer, and pairs each such checkout with the peers' copies of it.
/// An unreachable peer holds none.
pub(crate) async fn shared_checkouts<'a>(
    state: &AppState,
    projects: impl Iterator<Item = &'a ViewerProject>,
) -> Vec<SharedCheckout> {
    let peers = state.project_branches.peers.remotes().to_vec();
    if peers.is_empty() {
        return Vec::new();
    }
    let candidates = projects
        .map(|project| (project.path.clone(), project.id.clone()))
        .collect::<BTreeMap<_, _>>();
    if candidates.is_empty() {
        return Vec::new();
    }
    let git = state.git;
    let peer_checkouts = state.peer_checkouts.clone();
    let probed = tokio::task::spawn_blocking(move || {
        let present = candidates
            .keys()
            .filter(|path| git.repo_present(path))
            .cloned()
            .collect::<Vec<_>>();
        let held = peers
            .into_iter()
            .map(|peer| {
                let held = peer_checkouts.probe(&peer, &present);
                (peer, held)
            })
            .collect::<Vec<_>>();
        (candidates, held)
    })
    .await;
    let (candidates, held) = match probed {
        Ok(probed) => probed,
        Err(error) => {
            tracing::warn!(error = ?error, "probing the peers' checkouts stopped");
            return Vec::new();
        }
    };
    let mut shared = BTreeMap::<RepositoryRoot, Vec<PeerCopy>>::new();
    for (peer, held) in held {
        match held {
            Ok(copies) => {
                tracing::debug!(%peer, checkouts = copies.len(), "peer holds checkouts of active projects");
                for (path, refs) in copies {
                    shared.entry(path).or_default().push(PeerCopy {
                        peer: peer.clone(),
                        refs,
                    });
                }
            }
            Err(PeerProbeError::Unreachable(detail)) => {
                tracing::debug!(%peer, detail, "peer unreachable; its checkouts sync next round");
            }
            Err(PeerProbeError::Failed(error)) => {
                tracing::warn!(%peer, error = format!("{error:#}"), "probing a peer's checkouts failed");
            }
        }
    }
    shared
        .into_iter()
        .filter_map(|(path, peers)| {
            Some(SharedCheckout {
                project: candidates.get(&path)?.clone(),
                path,
                peers,
            })
        })
        .collect()
}

/// Converges each shared checkout's box remotes; a failure in one leaves the others to go on.
pub(crate) async fn converge_remotes(state: &AppState, shared: &[SharedCheckout]) {
    let upstream = state.project_branches.peers.upstream().cloned();
    for_each_checkout(state, shared, move |state, checkout| {
        let converged = converge_peer_remotes::execute(
            &ConvergePeerRemotes {
                checkout: &checkout.path,
                peers: &checkout.peer_names(),
                upstream: upstream.as_ref(),
            },
            &state.git,
            state.peer_checkouts.as_ref(),
            |changes| tracing::info!(
                project = %checkout.project,
                changes = ?changes.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "box sync will apply these local Git changes, fetch peer updates and fast-forward clean branches, running post-merge hooks"
            ),
        );
        if let Err(error) = converged {
            tracing::warn!(
                project = %checkout.project,
                error = format!("{error:#}"),
                "converging a checkout's box remotes failed"
            );
        }
    })
    .await;
}

/// Fast-forwards each shared checkout from each peer that holds it, reading its status and refs
/// afresh after the fetch.
pub(crate) async fn fast_forward(state: &AppState, shared: &[SharedCheckout]) {
    for_each_checkout(state, shared, |state, checkout| {
        for PeerCopy { peer, .. } in &checkout.peers {
            let outcome = fast_forward_from_peer::execute(
                &FastForwardFromPeer {
                    checkout: &checkout.path,
                    peer,
                },
                &state.git,
                state.peer_checkouts.as_ref(),
                |branch, behind| tracing::info!(
                    project = %checkout.project, %peer, %branch, commits = behind.into_inner(),
                    "box sync will copy missing Git LFS objects and fast-forward the checkout, running post-merge hooks"
                ),
            );
            log_fast_forward(&checkout.project, peer, outcome);
        }
    })
    .await;
}

fn log_fast_forward(
    project: &ProjectId,
    peer: &RemoteName,
    outcome: anyhow::Result<PeerFastForward>,
) {
    match outcome {
        Ok(PeerFastForward::FastForwarded { branch, behind }) => tracing::info!(
            %project,
            %peer,
            %branch,
            behind = behind.into_inner(),
            "fast-forwarded a checkout from a peer"
        ),
        Ok(PeerFastForward::Left(sync)) if sync.is_held() => {
            tracing::debug!(%project, %peer, sync = ?sync, "a checkout behind a peer is held");
        }
        Ok(PeerFastForward::Left(_) | PeerFastForward::NotOnBranch) => {}
        Ok(PeerFastForward::Refused(detail)) => tracing::warn!(
            %project,
            %peer,
            detail,
            "Git refused to fast-forward a checkout from a peer"
        ),
        Err(error) => tracing::warn!(
            %project,
            %peer,
            error = format!("{error:#}"),
            "fast-forwarding a checkout from a peer failed"
        ),
    }
}

/// Runs `work` on a blocking thread for each checkout, a few at a time.
async fn for_each_checkout(
    state: &AppState,
    shared: &[SharedCheckout],
    work: impl Fn(&AppState, &SharedCheckout) + Clone + Send + 'static,
) {
    stream::iter(shared.to_vec())
        .map(|checkout| {
            let state = state.clone();
            let work = work.clone();
            tokio::task::spawn_blocking(move || work(&state, &checkout))
        })
        .buffer_unordered(CHECKOUTS_CONCURRENT_MAX)
        .for_each(|joined| async move {
            if let Err(error) = joined {
                tracing::warn!(error = ?error, "a box sync worker stopped");
            }
        })
        .await;
}
