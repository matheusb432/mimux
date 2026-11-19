//! Follows the git module's branch state while Home shows it and the page is visible.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use gtl_models::projects::branches::ProjectBranchesSnapshot;
use gtl_wire::{proto::project_branches::decode_snapshot, v1::WatchProjectBranchesResponse};
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_wire::pb::{WatchGitBranchesRequest, stream_open};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration, now_ms},
    grpc::RequestError,
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{Updates, reconnect_backoff::ReconnectBackoff},
};

const BRANCHES_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("git_branches");

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server without the git module closes the stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

/// What the branch state stream showed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum BranchesFeed {
    #[default]
    Loading,
    Known(ProjectBranchesSnapshot),
    /// The server runs no git module, or its stream failed before the first state.
    Absent,
}

/// The latest branch state, starting from the snapshot's.
pub(crate) fn use_branches_feed() -> ReadSignal<BranchesFeed> {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let snapshot = expect_context::<SnapshotStore>();
    let feed = RwSignal::new(
        snapshot
            .restore::<WatchProjectBranchesResponse>(BRANCHES_SNAPSHOT)
            .and_then(|response| decode_snapshot(response).ok())
            .map_or_default(BranchesFeed::Known),
    );
    snapshot.follow(
        BRANCHES_SNAPSHOT,
        move || feed.track(),
        move || {
            feed.try_with_untracked(|feed| match feed {
                BranchesFeed::Known(snapshot) => {
                    Some(gtl_wire::proto::project_branches::encode_snapshot(snapshot))
                }
                BranchesFeed::Loading | BranchesFeed::Absent => None,
            })
            .flatten()
        },
    );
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
            spawn_local(async move {
                let _ = Abortable::new(follow_branches(grpc_client, feed), registration).await;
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

async fn follow_branches(grpc_client: MimuxClient, feed: RwSignal<BranchesFeed>) {
    let mut backoff = ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    loop {
        let updates = Updates::<WatchProjectBranchesResponse>::open(
            grpc_client.clone(),
            stream_open::Request::GitBranches(WatchGitBranchesRequest {}),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                let opened_at = now_ms();
                consume_branches(updates, feed).await;
                Some(now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning(
                    "opening branch state stream failed",
                    RequestError::from(error),
                );
                None
            }
        };
        if feed.get_untracked() == BranchesFeed::Loading {
            feed.set(BranchesFeed::Absent);
        }
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_branches(
    mut updates: Updates<WatchProjectBranchesResponse>,
    feed: RwSignal<BranchesFeed>,
) {
    loop {
        match updates.message().await {
            Ok(Some(response)) => match decode_snapshot(response) {
                Ok(snapshot) => feed.set(BranchesFeed::Known(snapshot)),
                Err(error) => {
                    log_warning("decoding branch state failed", error);
                    return;
                }
            },
            Ok(None) => return,
            Err(error) => {
                log_warning("branch state stream failed", RequestError::from(error));
                return;
            }
        }
    }
}
