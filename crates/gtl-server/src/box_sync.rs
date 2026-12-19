//! The box sync, which runs inside each fetch round: before the fetch it asks each reachable peer
//! which active projects it holds at the same path and which branches and tags each copy holds,
//! and converges those checkouts' box remotes; the fetch then takes from a peer's copy only when
//! it holds something this box has not fetched; and after the fetch it fast-forwards the checkouts
//! from the peers' copies as [`PeerSync`] decides. Each box pulls into its own checkouts only, so
//! the boxes together cover both directions.
//!
//! [`PeerSync`]: gtl_models::projects::branches::PeerSync

use std::collections::{BTreeMap, BTreeSet};

use gtl_application::{
    ports::{GitClient as _, PeerProbeError},
    projects::{
        branches,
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

/// A peer's copy of a shared checkout as the round's probe found it.
#[derive(Clone)]
pub(crate) struct PeerCopy {
    peer: RemoteName,
    /// The copy's branch tips and tag names, absent when the peer could not list them.
    refs: Option<CheckoutRefs>,
}

/// Asks each peer which of `projects`' checkouts on this box it holds too, and which branches
/// and tags each holds, once per peer, and pairs each such checkout with the peers' copies of it.
/// An unreachable peer holds none.
pub(crate) async fn shared_checkouts<'a>(
    state: &AppState,
    projects: impl Iterator<Item = &'a ViewerProject>,
) -> BTreeMap<RepositoryRoot, Vec<PeerCopy>> {
    let peers = state.project_branches.peers.remotes().to_vec();
    if peers.is_empty() {
        return BTreeMap::new();
    }
    let candidates = projects
        .map(|project| project.path.clone())
        .collect::<BTreeSet<_>>();
    if candidates.is_empty() {
        return BTreeMap::new();
    }
    let git = state.git;
    let peer_checkouts = state.peer_checkouts.clone();
    let probed = tokio::task::spawn_blocking(move || {
        let present = candidates
            .iter()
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
            return BTreeMap::new();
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
    shared.retain(|path, _| candidates.contains(path));
    shared
}

/// A failed setup skips the checkout, and a failed fetch skips that peer.
pub(crate) fn sync_checkout(state: &AppState, project: &ViewerProject, copies: &[PeerCopy]) {
    if copies.is_empty() {
        return;
    }
    let upstream = state.project_branches.peers.upstream();
    let peers = copies
        .iter()
        .map(|copy| copy.peer.clone())
        .collect::<Vec<_>>();
    let converged = converge_peer_remotes::execute(
        &ConvergePeerRemotes {
            checkout: &project.path,
            peers: &peers,
            upstream,
        },
        &state.git,
        state.peer_checkouts.as_ref(),
        |changes| {
            tracing::info!(
                project = %project.id,
                changes = ?changes.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "box sync will apply these local Git changes, fetch peer updates and fast-forward clean branches, running post-merge hooks"
            );
        },
    );
    if let Err(error) = converged {
        tracing::warn!(
            project = %project.id,
            error = format!("{error:#}"),
            "converging a checkout's box remotes failed"
        );
        return;
    }
    for PeerCopy { peer, refs } in copies {
        if branches::peer_fetch_is_due(&state.git, &project.path, peer, refs.as_ref())
            && !crate::project_branches::fetch_remote(state, project, peer)
        {
            continue;
        }
        let Some(listed) = refs else { continue };
        let outcome = fast_forward_from_peer::execute(
            &FastForwardFromPeer {
                checkout: &project.path,
                peer,
                listed,
            },
            &state.git,
            state.peer_checkouts.as_ref(),
            |branch, behind| {
                tracing::info!(
                    project = %project.id, %peer, %branch, commits = behind.into_inner(),
                    "box sync will copy missing Git LFS objects and fast-forward the checkout, running post-merge hooks"
                );
            },
        );
        log_fast_forward(&project.id, peer, outcome);
    }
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
