//! Follows the configured apps' items while the page is visible: in detail while the Details
//! screen shows them, and otherwise only each app's counts.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{
    GatewayMachine,
    apps::{
        AppId,
        items::{AppFeed, AppItemsSummary},
    },
};
use mimux_wire::{
    DecodeModelError,
    pb::{WatchAppItemsRequest, WatchAppItemsResponse, stream_open},
};

use crate::shared::{
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{
        FeedUpdate,
        held_feed::{FeedReceipt, HeldFeed},
        visible_feed::{
            FollowChange, StreamAttemptEnd, UndecodableUpdate, VisibleFeed,
            follow_while_visible_with,
        },
    },
};

const APP_ITEMS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("app_items");

/// The feed as the snapshot keeps it: every app's items, or every app's counts.
#[derive(Clone, PartialEq, prost::Message)]
struct SavedAppItems {
    #[prost(message, repeated, tag = "1")]
    apps: Vec<mimux_wire::pb::AppItems>,
    #[prost(message, repeated, tag = "2")]
    summaries: Vec<mimux_wire::pb::AppItemsSummary>,
    #[prost(bool, tag = "3")]
    summarized: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum AppItemsFeed {
    #[default]
    Loading,
    /// Each configured app's items in configuration order, as far as they arrived.
    Known(Vec<AppFeed>),
    /// Each configured app's counts, while no screen shows their items.
    Summarized(Vec<AppItemsSummary>),
    /// The server offers no apps' items, or their stream failed; the items are unknown.
    Unavailable,
}

impl AppItemsFeed {
    /// Whether the feed holds apps, which a new stream refreshes rather than replaces with a
    /// loading state.
    const fn is_known(&self) -> bool {
        matches!(self, Self::Known(_) | Self::Summarized(_))
    }

    fn to_saved(&self) -> Option<SavedAppItems> {
        match self {
            Self::Known(feeds) => Some(SavedAppItems {
                apps: feeds.iter().map(Into::into).collect(),
                summaries: Vec::new(),
                summarized: false,
            }),
            Self::Summarized(summaries) => Some(SavedAppItems {
                apps: Vec::new(),
                summaries: summaries.iter().map(Into::into).collect(),
                summarized: true,
            }),
            Self::Loading | Self::Unavailable => None,
        }
    }

    fn from_saved(saved: SavedAppItems) -> Result<Self, DecodeModelError> {
        if saved.summarized {
            return saved
                .summaries
                .into_iter()
                .map(AppItemsSummary::try_from)
                .collect::<Result<_, _>>()
                .map(Self::Summarized);
        }
        saved
            .apps
            .into_iter()
            .map(AppFeed::try_from)
            .collect::<Result<_, _>>()
            .map(Self::Known)
    }

