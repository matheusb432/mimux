//! Tells clients which cached catalogs to reload after committed changes from any client.

use futures_util::{StreamExt as _, stream};
use mimux_wire::pb::WatchCatalogChangesResponse;
use tokio::sync::broadcast::{
    self,
    error::{RecvError, TryRecvError},
};

use super::Updates;
use crate::state::{AppState, CommittedChange};

/// Bounds how many queued changes one response coalesces, so steady publishing cannot delay it.
const QUEUED_CHANGES_COALESCED_MAX: usize = 64;

/// Names every catalog first, then the catalogs touched by each burst of committed changes.
pub(super) fn watch(state: &AppState) -> Updates<WatchCatalogChangesResponse> {
    let receiver = state.committed_changes.subscribe();
    let initial = stream::once(async { Ok(every_catalog()) });
    let changes = stream::unfold(receiver, |mut receiver| async move {
        let changes = next_changes(&mut receiver).await?;
        Some((Ok(changes), receiver))
    });
    Box::pin(initial.chain(changes))
}

async fn next_changes(
    receiver: &mut broadcast::Receiver<CommittedChange>,
) -> Option<WatchCatalogChangesResponse> {
    let mut changes = WatchCatalogChangesResponse::default();
    while changes == WatchCatalogChangesResponse::default() {
        match receiver.recv().await {
            Ok(change) => include_change(&mut changes, change),
            Err(RecvError::Lagged(_)) => changes = every_catalog(),
            Err(RecvError::Closed) => return None,
        }
    }
    for _ in 0..QUEUED_CHANGES_COALESCED_MAX {
        match receiver.try_recv() {
            Ok(change) => include_change(&mut changes, change),
            Err(TryRecvError::Lagged(_)) => changes = every_catalog(),
            Err(TryRecvError::Empty | TryRecvError::Closed) => break,
        }
    }
    Some(changes)
}

fn include_change(changes: &mut WatchCatalogChangesResponse, change: CommittedChange) {
    match change {
        CommittedChange::ProfileMembership(_) | CommittedChange::ProfileSettings => {
            changes.profiles = true;
        }
        CommittedChange::ProjectCatalog => changes.projects = true,
        CommittedChange::TerminalConfiguration => changes.terminal_configuration = true,
        CommittedChange::ProjectTerminalTabs
        | CommittedChange::PushSubscriptions
        | CommittedChange::SystemSettings => {}
    }
}

const fn every_catalog() -> WatchCatalogChangesResponse {
    WatchCatalogChangesResponse {
        profiles: true,
        projects: true,
        terminal_configuration: true,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileId;

    use super::*;

    #[tokio::test]
    async fn a_burst_of_changes_names_its_catalogs_once() {
        let (sender, mut receiver) = broadcast::channel(8);
        for change in [
            CommittedChange::ProjectTerminalTabs,
            CommittedChange::TerminalConfiguration,
            CommittedChange::ProjectCatalog,
            CommittedChange::ProfileMembership(ProfileId::try_new(1).unwrap()),
        ] {
            sender.send(change).unwrap();
        }

        assert_eq!(
            next_changes(&mut receiver).await,
            Some(every_catalog()),
            "the leading tab change names no catalog and must not end the burst early"
        );
        sender.send(CommittedChange::ProfileSettings).unwrap();
        assert_eq!(
            next_changes(&mut receiver).await,
            Some(WatchCatalogChangesResponse {
                profiles: true,
                ..WatchCatalogChangesResponse::default()
            })
        );
    }

    #[tokio::test]
    async fn missed_changes_name_every_catalog() {
        let (sender, mut receiver) = broadcast::channel(1);
        sender.send(CommittedChange::SystemSettings).unwrap();
        sender.send(CommittedChange::PushSubscriptions).unwrap();

        assert_eq!(next_changes(&mut receiver).await, Some(every_catalog()));
    }
}
