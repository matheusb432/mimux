//! Publishes the server's shared SSH observations without starting client-specific pollers.

use futures_util::stream;
use mimux_wire::pb;

use super::Updates;
use crate::state::AppState;

pub(super) fn watch(state: &AppState) -> Updates<pb::WatchRemoteHostsResponse> {
    let mut receiver = state.remote_hosts.subscribe();
    receiver.mark_changed();
    Box::pin(stream::unfold(receiver, |mut receiver| async move {
        receiver.changed().await.ok()?;
        let hosts = receiver.borrow_and_update().clone();
        Some((
            Ok(pb::WatchRemoteHostsResponse {
                remote_hosts: hosts.into_iter().map(Into::into).collect(),
            }),
            receiver,
        ))
    }))
}