    /// Each app's counts; `None` while they are loading or unavailable.
    fn summaries(&self) -> Option<Vec<AppItemsSummary>> {
        match self {
            Self::Known(feeds) => Some(feeds.iter().map(AppItemsSummary::new).collect()),
            Self::Summarized(summaries) => Some(summaries.clone()),
            Self::Loading | Self::Unavailable => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AppItemsContext {
    feed: RwSignal<AppItemsFeed>,
    summaries: Memo<Option<Vec<AppItemsSummary>>>,
    /// How many mounted screens show each app's items.
    detail_screens: RwSignal<usize>,
    /// The app whose tab the page shows, which the stream names so the server holds back that
    /// app's item pushes.
    shown_app: RwSignal<Option<AppId>>,
}

impl AppItemsContext {
    pub(crate) fn feed(self) -> ReadSignal<AppItemsFeed> {
        self.feed.read_only()
    }

    /// Follows every app's items while the calling component lives, instead of their counts.
    pub(crate) fn show_details(self) {
        self.detail_screens.update(|screens| *screens += 1);
        on_cleanup(move || {
            self.detail_screens
                .try_update(|screens| *screens = screens.saturating_sub(1));
        });
    }

    /// Names `shown`'s app to the server while the calling component lives.
    pub(crate) fn follow_shown_app(self, shown: Memo<Option<AppId>>) {
        Effect::new(move |_| self.shown_app.set(shown.get()));
        on_cleanup(move || {
            self.shown_app.try_set(None);
        });
    }

    /// Whether any app has an item that needs the user.
    pub(crate) fn needs_you(self) -> bool {
        self.summaries.with(|summaries| {
            summaries.as_ref().is_some_and(|summaries| {
                summaries.iter().any(|summary| summary.counts.needs_you > 0)
            })
        })
    }
}

/// What the stream sends: each app's items, one app per response, or every app's counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AppItemsDetail {
    Details,
    Summary,
}

impl AppItemsDetail {
    /// The request, which names the counts the feed holds when it asks for counts, and the app
    /// whose tab the page shows.
    fn request(
        self,
        held_summary: HeldFeed,
        client: &MimuxClient,
        shown_app: Option<&AppId>,
    ) -> WatchAppItemsRequest {
        WatchAppItemsRequest {
            summary: matches!(self, Self::Summary),
            held_summary_fingerprint: match self {
                Self::Summary => held_summary.request(client),
                Self::Details => None,
            },
            viewed_app_id: shown_app.map(ToString::to_string),
        }
    }
}

pub(crate) fn provide_app_items_feed() {
    let snapshot = expect_context::<SnapshotStore>();
    let saved = snapshot
        .restore::<SavedAppItems>(APP_ITEMS_SNAPSHOT)
        .and_then(|saved| AppItemsFeed::from_saved(saved).ok());
    let feed = RwSignal::new(saved.unwrap_or_default());
    snapshot.follow(
        APP_ITEMS_SNAPSHOT,
        move || feed.track(),
        move || feed.try_with_untracked(AppItemsFeed::to_saved).flatten(),
    );
    let summaries = Memo::new(move |_| feed.with(AppItemsFeed::summaries));
    let detail_screens = RwSignal::new(0_usize);
    let shown_app = RwSignal::new(None);
    provide_context(AppItemsContext {
        feed,
        summaries,
        detail_screens,
        shown_app,
    });
    let detail = Memo::new(move |_| {
        if detail_screens.get() > 0 {
            AppItemsDetail::Details
        } else {
            AppItemsDetail::Summary
        }
    });
    let held_summary = HeldFeed::new();
    follow_while_visible_with(
        move || (detail.get(), shown_app.get()),
        move |change: FollowChange<'_, (AppItemsDetail, Option<AppId>)>| {
            // Known items stay on screen until the new stream's answers replace them, so
            // returning to the page or losing the server moves nothing; the connection status
            // reports what is stale.
            if change.foreground_changed && !feed.with_untracked(AppItemsFeed::is_known) {
                feed.set(AppItemsFeed::Loading);
            }
        },
        move |(detail, shown_app)| AppItemsStream {
            feed,
            detail: *detail,
            shown_app: shown_app.clone(),
            held_summary,
            snapshot,
        },
    );
}

/// One stream's subscription, which asks for the detail screens show and names the app the page
/// shows.
struct AppItemsStream {
    feed: RwSignal<AppItemsFeed>,
    detail: AppItemsDetail,
    shown_app: Option<AppId>,
    /// The counts response the feed shows, while it shows one.
    held_summary: HeldFeed,
    snapshot: SnapshotStore,
}

impl VisibleFeed for AppItemsStream {
    type Message = WatchAppItemsResponse;
    const NAME: &'static str = "app items";
    /// A server before apps refuses their stream, so reopening backs off this far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::AppItems(self.detail.request(
            self.held_summary,
            client,
            self.shown_app.as_ref(),
        ))
    }

    fn receive(
        &mut self,
        gateway: &GatewayMachine,
        update: FeedUpdate<WatchAppItemsResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let response = match self.detail {
            AppItemsDetail::Summary => {
                let unchanged = update.message.unchanged;
                match self.held_summary.receive(gateway, update, unchanged) {
                    FeedReceipt::Keep => return Ok(()),
                    FeedReceipt::Apply(response) => response,
                }
            }
            AppItemsDetail::Details => {
                self.held_summary.forget();
                update.message
            }
        };
        let detail = self.detail;
        match self.feed.try_update(|feed| receive(feed, detail, response)) {
            None => Ok(()),
            Some(Ok(())) => {
                self.snapshot.refreshed(APP_ITEMS_SNAPSHOT);
                Ok(())
            }
            Some(Err(error)) => {
                self.held_summary.forget();
                Err(UndecodableUpdate::new(error))
            }
        }
    }

    fn attempt_ended(&mut self, end: StreamAttemptEnd) {
        // Items the feed holds stay on screen.
        if end == StreamAttemptEnd::OpeningFailed
            && !self.feed.with_untracked(AppItemsFeed::is_known)
        {
            self.feed.set(AppItemsFeed::Unavailable);
        }
    }
}

