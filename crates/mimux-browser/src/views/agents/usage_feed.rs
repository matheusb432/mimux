//! Follows every account's usage, with the account choice native surfaces saved on the server's
//! machine, while the calling view lives and the page is visible.

use std::rc::Rc;

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_wire::{
    pb::{WatchUsageRequest, WatchUsageResponse, stream_open},
    usage_display::ShownUsage,
};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration},
    grpc::RequestError,
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::Updates,
    wire_contract::use_wire_contract_check,
};

const USAGE_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("usage");

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server before usage closes its stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

/// What the usage stream showed.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum UsageFeed {
    #[default]
    Loading,
    Known(ShownUsage),
    /// The server offers no usage, or its stream failed before the first update.
    Absent,
}

impl UsageFeed {
    pub(crate) const fn known(&self) -> Option<&ShownUsage> {
        match self {
            Self::Known(usage) => Some(usage),
            Self::Loading | Self::Absent => None,
        }
    }
}

/// The latest usage, starting from the snapshot's.
pub(crate) fn use_usage_feed() -> ReadSignal<UsageFeed> {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let snapshot = expect_context::<SnapshotStore>();
    let request_wire_contract_check = use_wire_contract_check();
    let feed = RwSignal::new(
        snapshot
            .restore::<WatchUsageResponse>(USAGE_SNAPSHOT)
            .and_then(|response| ShownUsage::try_from(response).ok())
            .map_or_default(UsageFeed::Known),
    );
    snapshot.follow(
        USAGE_SNAPSHOT,
        move || feed.track(),
        move || {
            feed.try_with_untracked(|usage| {
                usage
                    .known()
                    .map(|usage| ShownUsage::encode(&usage.usage, &usage.accounts_shown))
            })
            .flatten()
        },
    );
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    // Known usage stays on screen until a new stream replaces it, so the strip never collapses
    // while the server is away.
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let follow = follow_usage(
                grpc_client.clone(),
                feed,
                Rc::clone(&request_wire_contract_check),
            );
            spawn_local(async move {
                let _ = Abortable::new(follow, registration).await;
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

/// Reopens the stream with backoff; a frame or usage this page cannot decode asks
/// `request_wire_contract_check` whether the server was updated, so a stale page reloads.
async fn follow_usage(
    grpc_client: MimuxClient,
    feed: RwSignal<UsageFeed>,
    request_wire_contract_check: Rc<dyn Fn()>,
) {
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
                consume_usage(updates, feed, request_wire_contract_check.as_ref()).await;
                Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                if error.code() == tonic::Code::DataLoss {
                    request_wire_contract_check();
                }
                log_warning("opening usage stream failed", RequestError::from(error));
                None
            }
        };
        if feed.with_untracked(|feed| *feed == UsageFeed::Loading) {
            feed.set(UsageFeed::Absent);
        }
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_usage(
    mut updates: Updates<WatchUsageResponse>,
    feed: RwSignal<UsageFeed>,
    request_wire_contract_check: &dyn Fn(),
) {
    loop {
        match updates.message().await {
            Ok(Some(response)) => match ShownUsage::try_from(response) {
                Ok(snapshot) => feed.set(UsageFeed::Known(snapshot)),
                Err(error) => {
                    request_wire_contract_check();
                    log_warning("decoding usage failed", error);
                    return;
                }
            },
            Ok(None) => return,
            Err(error) => {
                if error.code() == tonic::Code::DataLoss {
                    request_wire_contract_check();
                }
                log_warning("usage stream failed", RequestError::from(error));
                return;
            }
        }
    }
}
