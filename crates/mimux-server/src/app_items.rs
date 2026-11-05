//! Follows each configured app's items feed while a watcher wants it, files the items under
//! projects, and keeps each app's last good icon.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use futures_util::future::join_all;
use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use mimux_application::apps::get_app_project_paths::{self, GetAppProjectPaths};
use mimux_models::apps::{
    AppId, LocalApp, LocalApps,
    items::{AppFeed, AppFeedState, AppIcon, AppItems, AppProjectPaths},
};
use mimux_wire::apps::items_feed::{self, ItemsFeedEvent, ItemsFeedReader};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    apps::socket,
    demand::{self, Demand, Interest},
    retry_delay::RetryDelay,
    state::CommittedChange,
};

#[cfg(test)]
mod tests;

/// How long `ListApps` waits for an icon it has not read yet.
const LISTING_ICON_TIMEOUT: Duration = Duration::from_secs(2);

/// The waits that bound following a feed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AppItemsTiming {
    /// How long feeds stay open after their last watcher leaves, so a client that reloads finds
    /// them current.
    pub(crate) linger: Duration,
    /// How long a feed may send no bytes, keepalives included, before it counts as lost.
    pub(crate) idle: Duration,
    pub(crate) retry_delay_min: Duration,
    pub(crate) retry_delay_max: Duration,
}

impl AppItemsTiming {
    pub(crate) const CONTRACT: Self = Self {
        linger: Duration::from_mins(1),
        idle: Duration::from_secs(90),
        retry_delay_min: Duration::from_secs(1),
        retry_delay_max: Duration::from_mins(1),
    };
}

/// Every configured app's feed in configuration order.
pub(crate) type AppFeeds = Vec<Arc<AppFeed>>;

struct AppItemsMonitorInner {
    apps: Arc<LocalApps>,
    timing: AppItemsTiming,
    demand: Demand,
    feeds: watch::Sender<AppFeeds>,
    projects: Mutex<AppProjectPaths>,
}

/// Publishes the apps' items; [`AppItemsMonitor::run`] follows their feeds while watched.
#[derive(Clone)]
pub(crate) struct AppItemsMonitor(Arc<AppItemsMonitorInner>);

impl AppItemsMonitor {
    pub(crate) fn new(apps: Arc<LocalApps>, timing: AppItemsTiming) -> Self {
        let feeds = apps
            .iter()
            .map(|app| {
                Arc::new(AppFeed {
                    app: app.id.clone(),
                    state: AppFeedState::Connecting,
                    icon: None,
                    items: AppItems::default(),
                })
            })
            .collect();
        Self(Arc::new(AppItemsMonitorInner {
            apps,
            timing,
            demand: Demand::default(),
            feeds: watch::Sender::new(feeds),
            projects: Mutex::new(AppProjectPaths::default()),
        }))
    }

    /// Follows every app's feed until the returned interest drops and the linger passes.
    pub(crate) fn subscribe(&self) -> (watch::Receiver<AppFeeds>, Interest) {
        (self.0.feeds.subscribe(), self.0.demand.register())
    }

    /// The app's icon for a listing: the last good one, or, when none is known and its socket
    /// answers, one read now within [`LISTING_ICON_TIMEOUT`].
    pub(crate) async fn listing_icon(
        &self,
        app: &LocalApp,
        socket_answers: bool,
    ) -> Option<AppIcon> {
        let index = self.0.apps.iter().position(|listed| listed.id == app.id)?;
        let known = self.0.feeds.borrow()[index].icon.clone();
        if known.is_some() || !socket_answers {
            return known;
        }
        let read = tokio::time::timeout(LISTING_ICON_TIMEOUT, socket::read_icon(&app.socket)).await;
        let icon = match read {
            Ok(Ok(icon)) => icon?,
            Ok(Err(error)) => {
                tracing::debug!(app = %app.id, error = format!("{error:#}"), "reading an app icon failed");
                return None;
            }
            Err(_) => return None,
        };
        self.update(index, |feed| feed.icon = Some(icon.clone()));
        Some(icon)
    }

