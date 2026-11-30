//! Streams this box's records of every module to a peer that pulls them: an announcement, the
//! records changed after the peer's cursor, then each change as it commits, with each module's
//! presence list whenever it changes. As this box goes down, the stream ends once the peer
//! confirmed the list that says so.

use std::{collections::VecDeque, time::Duration};

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_infra::app_db::SqliteAppDb;
use mimux_replica_application::{
    get_replica_store::{self, GetReplicaStore},
    list_replica_records::{self, ListReplicaRecords},
};
use mimux_replica_models::{
    MachineName, REPLICA_FORMAT, RecordPage, ReplicaAnnouncement, ReplicaCursor,
    ReplicaSyncRevision,
};
use mimux_wire::pb;
use prost::Message as _;
use tokio::sync::watch;
use tonic::Status;

use super::{FeedFrameEncoder, StreamSocket, StreamWriter, end_updates, send_update};
use crate::{
    connections::ConnectionAccess,
    state::AppState,
    workspace_replication::{
        LocalPresence, PresenceConfirmation, PresenceDelivery, PresenceLists, PresenceRevision,
        presence_changes, record_kinds,
    },
};

/// Bounds the wait for a peer's transport to take the end of its stream.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Streams the records to a peer's `mimux workspace watch`, which sends this machine's host
/// credential; a paired device's credential reads nothing, since the records hold every
/// device's credential hash. A peer watching shows the boxes reach each other, so this box's
/// observers that wait out a retry delay try their peers at once.
pub(super) async fn serve(
    mut socket: StreamSocket,
    mut feed: FeedFrameEncoder,
    state: &AppState,
    access: &ConnectionAccess,
    request: pb::WatchWorkspaceRequest,
) {
    let mut watch = match watch(state, access, request).await {
        Ok(watch) => watch,
        Err(error) => return end_updates(socket, Err(error)).await,
    };
    loop {
        tokio::select! {
            frame = socket.reader.next() => {
                let Some(Ok(frame)) = frame else { return };
                if !watch.take_acknowledgement(&frame) {
                    return;
                }
            }
            next = watch.next() => match next {
                Next::Response(response) => {
                    match send_update(&mut socket.writer, &mut feed, &response).await {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(error) => return end_updates(socket, Err(error)).await,
                    }
                }
                Next::Failed(error) => return end_updates(socket, Err(error)).await,
                Next::Parted(revision) => {
                    if !watch.presence_delivery.is_acknowledged()
                        && drained(&mut socket.writer).await
                    {
                        watch.presence_delivery.confirm(revision);
                    }
                    return end_updates(socket, Ok(())).await;
                }
                Next::Stopped => return end_updates(socket, Ok(())).await,
            },
        }
    }
}

/// Ends the stream, returning whether the peer's transport took all of it, which the peer can read
/// even once its connection closed.
async fn drained(writer: &mut StreamWriter) -> bool {
    tokio::time::timeout(DRAIN_TIMEOUT, async {
        writer.close().await.is_ok()
            && matches!(
                writer.get_mut().stream_mut().stopped().await,
                wtransport::error::StreamWriteError::Closed
            )
    })
    .await
    .unwrap_or(false)
}

async fn watch(
    state: &AppState,
    access: &ConnectionAccess,
    request: pb::WatchWorkspaceRequest,
) -> Result<RecordsWatch, Status> {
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
    state.workspace.end_retry_delays();
    let confirmation = request
        .acknowledging_machine
        .and_then(|machine| MachineName::try_new(machine).ok())
        .map_or(
            PresenceConfirmation::Drained,
            PresenceConfirmation::AcknowledgedBy,
        );
    Ok(RecordsWatch {
        db: state.db.clone(),
        committed: state.workspace.committed(),
        presence: state.workspace.presence().local(),
        presence_sent: PresenceLists::new(),
        presence_delivery: state.workspace.presence().deliver(confirmation),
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
    })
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
    presence: watch::Receiver<LocalPresence>,
    /// The presence lists the peer holds from this stream.
    presence_sent: PresenceLists,
    /// Reports the revision of this box's lists the peer confirmed.
    presence_delivery: PresenceDelivery,
    /// The peer holds every record through this revision once it applied what was sent.
    sent_through: ReplicaSyncRevision,
    /// Responses ready to send, at most one page's and one list per module.
    pending: VecDeque<pb::WatchWorkspaceResponse>,
}

