//! Publishes the apps' items: in detail, each app whose feed changed; or as a summary of every
//! app's counts.

use std::{collections::VecDeque, sync::Arc};

use futures_util::stream;
use mimux_models::apps::{AppId, items::AppFeed};
use mimux_wire::pb;

use super::Updates;
use crate::{app_items::AppFeeds, state::AppState};

pub(super) fn watch(
    state: &AppState,
    request: pb::WatchAppItemsRequest,
) -> Updates<pb::WatchAppItemsResponse> {
    let mut receiver = state.app_items.subscribe();
    receiver.mark_changed();
    // A name no app has holds back no pushes, as no view at all.
    let viewed = request
        .viewed_app_id
        .and_then(|app| AppId::try_new(app).ok());
    let view = state.app_items.view(viewed);
    let responses = AppItemsResponses::new(request.summary);
    Box::pin(stream::unfold(
        (receiver, view, responses, VecDeque::new()),
        |(mut receiver, view, mut responses, mut pending)| async move {
            loop {
                if let Some(response) = pending.pop_front() {
                    return Some((Ok(response), (receiver, view, responses, pending)));
                }
                receiver.changed().await.ok()?;
                let feeds = receiver.borrow_and_update().clone();
                pending.extend(responses.respond(&feeds));
            }
        },
    ))
}

/// What one watcher still needs to hear of each publication.
enum AppItemsResponses {
    /// The feeds last sent, by configuration index; `None` before the first response.
    Detail(Option<AppFeeds>),
    Summary(Option<Vec<pb::AppItemsSummary>>),
}

impl AppItemsResponses {
    const fn new(summary: bool) -> Self {
        if summary {
            Self::Summary(None)
        } else {
            Self::Detail(None)
        }
    }

    /// The responses telling this watcher about `feeds`; at first every app, or one empty
    /// response without apps, and later only what changed.
    fn respond(&mut self, feeds: &AppFeeds) -> Vec<pb::WatchAppItemsResponse> {
        match self {
            Self::Detail(sent) => {
                let mut responses: Vec<_> = feeds
                    .iter()
                    .enumerate()
                    .filter(|(index, feed)| {
                        sent.as_ref()
                            .is_none_or(|sent| differs(&sent[*index], feed))
                    })
                    .map(|(_, feed)| pb::WatchAppItemsResponse {
                        unchanged: false,
                        app: Some(feed.as_ref().into()),
                        summaries: Vec::new(),
                    })
                    .collect();
                if sent.is_none() && responses.is_empty() {
                    responses.push(pb::WatchAppItemsResponse::default());
                }
                *sent = Some(feeds.clone());
                responses
            }
            Self::Summary(sent) => {
                let summaries: Vec<_> = feeds.iter().map(|feed| feed.as_ref().into()).collect();
                if sent.as_ref() == Some(&summaries) {
                    return Vec::new();
                }
                *sent = Some(summaries.clone());
                vec![pb::WatchAppItemsResponse {
                    unchanged: false,
                    app: None,
                    summaries,
                }]
            }
        }
    }
}

fn differs(sent: &Arc<AppFeed>, feed: &Arc<AppFeed>) -> bool {
    !Arc::ptr_eq(sent, feed) && **sent != **feed
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::apps::{
        AppId, AppLink,
        items::{
            AppFeedState, AppIcon, AppIconFormat, AppItem, AppItemDetail, AppItemId, AppItemState,
            AppItemTitle, AppItems,
        },
    };

    use super::*;

    fn feed(id: &str, states: &[AppItemState]) -> Arc<AppFeed> {
        let mut items = AppItems::new(None);
        for (index, state) in states.iter().enumerate() {
            items
                .push(AppItem {
                    id: AppItemId::try_new(index.to_string()).unwrap(),
                    title: AppItemTitle::try_new("Round".to_owned()).unwrap(),
                    detail: AppItemDetail::default(),
                    state: *state,
                    since: None,
                    path: None,
                    link: AppLink::default(),
                    project: None,
                })
                .unwrap();
        }
        Arc::new(AppFeed {
            app: AppId::try_new(id.to_owned()).unwrap(),
            state: AppFeedState::Following,
            icon: None,
            items,
        })
    }

    fn apps(responses: &[pb::WatchAppItemsResponse]) -> Vec<String> {
        responses
            .iter()
            .map(|response| response.app.as_ref().unwrap().app_id.clone())
            .collect()
    }

    #[test]
    fn details_send_every_app_first_and_then_only_the_apps_that_changed() {
        let mut responses = AppItemsResponses::new(false);
        let first = vec![feed("a", &[]), feed("b", &[AppItemState::Working])];
        assert_eq!(apps(&responses.respond(&first)), ["a", "b"]);
        let same = vec![feed("a", &[]), Arc::clone(&first[1])];
        assert_eq!(responses.respond(&same), []);
        let changed = vec![Arc::clone(&first[0]), feed("b", &[AppItemState::Done])];
        assert_eq!(apps(&responses.respond(&changed)), ["b"]);
        assert_eq!(
            AppItemsResponses::new(false).respond(&Vec::new()),
            [pb::WatchAppItemsResponse::default()]
        );
    }

    #[test]
    fn summaries_follow_only_changes_to_the_counts() {
        let mut responses = AppItemsResponses::new(true);
        let first = responses.respond(&vec![feed("a", &[AppItemState::NeedsYou])]);
        assert_eq!(first[0].summaries[0].needs_you, 1);
        assert!(first[0].app.is_none());
        let mut marked = AppFeed::clone(&feed("a", &[AppItemState::NeedsYou]));
        marked.icon = Some(AppIcon::try_new(AppIconFormat::Svg, b"<svg/>".to_vec()).unwrap());
        assert_eq!(
            responses.respond(&vec![Arc::new(marked)]),
            [],
            "an icon changes no counts"
        );
        let settled = responses.respond(&vec![feed("a", &[AppItemState::Done])]);
        assert_eq!(
            (
                settled[0].summaries[0].needs_you,
                settled[0].summaries[0].done
            ),
            (0, 1)
        );
    }
}
