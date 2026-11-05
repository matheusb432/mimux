//! Follows every Claude account's usage while the calling view lives and the page is visible.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::claude_usage::ClaudeUsageSnapshot;
use mimux_wire::pb::{WatchUsageRequest, WatchUsageResponse, stream_open};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration},
    grpc::RequestError,
    streaming::Updates,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server before usage closes its stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

/// The latest usage, or nothing while it loads or the server offers none.
pub(crate) fn use_usage_feed() -> ReadSignal<Option<ClaudeUsageSnapshot>> {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let feed = RwSignal::new(None);
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        feed.set(None);
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            spawn_local(async move {
                let _ = Abortable::new(follow_usage(grpc_client, feed), registration).await;
            });
        }
        generation
    });
    on_cleanup(move || abort_stream(abort_handle));
    feed.read_only()
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn follow_usage(grpc_client: MimuxClient, feed: RwSignal<Option<ClaudeUsageSnapshot>>) {
    let mut backoff = crate::shared::streaming::reconnect_backoff::ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    loop {
        let updates = Updates::<WatchUsageResponse>::open(
            grpc_client.clone(),
            stream_open::Request::Usage(WatchUsageRequest {}),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                let opened_at = crate::shared::foreground::now_ms();
                consume_usage(updates, feed).await;
                Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning("opening usage stream failed", RequestError::from(error));
                None
            }
        };
        feed.set(None);
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_usage(
    mut updates: Updates<WatchUsageResponse>,
    feed: RwSignal<Option<ClaudeUsageSnapshot>>,
) {
    loop {
        match updates.message().await {
            Ok(Some(response)) => match ClaudeUsageSnapshot::try_from(response) {
                Ok(snapshot) => feed.set(Some(snapshot)),
                Err(error) => {
                    log_warning("decoding usage failed", error);
                    return;
                }
            },
            Ok(None) => return,
            Err(error) => {
                log_warning("usage stream failed", RequestError::from(error));
                return;
            }
        }
    }
}
