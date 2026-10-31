//! Publishes this machine's Claude usage snapshots.

use futures_util::stream;
use mimux_wire::pb;

use super::Updates;
use crate::state::AppState;

pub(super) fn watch(state: &AppState) -> Updates<pb::WatchUsageResponse> {
    let mut receiver = state.claude_usage.subscribe();
    receiver.mark_changed();
    Box::pin(stream::unfold(receiver, |mut receiver| async move {
        receiver.changed().await.ok()?;
        let response = pb::WatchUsageResponse::from(&*receiver.borrow_and_update());
        Some((Ok(response), receiver))
    }))
}
