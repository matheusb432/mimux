//! Follows every account's usage, with the account choice native surfaces saved on the server's
//! machine, while the calling view lives and the page is visible.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::GatewayMachine;
use mimux_wire::{
    pb::{WatchUsageRequest, WatchUsageResponse, stream_open},
    usage_display::ShownUsage,
};

use crate::shared::{
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{
        FeedUpdate,
        visible_feed::{StreamAttemptEnd, UndecodableUpdate, VisibleFeed, follow_while_visible},
    },
};

const USAGE_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("usage");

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
    let snapshot = expect_context::<SnapshotStore>();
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
    follow_while_visible(move || UsageStream { feed, snapshot });
    feed.read_only()
}

/// Known usage stays on screen until a new stream replaces it, so the strip never collapses while
/// the server is away.
struct UsageStream {
    feed: RwSignal<UsageFeed>,
    snapshot: SnapshotStore,
}

impl VisibleFeed for UsageStream {
    type Message = WatchUsageResponse;
    const NAME: &'static str = "usage";
    /// A server before usage closes its stream at once, so reopening backs off this far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, _client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::Usage(WatchUsageRequest {})
    }

    fn receive(
        &mut self,
        _gateway: &GatewayMachine,
        update: FeedUpdate<WatchUsageResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let usage = ShownUsage::try_from(update.message).map_err(UndecodableUpdate::new)?;
        self.feed.set(UsageFeed::Known(usage));
        self.snapshot.refreshed(USAGE_SNAPSHOT);
        Ok(())
    }

    fn attempt_ended(&mut self, _end: StreamAttemptEnd) {
        if self.feed.with_untracked(|feed| *feed == UsageFeed::Loading) {
            self.feed.set(UsageFeed::Absent);
        }
    }
}
