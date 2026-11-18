//! Replays request IDs and records the change each task mutation commits.
//! Callers hold the mutation guard so that sequence order matches file-write order.

use std::{num::NonZeroUsize, sync::Arc, time::Duration};

use pwf_application::task::{
    read_task_changes::{self, ReadTaskChanges, ReadTaskChangesError, TaskChangePage},
    record_task_change::{self, RecordTaskChange},
    replay_task_request::{self, ReplayTaskRequestError},
};
use pwf_wire::{
    change::{
        BOX_NAME_METADATA_KEY, BoxName, ChangeSeq, TaskChange, TaskChangeEvent, TaskChangeKind,
        TaskRequest,
    },
    pb,
    task::TaskMutationSummary,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, broadcast, mpsc, watch};
use tonic::{Status, metadata::MetadataMap};

use crate::AppState;

pub(crate) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const LIVE_CHANGES_BUFFER: usize = 256;
const WATCHERS_MAX: usize = 64;
const WATCH_STREAM_BUFFER: usize = 16;
const WATCH_PAGE_SIZE: NonZeroUsize = NonZeroUsize::new(256).unwrap();

type WatchItem = Result<pb::WatchTaskChangesResponse, Status>;

/// Fans committed changes out to watch streams and ends them when the server shuts down.
#[derive(Clone)]
pub(crate) struct TaskChangeHub {
    live: broadcast::Sender<TaskChange>,
    watchers: Arc<Semaphore>,
    closing: Arc<watch::Sender<bool>>,
    heartbeat: Duration,
}

impl TaskChangeHub {
    pub(crate) fn new(heartbeat: Duration) -> Self {
        Self {
            live: broadcast::channel(LIVE_CHANGES_BUFFER).0,
            watchers: Arc::new(Semaphore::new(WATCHERS_MAX)),
            closing: Arc::new(watch::channel(false).0),
            heartbeat,
        }
    }

    /// Callers publish in commit order while holding the mutation guard.
    pub(crate) fn publish(&self, change: TaskChange) {
        // No subscribers is not an error.
        let _ = self.live.send(change);
    }

    pub(crate) fn close(&self) {
        self.closing.send_replace(true);
    }
}

/// Subscribes before replaying retained changes after `after`, so no commit falls between the
/// replay and the live feed. Cursor errors are returned before the stream starts.
pub(crate) async fn watch(
    state: &AppState,
    after: Option<ChangeSeq>,
) -> Result<mpsc::Receiver<WatchItem>, Status> {
    let hub = &state.task_change_hub;
    let permit = Arc::clone(&hub.watchers)
        .try_acquire_owned()
        .map_err(|_| Status::resource_exhausted("too many task change watchers are connected"))?;
    let live = hub.live.subscribe();
    let page = read_page(state, after).await?;
    let (sender, receiver) = mpsc::channel(WATCH_STREAM_BUFFER);
    tokio::spawn(stream_changes(state.clone(), live, page, sender, permit));
    Ok(receiver)
}

async fn read_page(state: &AppState, after: Option<ChangeSeq>) -> Result<TaskChangePage, Status> {
    let query = ReadTaskChanges {
        after,
        limit: WATCH_PAGE_SIZE,
    };
    read_task_changes::execute(&query, &state.task_changes)
        .await
        .map_err(|error| match error {
            ReadTaskChangesError::OutOfRange { .. } => Status::out_of_range(error.to_string()),
            ReadTaskChangesError::Log(_) => Status::internal(error.to_string()),
        })
}

enum Wake {
    Closing,
    Live(Result<TaskChange, broadcast::error::RecvError>),
    Heartbeat,
}

struct WatchStream {
    sender: mpsc::Sender<WatchItem>,
    closing: watch::Receiver<bool>,
    delivered: ChangeSeq,
}

impl WatchStream {
    /// Returns false once the client or the server ends the stream.
    async fn send(&mut self, event: TaskChangeEvent) -> bool {
        tokio::select! {
            biased;
            _ = self.closing.wait_for(|closing| *closing) => false,
            sent = self.sender.send(Ok(event.into())) => sent.is_ok(),
        }
    }

    async fn deliver(&mut self, changes: Vec<TaskChange>) -> bool {
        let Some(last) = changes.last().map(|change| change.seq) else {
            return true;
        };
        let delivered = self.send(TaskChangeEvent::Changes(changes)).await;
        if delivered {
            self.delivered = last;
        }
        delivered
    }

    /// Delivers every retained change after the last delivered one, one page per message.
    async fn catch_up(&mut self, state: &AppState, mut page: TaskChangePage) -> bool {
        loop {
            let complete = page.changes.len() < WATCH_PAGE_SIZE.get();
            if !self.deliver(page.changes).await {
                return false;
            }
            if complete {
                return true;
            }
            page = match read_page(state, Some(self.delivered)).await {
                Ok(page) => page,
                Err(status) => {
                    let _ = self.sender.try_send(Err(status));
                    return false;
                }
            };
        }
    }