/// Applies `response` to a stream opened for `detail` to the feed its earlier responses built,
/// in place, so one app's update leaves the other apps' items where they are: counts replace
/// everything, and an app's items replace what the feed held of that app. A response that does
/// not decode leaves the feed as it was.
fn receive(
    feed: &mut AppItemsFeed,
    detail: AppItemsDetail,
    response: WatchAppItemsResponse,
) -> Result<(), DecodeModelError> {
    if detail == AppItemsDetail::Summary {
        *feed = response
            .summaries
            .into_iter()
            .map(AppItemsSummary::try_from)
            .collect::<Result<_, _>>()
            .map(AppItemsFeed::Summarized)?;
        return Ok(());
    }
    // Only a first response without apps comes without one, saying that none are configured.
    let app = response.app.map(AppFeed::try_from).transpose()?;
    if !matches!(feed, AppItemsFeed::Known(_)) {
        *feed = AppItemsFeed::Known(Vec::new());
    }
    if let (AppItemsFeed::Known(feeds), Some(app)) = (feed, app) {
        match feeds.iter_mut().find(|held| held.app == app.app) {
            Some(held) => *held = app,
            None => feeds.push(app),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_models::apps::{
        AppId,
        items::{AppFeedState, AppItems},
    };

    use super::*;

    fn app(id: &str, state: AppFeedState) -> AppFeed {
        AppFeed {
            app: AppId::try_new(id.to_owned()).unwrap(),
            state,
            icon: None,
            items: AppItems::new(None),
        }
    }

    fn detail(feed: &AppFeed) -> WatchAppItemsResponse {
        WatchAppItemsResponse {
            unchanged: false,
            app: Some(feed.into()),
            summaries: Vec::new(),
        }
    }

    fn received(
        feed: &AppItemsFeed,
        detail: AppItemsDetail,
        response: WatchAppItemsResponse,
    ) -> Result<AppItemsFeed, DecodeModelError> {
        let mut feed = feed.clone();
        receive(&mut feed, detail, response).map(|()| feed)
    }

    #[test]
    fn each_app_replaces_what_the_feed_held_of_it_in_configuration_order() {
        let heron = app("heron", AppFeedState::Connecting);
        let kestrel = app("kestrel", AppFeedState::Following);
        let counts = AppItemsFeed::Summarized(vec![AppItemsSummary::new(&heron)]);
        let first = received(&counts, AppItemsDetail::Details, detail(&heron)).unwrap();
        let both = received(&first, AppItemsDetail::Details, detail(&kestrel)).unwrap();
        let following = app("heron", AppFeedState::Following);
        assert_eq!(
            received(&both, AppItemsDetail::Details, detail(&following)),
            Ok(AppItemsFeed::Known(vec![following, kestrel]))
        );
        assert_eq!(
            received(
                &AppItemsFeed::Loading,
                AppItemsDetail::Details,
                WatchAppItemsResponse::default()
            ),
            Ok(AppItemsFeed::Known(Vec::new())),
            "a first response without apps says that none are configured"
        );
    }

    #[test]
    fn an_app_that_does_not_decode_leaves_the_feed_as_it_was() {
        let held = AppItemsFeed::Summarized(vec![AppItemsSummary::new(&app(
            "heron",
            AppFeedState::Following,
        ))]);
        let mut unnamed = detail(&app("kestrel", AppFeedState::Following));
        if let Some(app) = &mut unnamed.app {
            app.app_id.clear();
        }
        let mut feed = held.clone();

        assert!(receive(&mut feed, AppItemsDetail::Details, unnamed).is_err());
        assert_eq!(feed, held);
    }

    #[test]
    fn counts_replace_items() {
        let heron = app("heron", AppFeedState::Following);
        let counts = WatchAppItemsResponse {
            unchanged: false,
            app: None,
            summaries: vec![(&heron).into()],
        };
        assert_eq!(
            received(
                &AppItemsFeed::Known(vec![heron.clone()]),
                AppItemsDetail::Summary,
                counts
            ),
            Ok(AppItemsFeed::Summarized(vec![AppItemsSummary::new(
                &heron
            )]))
        );
    }
}
