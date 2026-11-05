//! Tells clients which cached catalogs to reload after committed changes from any client.

use std::time::Instant;

use futures_util::{StreamExt as _, stream};
use mimux_wire::pb;
use tokio::sync::broadcast::{
    self,
    error::{RecvError, TryRecvError},
};

use super::Updates;
use crate::{
    catalog_revisions::{CatalogRevisions, HeldCatalogs},
    state::{AppState, CommittedChange, CommittedChanges},
};

/// Bounds how many queued announcements one response coalesces, so steady publishing cannot delay
/// it.
const QUEUED_CHANGES_COALESCED_MAX: usize = 64;

/// Names the catalogs that moved since what the client holds, then those each later burst of
/// committed changes moves. Every response carries the revisions it brings the client to, so a
/// reopened stream names only catalogs that moved while it was closed.
pub(super) fn watch(
    state: &AppState,
    request: &pb::WatchCatalogChangesRequest,
) -> Updates<pb::WatchCatalogChangesResponse> {
    let changes = state.committed_changes.clone();
    let receiver = changes.subscribe();
    let initial = {
        let catalogs = changes.catalogs();
        let revisions = catalogs.revisions();
        catalogs
            .changed_since(HeldCatalogs::from(request), Instant::now())
            .response(revisions)
    };
    let sent = initial.revisions.map(CatalogRevisions::from);
    let initial = stream::once(async move { Ok(initial) });
    let later = stream::unfold(
        (receiver, changes, sent),
        |(mut receiver, changes, mut sent)| async move {
            let response = next_changes(&mut receiver, &changes, &mut sent).await?;
            Some((Ok(response), (receiver, changes, sent)))
        },
    );
    Box::pin(initial.chain(later))
}

/// Waits for a change that moves a catalog past `sent`, comparing revisions rather than counting
/// announcements, so coalesced or missed announcements still name every catalog that moved.
async fn next_changes(
    receiver: &mut broadcast::Receiver<CommittedChange>,
    changes: &CommittedChanges,
    sent: &mut Option<CatalogRevisions>,
) -> Option<pb::WatchCatalogChangesResponse> {
    loop {
        match receiver.recv().await {
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return None,
        }
        // The revisions read below cover the rest of the burst.
        for _ in 0..QUEUED_CHANGES_COALESCED_MAX {
            if matches!(
                receiver.try_recv(),
                Err(TryRecvError::Empty | TryRecvError::Closed)
            ) {
                break;
            }
        }
        let catalogs = changes.catalogs();
        let revisions = catalogs.revisions();
        let held = sent.map_or(HeldCatalogs::Unknown, HeldCatalogs::Revisions);
        let named = catalogs.changed_since(held, Instant::now());
        drop(catalogs);
        if named.is_empty() {
            continue;
        }
        *sent = Some(revisions);
        return Some(named.response(revisions));
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ProfileId;

    use super::*;

    #[tokio::test]
    async fn a_burst_of_changes_names_its_catalogs_once() {
        let changes = CommittedChanges::default();
        let mut receiver = changes.subscribe();
        let mut sent = Some(changes.catalogs().revisions());
        for change in [
            CommittedChange::ProjectTerminalTabs,
            CommittedChange::TerminalConfiguration,
            CommittedChange::ProjectCatalog,
            CommittedChange::ProfileMembership(ProfileId::try_new(1).unwrap()),
        ] {
            changes.publish(change);
        }

        let burst = next_changes(&mut receiver, &changes, &mut sent)
            .await
            .unwrap();
        assert!(burst.profiles && burst.projects && burst.terminal_configuration);
        changes.publish(CommittedChange::SystemSettings);
        changes.publish(CommittedChange::ProfileSettings);
        let next = next_changes(&mut receiver, &changes, &mut sent)
            .await
            .unwrap();
        assert!(next.profiles && !next.projects && !next.terminal_configuration);
        assert_eq!(next.revisions.map(CatalogRevisions::from), sent);
    }

    #[tokio::test]
    async fn changes_that_move_no_catalog_send_nothing() {
        let changes = CommittedChanges::default();
        let mut receiver = changes.subscribe();
        let mut sent = Some(changes.catalogs().revisions());
        changes.publish(CommittedChange::PushSubscriptions);
        changes.publish(CommittedChange::SystemSettings);
        let waited = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            next_changes(&mut receiver, &changes, &mut sent),
        )
        .await;
        assert!(waited.is_err());
    }
}