    async fn catch_up_from_log(&mut self, state: &AppState) -> bool {
        match read_page(state, Some(self.delivered)).await {
            Ok(page) => self.catch_up(state, page).await,
            Err(status) => {
                let _ = self.sender.try_send(Err(status));
                false
            }
        }
    }

    /// Batches the live changes already waiting, or rereads the log when the feed skipped any.
    async fn deliver_live(
        &mut self,
        state: &AppState,
        first: TaskChange,
        live: &mut broadcast::Receiver<TaskChange>,
    ) -> bool {
        let mut changes = vec![first];
        let mut complete = true;
        while changes.len() < WATCH_PAGE_SIZE.get() {
            match live.try_recv() {
                Ok(change) => changes.push(change),
                Err(broadcast::error::TryRecvError::Lagged(_)) => complete = false,
                Err(
                    broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed,
                ) => break,
            }
        }
        changes.retain(|change| change.seq > self.delivered);
        let consecutive = changes
            .iter()
            .zip(1..)
            .all(|(change, offset)| change.seq.get() == self.delivered.get() + offset);
        if complete && consecutive {
            self.deliver(changes).await
        } else {
            self.catch_up_from_log(state).await
        }
    }

    async fn heartbeat(&mut self) -> bool {
        let through = self.delivered;
        self.send(TaskChangeEvent::Heartbeat { through }).await
    }
}

async fn stream_changes(
    state: AppState,
    mut live: broadcast::Receiver<TaskChange>,
    page: TaskChangePage,
    sender: mpsc::Sender<WatchItem>,
    _permit: OwnedSemaphorePermit,
) {
    let heartbeat = state.task_change_hub.heartbeat;
    let mut stream = WatchStream {
        sender,
        closing: state.task_change_hub.closing.subscribe(),
        delivered: page.after,
    };
    if !stream.catch_up(&state, page).await || !stream.heartbeat().await {
        return;
    }
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + heartbeat, heartbeat);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let wake = tokio::select! {
            biased;
            _ = stream.closing.wait_for(|closing| *closing) => Wake::Closing,
            () = stream.sender.closed() => return,
            received = live.recv() => Wake::Live(received),
            _ = ticker.tick() => Wake::Heartbeat,
        };
        let progressed = match wake {
            Wake::Closing => {
                let _ = stream
                    .sender
                    .try_send(Err(Status::unavailable("pwf-server is shutting down")));
                false
            }
            Wake::Live(Ok(change)) => stream.deliver_live(&state, change, &mut live).await,
            Wake::Live(Err(broadcast::error::RecvError::Lagged(_))) => {
                stream.catch_up_from_log(&state).await
            }
            Wake::Live(Err(broadcast::error::RecvError::Closed)) => false,
            Wake::Heartbeat => stream.heartbeat().await,
        };
        if !progressed {
            return;
        }
    }
}

/// Reads the optional sender box name that attributes this request's changes.
pub(crate) fn request_box_name(metadata: &MetadataMap) -> Result<Option<BoxName>, Status> {
    metadata
        .get(BOX_NAME_METADATA_KEY)
        .map(|value| {
            value
                .to_str()
                .ok()
                .and_then(|value| BoxName::try_new(value).ok())
                .ok_or_else(|| {
                    Status::invalid_argument(format!("invalid {BOX_NAME_METADATA_KEY} metadata"))
                })
        })
        .transpose()
}

/// Returns the stored result when this request ID was already applied.
pub(crate) async fn replay(
    state: &AppState,
    request: Option<&TaskRequest>,
) -> Result<Option<TaskMutationSummary>, Status> {
    let Some(request) = request else {
        return Ok(None);
    };
    replay_task_request::execute(request, &state.task_changes)
        .await
        .map_err(|error| match error {
            ReplayTaskRequestError::Reused { .. } => Status::already_exists(error.to_string()),
            ReplayTaskRequestError::Log(_) => Status::internal(error.to_string()),
        })
}

/// Who and which request caused a mutation.
pub(crate) struct Attribution {
    pub(crate) box_name: Option<BoxName>,
    pub(crate) request: Option<TaskRequest>,
}

impl Attribution {
    pub(crate) fn from_box(box_name: Option<BoxName>) -> Self {
        Self {
            box_name,
            request: None,
        }
    }
}

/// Records a committed mutation. The mutation already succeeded, so a recording failure is
/// logged instead of returned; the file watcher still reports the edit.
pub(crate) async fn record(
    state: &AppState,
    task: Option<&TaskMutationSummary>,
    kind: TaskChangeKind,
    attribution: Attribution,
) {
    let Some(task) = task else {
        return;
    };
    if kind == TaskChangeKind::Deleted || task.status.is_closed() {
        state.task_claims.release_closed(&task.id);
    }
    let command = RecordTaskChange {
        task: task.clone(),
        kind,
        box_name: attribution.box_name,
        request: attribution.request,
    };
    match record_task_change::execute(command, &state.store, &state.projects, &state.task_changes)
        .await
    {
        Ok(change) => state.task_change_hub.publish(change),
        Err(error) => tracing::error!(task_id = %task.id, %error, "recording a task change failed"),
    }
}

#[cfg(test)]
mod tests;
