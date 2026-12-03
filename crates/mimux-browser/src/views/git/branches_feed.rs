//! Follows the git module's branch state while Home shows it and the page is visible, and asks
//! the server to fetch from GitHub each time Home's Branches section comes into view.

use gtl_models::projects::branches::ProjectBranchesSnapshot;
use gtl_wire::{
    proto::project_branches::decode_snapshot,
    v1::{RefreshProjectBranchesRequest, WatchProjectBranchesResponse},
};
use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_models::GatewayMachine;
use mimux_wire::pb::{WatchGitBranchesRequest, stream_open};

use crate::shared::{
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{
        FeedUpdate,
        visible_feed::{
            StreamAttemptEnd, UndecodableUpdate, VisibleFeed, follow_while_visible_with,
        },
    },
};

const BRANCHES_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("git_branches");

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
    let client = expect_context::<MimuxClient>();
    follow_while_visible_with(
        || (),
        move |change| {
            if change.visible && change.foreground_changed {
                request_fresh_counts(client.clone());
            }
        },
        move |()| BranchesStream { feed, snapshot },
    );
    feed.read_only()
}

/// Asks the server to fetch from GitHub soon, whose counts then arrive through the feed; a
/// failure leaves them as old as the server's last fetch.
fn request_fresh_counts(client: MimuxClient) {
    spawn_local(async move {
        let _ = client
            .git_projects()
            .refresh_project_branches(request(RefreshProjectBranchesRequest {}))
            .await;
    });
}

struct BranchesStream {
    feed: RwSignal<BranchesFeed>,
    snapshot: SnapshotStore,
}

impl VisibleFeed for BranchesStream {
    type Message = WatchProjectBranchesResponse;
    const NAME: &'static str = "branch state";
    /// A server without the git module closes the stream at once, so reopening backs off this far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, _client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::GitBranches(WatchGitBranchesRequest {})
    }

    fn receive(
        &mut self,
        _gateway: &GatewayMachine,
        update: FeedUpdate<WatchProjectBranchesResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let snapshot = decode_snapshot(update.message).map_err(UndecodableUpdate::new)?;
        self.feed.set(BranchesFeed::Known(snapshot));
        self.snapshot.refreshed(BRANCHES_SNAPSHOT);
        Ok(())
    }

    fn attempt_ended(&mut self, _end: StreamAttemptEnd) {
        if self.feed.get_untracked() == BranchesFeed::Loading {
            self.feed.set(BranchesFeed::Absent);
        }
    }
}