/// What a stream does next.
enum Next {
    Response(pb::WatchWorkspaceResponse),
    Failed(Status),
    /// This box goes down, and nothing more is sent than the lists of this revision, which a peer
    /// that acknowledges them acknowledged.
    Parted(PresenceRevision),
    /// The server stopped publishing.
    Stopped,
}

impl RecordsWatch {
    /// What is ready, else the presence lists that changed, else the records committed past what
    /// was sent, a page at a time; it waits for a commit or a presence change while nothing is
    /// newer, and a presence change passes a page still being read.
    async fn next(&mut self) -> Next {
        loop {
            if let Some(response) = self.pending.pop_front() {
                return Next::Response(response);
            }
            let presence = self.presence.borrow_and_update().clone();
            if self.prepare_presence(&presence) {
                continue;
            }
            if let Some(parting) = presence.parting {
                return self.part(parting).await;
            }
            let committed = *self.committed.borrow_and_update();
            match self.newer_page(committed).await {
                Ok(Some(page)) => {
                    self.sent_through = page.through();
                    self.pending
                        .extend(mimux_wire::workspace_records_responses(&page, committed));
                }
                Ok(None) => {}
                Err(end) => return end,
            }
        }
    }

    /// Waits for a peer that acknowledges to acknowledge the lists of `parting`.
    async fn part(&self, parting: PresenceRevision) -> Next {
        if self.presence_delivery.is_acknowledged() {
            self.presence_delivery.confirmed(parting).await;
        }
        Next::Parted(parting)
    }

    /// The next page of records through `committed` past what was sent, or `None` once there may be
    /// something newer to send first.
    async fn newer_page(
        &mut self,
        committed: ReplicaSyncRevision,
    ) -> Result<Option<RecordPage>, Next> {
        if committed <= self.sent_through {
            let published = tokio::select! {
                committed = self.committed.changed() => committed,
                presence = self.presence.changed() => presence,
            };
            return published.map(|()| None).map_err(|_| Next::Stopped);
        }
        tokio::select! {
            Ok(()) = self.presence.changed() => Ok(None),
            page = read_page(&self.db, self.sent_through, committed) => {
                page.map(Some).map_err(|error| Next::Failed(unavailable(&error)))
            }
        }
    }

    /// Readies the lists that changed, asking a peer that acknowledges them to with the last of
    /// them, and returns whether any did.
    fn prepare_presence(&mut self, presence: &LocalPresence) -> bool {
        let mut lists = presence_changes(&self.presence_sent, &presence.lists);
        self.presence_sent.clone_from(&presence.lists);
        self.presence_delivery.hand(presence.revision);
        let last = lists.pop();
        self.pending.extend(
            lists
                .iter()
                .map(|list| mimux_wire::presence_response(list, None)),
        );
        let acknowledgement = self
            .presence_delivery
            .is_acknowledged()
            .then(|| presence.revision.get());
        self.pending.extend(
            last.iter()
                .map(|list| mimux_wire::presence_response(list, acknowledgement)),
        );
        last.is_some()
    }

    /// Takes the peer's acknowledgement in `frame`; returns whether it is one this stream expects.
    fn take_acknowledgement(&self, frame: &[u8]) -> bool {
        let acknowledges = self.presence_delivery.is_acknowledged();
        match pb::WorkspacePresenceAcknowledgement::decode(frame) {
            Ok(pb::WorkspacePresenceAcknowledgement { acknowledgement }) if acknowledges => {
                self.presence_delivery
                    .confirm(PresenceRevision::new(acknowledgement));
                true
            }
            _ => false,
        }
    }
}

async fn read_page(
    db: &SqliteAppDb,
    after: ReplicaSyncRevision,
    through: ReplicaSyncRevision,
) -> anyhow::Result<RecordPage> {
    list_replica_records::execute(
        ListReplicaRecords { after, through },
        db,
        &record_kinds(db)?,
    )
    .await
}
