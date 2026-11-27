//! Follows the tasks module's task changes while a tasks sheet shows and the page is visible,
//! counting each change to the sheet's project, so its list reads again.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::GatewayMachine;
use mimux_wire::pb::{WatchTaskChangesStreamRequest, stream_open};
use pwf_models::{project::ProjectId, task::TaskId};
use pwf_wire::pb::{WatchTaskChangesResponse, watch_task_changes_response::Event};

use crate::shared::streaming::{
    FeedUpdate,
    visible_feed::{UndecodableUpdate, VisibleFeed, follow_while_visible},
};

/// Counts the changes to `project`'s tasks, and each opening of the stream, since changes made
/// while it was closed went unseen.
pub(crate) fn use_task_changes(project: ProjectId) -> ReadSignal<u64> {
    let revision = RwSignal::new(0_u64);
    follow_while_visible(move || TaskChangesStream {
        project: project.clone(),
        revision,
        opened_before: false,
    });
    revision.read_only()
}

struct TaskChangesStream {
    project: ProjectId,
    revision: RwSignal<u64>,
    opened_before: bool,
}

impl TaskChangesStream {
    fn count_change(&self) {
        self.revision.try_update(|revision| *revision += 1);
    }
}

impl VisibleFeed for TaskChangesStream {
    type Message = WatchTaskChangesResponse;
    const NAME: &'static str = "task changes";
    /// A server without the tasks module closes the stream at once, so reopening backs off this
    /// far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, _client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::TaskChanges(WatchTaskChangesStreamRequest { after_seq: None })
    }

    fn opened(&mut self, _gateway: &GatewayMachine) {
        if self.opened_before {
            self.count_change();
        }
        self.opened_before = true;
    }

    fn receive(
        &mut self,
        _gateway: &GatewayMachine,
        update: FeedUpdate<WatchTaskChangesResponse>,
    ) -> Result<(), UndecodableUpdate> {
        if let Some(Event::Changes(batch)) = update.message.event
            && batch.changes.iter().any(|change| {
                TaskId::try_new(&change.task_id).is_ok_and(|id| id.project_id() == &self.project)
            })
        {
            self.count_change();
        }
        Ok(())
    }
}
