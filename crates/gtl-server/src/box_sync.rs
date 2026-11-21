//! The box sync, which runs inside each fetch round: before the fetch it converges the box remotes
//! of every active project a reachable peer holds at the same path, and after it fast-forwards
//! those checkouts from the peers' copies as [`PeerSync`] decides. Each box pulls into its own
//! checkouts only, so the boxes together cover both directions.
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
use gtl_models::{git::RemoteName, paths::RepositoryRoot, projects::catalogue::ProjectId};
use gtl_wire::viewer::projects::ViewerProject;

use crate::state::AppState;

const CHECKOUTS_CONCURRENT_MAX: usize = 4;

/// An active project checked out on this box and the reachable peers that hold it too.
#[derive(Clone)]
pub(crate) struct SharedCheckout {
    project: ProjectId,
    path: RepositoryRoot,
    peers: Vec<RemoteName>,
}

/// Asks each peer which of `projects`' checkouts on this box it holds too, once per peer, and
/// pairs each such checkout with the peers that hold it. An unreachable peer holds none.
pub(crate) async fn shared_checkouts(
    state: &AppState,
    projects: &[ViewerProject],
) -> Vec<SharedCheckout> {
    let peers = state.project_branches.peers.remotes().to_vec();
    if peers.is_empty() {
        return Vec::new();
    }
    let candidates = projects
        .iter()
        .map(|project| (project.path.clone(), project.id.clone()))
        .collect::<BTreeMap<_, _>>();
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
    let mut shared = BTreeMap::<RepositoryRoot, Vec<RemoteName>>::new();
    for (peer, held) in held {
        match held {
            Ok(paths) => {
                tracing::debug!(%peer, checkouts = paths.len(), "peer holds checkouts of active projects");
                for path in paths {
                    shared.entry(path).or_default().push(peer.clone());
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
                peers: &checkout.peers,
                upstream: upstream.as_ref(),
            },
            &state.git,
            state.peer_checkouts.as_ref(),
        );
        match converged {
            Ok(changes) if changes.is_empty() => {}
            Ok(changes) => tracing::info!(
                project = %checkout.project,
                changes = ?changes.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "converged a checkout's box remotes"
            ),
            Err(error) => tracing::warn!(
                project = %checkout.project,
                error = format!("{error:#}"),
                "converging a checkout's box remotes failed"
            ),
        }
    })
    .await;
}

/// Fast-forwards each shared checkout from each peer that holds it, reading its status and refs
/// afresh after the fetch.
pub(crate) async fn fast_forward(state: &AppState, shared: &[SharedCheckout]) {
    for_each_checkout(state, shared, |state, checkout| {
        for peer in &checkout.peers {
            let outcome = fast_forward_from_peer::execute(
                &FastForwardFromPeer {
                    checkout: &checkout.path,
                    peer,
                },
                &state.git,
                state.peer_checkouts.as_ref(),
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
