//! Publishes the server's shared SSH observations without starting client-specific pollers; the
//! hosts are listed while some client follows them.

use futures_util::stream;
use mimux_wire::pb;

use super::Updates;
use crate::state::AppState;

pub(super) fn watch(state: &AppState) -> Updates<pb::WatchRemoteHostsResponse> {
    let mut follower = state.remote_hosts.follow_listings();
    follower.listings.mark_changed();
    Box::pin(stream::unfold(follower, |mut follower| async move {
        follower.listings.changed().await.ok()?;
        let hosts = follower.listings.borrow_and_update().clone();
        Some((
            Ok(pb::WatchRemoteHostsResponse {
                unchanged: false,
                remote_hosts: hosts.into_iter().map(Into::into).collect(),
            }),
            follower,
        ))
    }))
}