    fn projects(&self) -> MutexGuard<'_, AppProjectPaths> {
        self.0
            .projects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes one app's feed, files its items again, and publishes it if it changed.
    fn update(&self, index: usize, change: impl FnOnce(&mut AppFeed)) {
        self.0
            .feeds
            .send_if_modified(|feeds| self.replace_feed(&mut feeds[index], change));
    }

    fn replace_feed(&self, current: &mut Arc<AppFeed>, change: impl FnOnce(&mut AppFeed)) -> bool {
        let mut feed = AppFeed::clone(current);
        change(&mut feed);
        feed.items.match_projects(&self.projects());
        let changed = feed != **current;
        if changed {
            *current = Arc::new(feed);
        }
        changed
    }

    fn reset_feeds(&self, state: AppFeedState) {
        for index in 0..self.0.apps.len() {
            self.update(index, |feed| {
                feed.state = state;
                feed.items = AppItems::default();
            });
        }
    }

    /// Follows the apps' feeds while watched, and files their items under `projects` as they
    /// change, until cancelled.
    pub(crate) async fn run(
        self,
        projects: watch::Receiver<AppProjectPaths>,
        cancellation: CancellationToken,
    ) {
        tokio::select! {
            () = cancellation.cancelled() => {}
            () = self.match_projects(projects) => {}
            () = self.follow_while_watched() => {}
        }
    }

    async fn match_projects(&self, mut projects: watch::Receiver<AppProjectPaths>) {
        loop {
            *self.projects() = projects.borrow_and_update().clone();
            (0..self.0.apps.len()).for_each(|index| self.update(index, |_| {}));
            if projects.changed().await.is_err() {
                return std::future::pending().await;
            }
        }
    }

    async fn follow_while_watched(&self) {
        let mut watchers = self.0.demand.subscribe();
        loop {
            demand::arrived(&mut watchers).await;
            tokio::select! {
                () = self.follow_apps() => {}
                () = demand::gone_for(&mut watchers, self.0.timing.linger) => {}
            }
            tracing::debug!("no watcher wants app items");
            self.reset_feeds(AppFeedState::Connecting);
        }
    }

    /// Follows every app until dropped; without apps there is nothing to follow.
    async fn follow_apps(&self) {
        let followers = self.0.apps.iter().enumerate();
        join_all(followers.map(|(index, app)| self.follow_app(index, app))).await;
        std::future::pending::<()>().await;
    }

    /// Follows one app's feed, reconnecting with backoff whenever it is lost.
    async fn follow_app(&self, index: usize, app: &LocalApp) {
        let timing = self.0.timing;
        let mut delays = RetryDelay::new(timing.retry_delay_min, timing.retry_delay_max);
        loop {
            let (connected, reason) = self.follow_feed(index, app).await;
            tracing::debug!(app = %app.id, reason = format!("{reason:#}"), "following app items stopped");
            self.update(index, |feed| {
                feed.state = AppFeedState::Unreachable;
                feed.items = AppItems::default();
            });
            tokio::time::sleep(delays.after(connected)).await;
        }
    }

    /// Follows one connection to the feed until it fails, returning whether it connected and why
    /// it ended. The icon is read beside it, as each connection starts.
    async fn follow_feed(&self, index: usize, app: &LocalApp) -> (bool, anyhow::Error) {
        let answer = match socket::open_items_feed(&app.socket).await {
            Ok(answer) => answer,
            Err(error) => return (false, error),
        };
        self.update(index, |feed| feed.state = AppFeedState::Following);
        let (reason, ()) = tokio::join!(
            self.read_feed(index, &app.id, answer.response.into_body()),
            self.refresh_icon(index, app),
        );
        (true, reason)
    }

