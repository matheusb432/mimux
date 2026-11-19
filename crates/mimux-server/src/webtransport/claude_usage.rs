//! Publishes this machine's Claude usage snapshots with the account choice native surfaces saved.

use futures_util::stream;
use mimux_wire::{pb, usage_display::ShownUsage};

use super::Updates;
use crate::state::AppState;

pub(super) fn watch(state: &AppState) -> Updates<pb::WatchUsageResponse> {
    let mut usage = state.claude_usage.subscribe();
    let accounts_shown = state.usage_display.subscribe();
    usage.mark_changed();
    Box::pin(stream::unfold(
        (usage, accounts_shown),
        |(mut usage, mut accounts_shown)| async move {
            tokio::select! {
                changed = usage.changed() => changed.ok()?,
                changed = accounts_shown.changed() => changed.ok()?,
            }
            let response = ShownUsage::encode(
                &usage.borrow_and_update(),
                &accounts_shown.borrow_and_update(),
            );
            Some((Ok(response), (usage, accounts_shown)))
        },
    ))
}
