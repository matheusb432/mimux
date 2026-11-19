//! Follows the tasks module's task changes while a Tasks section shows and the page is visible,
//! counting each change to the section's project, so its list reads again.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_wire::pb::{WatchTaskChangesStreamRequest, stream_open};
use pwf_models::{project::ProjectId, task::TaskId};
use pwf_wire::pb::{WatchTaskChangesResponse, watch_task_changes_response::Event};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration, now_ms},
    grpc::RequestError,
    streaming::{Updates, reconnect_backoff::ReconnectBackoff},
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server without the tasks module closes the stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

/// Counts the changes to `project`'s tasks, and each opening of the stream, since changes made
/// while it was closed went unseen.
pub(crate) fn use_task_changes(project: ProjectId) -> ReadSignal<u64> {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let revision = RwSignal::new(0_u64);
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            let project = project.clone();
            spawn_local(async move {
                let _ =
                    Abortable::new(follow_changes(grpc_client, project, revision), registration)
                        .await;
            });
        }
        generation
    });
    on_cleanup(move || abort_stream(abort_handle));
    revision.read_only()
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn follow_changes(grpc_client: MimuxClient, project: ProjectId, revision: RwSignal<u64>) {
    let mut backoff = ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    let mut opened_before = false;
    loop {
        let updates = Updates::<WatchTaskChangesResponse>::open(
            grpc_client.clone(),
            stream_open::Request::TaskChanges(WatchTaskChangesStreamRequest { after_seq: None }),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                if opened_before {
                    revision.try_update(|revision| *revision += 1);
                }
                opened_before = true;
                let opened_at = now_ms();
                consume_changes(updates, &project, revision).await;
                Some(now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning(
                    "opening task changes stream failed",
                    RequestError::from(error),
                );
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_changes(
    mut updates: Updates<WatchTaskChangesResponse>,
    project: &ProjectId,
    revision: RwSignal<u64>,
) {
    loop {
        match updates.message().await {
            Ok(Some(WatchTaskChangesResponse {
                event: Some(Event::Changes(batch)),
            })) => {
                let touches_project = batch.changes.iter().any(|change| {
                    TaskId::try_new(&change.task_id).is_ok_and(|id| id.project_id() == project)
                });
                if touches_project {
                    revision.try_update(|revision| *revision += 1);
                }
            }
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(error) => {
                log_warning("task changes stream failed", RequestError::from(error));
                return;
            }
        }
    }
}
