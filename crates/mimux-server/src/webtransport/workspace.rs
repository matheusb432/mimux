//! Streams this box's workspace records to a peer that pulls them: an announcement, the records
//! changed after the peer's cursor, then each change as it commits.

use std::collections::VecDeque;

use futures_util::stream;
use mimux_application::workspace::{
    get_workspace_store::{self, GetWorkspaceStore},
    list_workspace_records::{self, ListWorkspaceRecords},
};
use mimux_models::workspace::{WorkspaceCursor, WorkspaceSyncRevision};
use mimux_wire::pb;
use tokio::sync::watch;
use tonic::Status;

use super::Updates;
use crate::{connections::ConnectionAccess, state::AppState};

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
    let identity = async {
        let mut connection = state.database.acquire().await?;
        get_workspace_store::execute(GetWorkspaceStore, &mut connection).await
    }
    .await
    .map_err(|error| unavailable(&error))?;
    let announcement = identity.announcement();
    state.workspace.observe(identity.sync_rev);
    let watch = RecordsWatch {
        database: state.database.clone(),
        committed: state.workspace.committed(),
        sent_through: WorkspaceCursor::resume_after(
            request.cursor.map(WorkspaceCursor::from),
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
    database: sqlx::SqlitePool,
    committed: watch::Receiver<WorkspaceSyncRevision>,
    /// The peer holds every record through this revision once it applied what was sent.
    sent_through: WorkspaceSyncRevision,
    /// Responses ready to send, at most one page's.
    pending: VecDeque<pb::WatchWorkspaceResponse>,
}

impl RecordsWatch {
    /// The next response: what is ready, else the records committed past what was sent, a page
    /// at a time; it waits for a commit while nothing is newer, and ends on a failed read.
    async fn next(&mut self) -> Option<Result<pb::WatchWorkspaceResponse, Status>> {
        loop {
            if let Some(response) = self.pending.pop_front() {
                return Some(Ok(response));
            }
            let committed = *self.committed.borrow_and_update();
            if committed <= self.sent_through {
                self.committed.changed().await.ok()?;
            } else if let Err(error) = self.read_page(committed).await {
                return Some(Err(unavailable(&error)));
            }
        }
    }

    async fn read_page(&mut self, through: WorkspaceSyncRevision) -> anyhow::Result<()> {
        let mut connection = self.database.acquire().await?;
        let page = list_workspace_records::execute(
            ListWorkspaceRecords {
                after: self.sent_through,
                through,
            },
            &mut connection,
        )
        .await?;
        self.sent_through = page.through();
        self.pending
            .extend(mimux_wire::workspace_records_responses(&page, through));
        Ok(())
    }
}
