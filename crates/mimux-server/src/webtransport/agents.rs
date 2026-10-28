//! Publishes agent snapshots: every agent this machine knows, or only its own for the hosts that
//! observe it.

use futures_util::stream;
use mimux_models::agents::AgentsSnapshot;
use mimux_wire::pb;

use super::Updates;
use crate::state::AppState;

pub(super) fn watch(state: &AppState, local_only: bool) -> Updates<pb::WatchAgentsResponse> {
    if local_only {
        let mut receiver = state.agents.subscribe_local();
        receiver.mark_changed();
        return Box::pin(stream::unfold(receiver, |mut receiver| async move {
            receiver.changed().await.ok()?;
            let snapshot = AgentsSnapshot {
                local: receiver.borrow_and_update().clone(),
                remote_hosts: Vec::new(),
            };
            Some((Ok(pb::WatchAgentsResponse::from(&snapshot)), receiver))
        }));
    }
    let mut receiver = state.agents.subscribe();
    receiver.mark_changed();
    Box::pin(stream::unfold(receiver, |mut receiver| async move {
        receiver.changed().await.ok()?;
        let response = pb::WatchAgentsResponse::from(&*receiver.borrow_and_update());
        Some((Ok(response), receiver))
    }))
}
