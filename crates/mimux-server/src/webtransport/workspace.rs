//! Streams this box's records of every module to a peer that pulls them: an announcement, the
//! records changed after the peer's cursor, then each change as it commits, with each module's
//! presence list whenever it changes.

use std::collections::VecDeque;

use futures_util::stream;
use mimux_infra::app_db::SqliteAppDb;
use mimux_replica_application::{
    get_replica_store::{self, GetReplicaStore},
    list_replica_records::{self, ListReplicaRecords},
};
use mimux_replica_models::{
    REPLICA_FORMAT, ReplicaAnnouncement, ReplicaCursor, ReplicaSyncRevision,
};
use mimux_wire::pb;
use tokio::sync::watch;
use tonic::Status;

use super::Updates;
use crate::{
    connections::ConnectionAccess,
    state::AppState,
    workspace_replication::{PresenceLists, presence_changes, record_kinds},
};

/// Streams the records to a peer's `mimux workspace watch`, which sends this machine's host
/// credential; a paired device's credential reads nothing, since the records hold every
/// device's credential hash.
pub(super) async fn watch(
    state: &AppState,
    access: &ConnectionAccess,
    request: pb::WatchWorkspaceRequest,
) -> Result<Updates<pb::WatchWorkspaceResponse>, Status> {
    if access.device.is_some() {
        return Err(Status::permission_denied(
            "workspace records answer only this computer's own credential",
        ));
    }
    let identity = get_replica_store::execute(GetReplicaStore, &state.db)
        .await
        .map_err(|error| unavailable(&error))?;
    let announcement = ReplicaAnnouncement {
        machine: identity.machine,
        incarnation: identity.incarnation,
        sync_rev: identity.sync_rev,
        format: REPLICA_FORMAT,
    };
    state.workspace.observe(identity.sync_rev);
    let watch = RecordsWatch {
        db: state.db.clone(),
        committed: state.workspace.committed(),
        presence: state.workspace.presence().local(),
        presence_sent: PresenceLists::new(),
        sent_through: ReplicaCursor::resume_after(
            request.cursor.map(ReplicaCursor::from),
            &announcement,
        ),
        pending: VecDeque::from([pb::WatchWorkspaceResponse {
            response: Some(pb::watch_workspace_response::Response::Announcement(
                pb::WorkspaceAnnouncement {
                    https_origin: state
                        .workspace
                        .announced_origin()
                        .map(|origin| origin.as_str().to_owned()),
                    ..(&announcement).into()
                },
            )),
        }]),
    };
    Ok(Box::pin(stream::unfold(watch, |mut watch| async move {
        let response = watch.next().await?;
        Some((response, watch))
    })))
}

fn unavailable(error: &anyhow::Error) -> Status {
    tracing::warn!(
        error = format!("{error:#}"),
        "serving workspace records failed"
    );
    Status::unavailable("workspace records are unavailable")
}

struct RecordsWatch {
    db: SqliteAppDb,
    committed: watch::Receiver<ReplicaSyncRevision>,
    /// This box's presence lists, which the peer takes whenever one changes.
    presence: watch::Receiver<PresenceLists>,
    /// The presence lists the peer holds from this stream.
    presence_sent: PresenceLists,
    /// The peer holds every record through this revision once it applied what was sent.
    sent_through: ReplicaSyncRevision,
    /// Responses ready to send, at most one page's and one list per module.
    pending: VecDeque<pb::WatchWorkspaceResponse>,
}

impl RecordsWatch {
    /// The next response: what is ready, else the presence lists that changed, else the records
    /// committed past what was sent, a page at a time; it waits for a commit or a presence change
    /// while nothing is newer, and ends on a failed read.
    async fn next(&mut self) -> Option<Result<pb::WatchWorkspaceResponse, Status>> {
        loop {
            if let Some(response) = self.pending.pop_front() {
                return Some(Ok(response));
            }
            let presence = self.presence.borrow_and_update().clone();
            let presence_lists = presence_changes(&self.presence_sent, &presence);
            if !presence_lists.is_empty() {
                self.pending
                    .extend(presence_lists.iter().map(mimux_wire::presence_response));
                self.presence_sent = presence;
                continue;
            }
            let committed = *self.committed.borrow_and_update();
            if committed <= self.sent_through {
                tokio::select! {
                    committed = self.committed.changed() => committed.ok()?,
                    presence = self.presence.changed() => presence.ok()?,
                }
            } else if let Err(error) = self.read_page(committed).await {
                return Some(Err(unavailable(&error)));
            }
        }
    }

    async fn read_page(&mut self, through: ReplicaSyncRevision) -> anyhow::Result<()> {
        let page = list_replica_records::execute(
            ListReplicaRecords {
                after: self.sent_through,
                through,
            },
            &self.db,
            &record_kinds(&self.db)?,
        )
        .await?;
        self.sent_through = page.through();
        self.pending
            .extend(mimux_wire::workspace_records_responses(&page, through));
        Ok(())
    }
}