    async fn refresh_icon(&self, index: usize, app: &LocalApp) {
        match socket::read_icon(&app.socket).await {
            Ok(icon) => self.update(index, |feed| feed.icon = icon),
            Err(error) => tracing::warn!(
                app = %app.id,
                error = format!("{error:#}"),
                "keeping the app's last icon"
            ),
        }
    }

    /// Publishes each snapshot the feed sends until it ends, fails, or stays silent too long.
    async fn read_feed(&self, index: usize, app: &AppId, mut body: Incoming) -> anyhow::Error {
        let mut reader = ItemsFeedReader::default();
        let mut reported = false;
        loop {
            let frame = match tokio::time::timeout(self.0.timing.idle, body.frame()).await {
                Err(_) => {
                    return anyhow::anyhow!("the feed sent nothing for {:?}", self.0.timing.idle);
                }
                Ok(None) => return anyhow::anyhow!("the app ended the feed"),
                Ok(Some(Err(error))) => return error.into(),
                Ok(Some(Ok(frame))) => frame,
            };
            let Ok(bytes) = frame.into_data() else {
                continue;
            };
            for event in reader.push(&bytes) {
                self.apply_event(index, app, event, &mut reported);
            }
        }
    }

    /// Publishes an event's snapshot, logging the first problem of a connection.
    fn apply_event(&self, index: usize, app: &AppId, event: ItemsFeedEvent, reported: &mut bool) {
        let data = match event {
            ItemsFeedEvent::Items(data) => data,
            ItemsFeedEvent::Oversized => {
                tracing::warn!(%app, "ignoring an app's items snapshot past 512 KiB");
                return;
            }
        };
        let decoded = match items_feed::decode_items(&data) {
            Ok(decoded) => decoded,
            Err(error) => {
                tracing::warn!(%app, %error, "ignoring an app's items snapshot");
                return;
            }
        };
        if let Some(problem) = decoded.problems.first()
            && !std::mem::replace(reported, true)
        {
            tracing::warn!(%app, %problem, "an app's items broke the feed's rules");
        }
        self.update(index, |feed| feed.items = decoded.items);
    }
}

/// Keeps `paths` current with the project catalog and Home's order until cancelled.
pub(crate) async fn follow_project_paths(
    db: mimux_infra::app_db::SqliteAppDb,
    database: sqlx::SqlitePool,
    mut changes: broadcast::Receiver<CommittedChange>,
    paths: watch::Sender<AppProjectPaths>,
    cancellation: CancellationToken,
) {
    let following = async {
        loop {
            match load_project_paths(&db, &database).await {
                Ok(loaded) => {
                    paths.send_if_modified(|current| replace_if_changed(current, loaded));
                }
                Err(error) => tracing::warn!(
                    error = format!("{error:#}"),
                    "reading the projects apps' items match failed"
                ),
            }
            next_project_change(&mut changes).await;
        }
    };
    tokio::select! {
        () = cancellation.cancelled() => {}
        () = following => {}
    }
}

async fn load_project_paths(
    db: &mimux_infra::app_db::SqliteAppDb,
    database: &sqlx::SqlitePool,
) -> anyhow::Result<AppProjectPaths> {
    let mut connection = database.acquire().await?;
    get_app_project_paths::execute(GetAppProjectPaths, db, &mut connection).await
}

fn replace_if_changed(current: &mut AppProjectPaths, loaded: AppProjectPaths) -> bool {
    let differs = *current != loaded;
    *current = loaded;
    differs
}

/// Waits for a committed change that may move projects or Home's order, or for missed changes.
async fn next_project_change(changes: &mut broadcast::Receiver<CommittedChange>) {
    loop {
        match changes.recv().await {
            Ok(
                CommittedChange::ProjectCatalog
                | CommittedChange::ProfileMembership(_)
                | CommittedChange::ProfileSettings,
            )
            | Err(broadcast::error::RecvError::Lagged(_)) => return,
            Ok(_) => {}
            Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
        }
    }
}
