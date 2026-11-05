//! The apps' items that need the owner, such as Heron's rounds waiting for picks, which the
//! needs-you zone lists beside the agents. The server follows the apps' feeds and files each item
//! under its project; the sidebar only orders and draws them, and clicking one asks its app to
//! show it in the app's own window.

use std::sync::Arc;

use mimux_models::{
    ProjectAppearance, ProjectId,
    agents::{AgentElapsed, AgentTime},
    apps::{
        AppId, AppLink, AppName,
        items::{AppFeed, AppIcon, AppItem, AppItemId, AppItemState},
    },
    details::{DetailsRank, DetailsUrgency},
};

use super::{AgentRowView, AgentState, elapsed_label};

/// Names one item among every app's.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AppItemKey {
    pub app: AppId,
    pub item: AppItemId,
}

/// The configured apps' items as the server last sent them, with the apps' names.
#[derive(Debug, Default)]
pub(super) struct AppItemsFollowed {
    feeds: Vec<Arc<AppFeed>>,
    names: Vec<(AppId, AppName)>,
}

impl AppItemsFollowed {
    pub(super) fn observe(&mut self, feeds: Vec<Arc<AppFeed>>) {
        self.feeds = feeds;
    }

    pub(super) fn observe_names(&mut self, names: Vec<(AppId, AppName)>) {
        self.names = names;
    }

    /// How many items need the owner.
    pub(super) fn needs_owner(&self) -> usize {
        self.waiting().count()
    }

    /// The rows of the items that need the owner at `now`, in each app's order, apps in
    /// configuration order.
    pub(super) fn rows(&self, now: AgentTime) -> Vec<AppItemRowView> {
        self.waiting()
            .map(|(feed, item)| AppItemRowView {
                key: AppItemKey {
                    app: feed.app.clone(),
                    item: item.id.clone(),
                },
                title: item.title.as_ref().to_owned(),
                detail: item.detail.as_ref().to_owned(),
                since: item.since,
                elapsed: item.since.map_or_else(String::new, |since| {
                    elapsed_label(AgentElapsed::between(since, now))
                }),
                link: item.link.clone(),
                app_name: self.name(&feed.app),
                icon: feed.icon.clone(),
                project: item.project.clone(),
                appearance: ProjectAppearance::default(),
                notice: None,
            })
            .collect()
    }

    fn waiting(&self) -> impl Iterator<Item = (&AppFeed, &AppItem)> {
        self.feeds.iter().flat_map(|feed| {
            feed.items
                .as_slice()
                .iter()
                .filter(|item| item.state == AppItemState::NeedsYou)
                .map(move |item| (feed.as_ref(), item))
        })
    }

    /// What the app is called, or its ID until its name arrives.
    pub(super) fn name(&self, app: &AppId) -> String {
        self.names
            .iter()
            .find(|(named, _)| named == app)
            .map_or_else(|| app.to_string(), |(_, name)| name.to_string())
    }
}

/// One waiting item's row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppItemRowView {
    pub key: AppItemKey,
    pub title: String,
    /// Empty for none.
    pub detail: String,
    /// When the item began waiting, on the app's clock.
    pub since: Option<AgentTime>,
    /// How long it has waited, such as `18m`; empty when the app gave no time.
    pub elapsed: String,
    /// Where clicking the row asks the app to show.
    pub link: AppLink,
    /// What the app is called, else its ID.
    pub app_name: String,
    /// The app's mark, the last good one it served.
    pub icon: Option<AppIcon>,
    /// The project the server filed the item under.
    pub project: Option<ProjectId>,
    /// That project's icon and color; the default appearance under no project.
    pub appearance: ProjectAppearance,
    /// Why the last click did not show the item, for a few seconds.
    pub notice: Option<String>,
}

impl AppItemRowView {
    fn rank(&self) -> DetailsRank {
        DetailsRank {
            urgency: DetailsUrgency::NeedsYou,
            since: self.since,
        }
    }
}

/// Why an app did not show an item, which the item's row says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppRevealFailure {
    /// Mimux's server predates reveals: it still runs an older build than this window.
    ServerOutdated,
    /// The server's configuration no longer lists the app.
    AppNotConfigured,
    AppStopped,
    /// The app's socket refuses mimux for another reason, such as its permissions.
    AppUnreachable,
    /// The app has nothing at the item's link anymore, or shows no links in its window.
    LinkGone,
    /// The app cannot open a window on this display.
    WindowUnavailable,
    /// The server did not answer in time, or could not be reached.
    ServerUnanswered,
    /// Anything else, which the window's log details.
    Unexpected,
}

impl AppRevealFailure {
    /// What the row says, naming the app `app`.
    #[must_use]
    pub fn message(self, app: &str) -> String {
        match self {
            Self::ServerOutdated => {
                "Mimux's server runs an older build; restart it with mimux down && mimux up"
                    .to_owned()
            }
            Self::AppNotConfigured => format!("Mimux's server no longer lists {app}"),
            Self::AppStopped => format!("{app} isn't running"),
            Self::AppUnreachable => format!("Mimux can't reach {app}"),
            Self::LinkGone => format!("{app} no longer has this to show"),
            Self::WindowUnavailable => format!("{app} can't open its window on this display"),
            Self::ServerUnanswered => "Mimux's server didn't answer; try again".to_owned(),
            Self::Unexpected => format!("{app} couldn't show this; mimux-gui's log says why"),
        }
    }
}

/// A row of the needs-you zone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NeedsYouRow {
    Agent(AgentRowView),
    Item(AppItemRowView),
}

impl NeedsYouRow {
    #[must_use]
    pub const fn agent(&self) -> Option<&AgentRowView> {
        match self {
            Self::Agent(agent) => Some(agent),
            Self::Item(_) => None,
        }
    }

    pub const fn agent_mut(&mut self) -> Option<&mut AgentRowView> {
        match self {
            Self::Agent(agent) => Some(agent),
            Self::Item(_) => None,
        }
    }

    #[must_use]
    pub const fn item(&self) -> Option<&AppItemRowView> {
        match self {
            Self::Item(item) => Some(item),
            Self::Agent(_) => None,
        }
    }

    pub const fn item_mut(&mut self) -> Option<&mut AppItemRowView> {
        match self {
            Self::Item(item) => Some(item),
            Self::Agent(_) => None,
        }
    }
}

/// Merges waiting `items` into `agents`, the needs-you zone's agents with their pins leading and
/// failed agents after the waiting ones: the pins keep the lead, and items join the waiting agents
/// by the shared Details order, oldest first, ahead of the failed agents. `since` gives each
/// agent's time in its state. Equals keep agents first, then each app's own order.
pub(super) fn merge_needs_you(
    agents: Vec<AgentRowView>,
    since: impl Fn(&AgentRowView) -> AgentTime,
    mut items: Vec<AppItemRowView>,
) -> Vec<NeedsYouRow> {
    items.sort_by_key(AppItemRowView::rank);
    let mut items = items.into_iter().peekable();
    let mut rows = Vec::with_capacity(agents.len() + items.len());
    for agent in agents {
        if !agent.pinned {
            // A failed agent follows every waiting item.
            let bound = (agent.state == AgentState::Waiting).then(|| DetailsRank {
                urgency: DetailsUrgency::NeedsYou,
                since: Some(since(&agent)),
            });
            while let Some(item) =
                items.next_if(|item| bound.is_none_or(|bound| item.rank() < bound))
            {
                rows.push(NeedsYouRow::Item(item));
            }
        }
        rows.push(NeedsYouRow::Agent(agent));
    }
    rows.extend(items.map(NeedsYouRow::Item));
    rows
}
