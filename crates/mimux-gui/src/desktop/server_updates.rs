//! What a window's task follows on the server, over one streaming connection: the selected
//! profile's saved tabs when it follows them, the activity of the sessions it shows on every host,
//! the tab title setting, remote host listings, every agent when it marks tabs or shows them, the
//! agent thread history, Claude usage, the configured apps' items, and the changes of the catalogs
//! it shows, when it shows those.
//!
//! A profile change reopens only the saved-tab stream. Any failure ends the connection; the
//! desktop learns it is disconnected, the server's [`ServerLink`] reports the loss and when the
//! next attempt starts, and a new connection opens after a bounded backoff, or at once when the
//! window asks, and starts every stream with a fresh snapshot.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use gtl_models::projects::branches::ProjectBranchesSnapshot;
use mimux_application::ghostty::{DesktopEvent, DesktopSubscription, require_persistent_sessions};
use mimux_client::{
    MimuxClient, request,
    streaming::{ClientStream, StreamConnection},
};
use mimux_models::{
    HostSession, ProfileTerminalTabs, RemoteHostSessions,
    agents::{AgentThreadHistory, AgentsSnapshot, RemoteHostAgentsObservation},
    apps::{AppId, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions},
};
use mimux_wire::{
    agents::follow_agents,
    pb,
    terminal_activity::{self, TerminalActivityClientFrame, decode_following},
};
use tokio::sync::{mpsc, watch};

use super::client::RpcDesktopClient;
use crate::{
    server_access::ServerAccess, server_link::ServerLink, window_shell::agents::AgentsPanel,
};

const RECONNECT_DELAY_MIN: Duration = Duration::from_millis(500);
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(5);
/// A connection that held this long before failing starts the backoff over; one that failed
/// sooner, such as on a stream the server keeps sending something undecodable, keeps backing off.
const CONNECTION_STABLE_DURATION_MIN: Duration = Duration::from_secs(10);
/// Bounds one subscription frame; a server that stops reading for this long counts as lost.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// The desktop's message while it is disconnected; the server link carries the cause.
const RECONNECTING_MESSAGE: &str = "Reconnecting…";

pub(crate) enum ServerUpdate {
    Desktop(DesktopEvent),
    Activity(TerminalActivitySnapshot),
    Agents(AgentsSnapshot),
    /// The agent thread history, whole, each time the server sends it.
    AgentThreads(AgentThreadHistory),
    Usage(ClaudeUsageSnapshot),
    /// Each configured app's items, in configuration order, as far as they arrived.
    AppItems(Vec<Arc<AppFeed>>),
    /// The configured apps' names, read once each connection opens.
    AppNames(Vec<(AppId, AppName)>),
    /// Each project's branch state, whole, each time the git module sends it.
    Branches(ProjectBranchesSnapshot),
    /// Profiles or projects changed on the server since the window last read its catalog, or the
    /// followed profile may be gone.
    CatalogChanged,
}

/// What the task asks to follow; a change reaches the open connection's streams. Without a
/// subscription, no saved tabs are followed.
pub(crate) struct Interests {
    pub subscription: Option<watch::Receiver<DesktopSubscription>>,
    pub activity: watch::Receiver<TerminalActivitySubscriptions>,
    pub agents: AgentsInterest,
    /// Whether the window shows Claude usage, as the session window's Agents panel does.
    pub usage: bool,
    /// Whether the window shows the apps' items, as the session window's Agents panel does.
    pub app_items: bool,
    /// Whether the window shows each project's branch state, as the session window's Agents
    /// panel does.
    pub branches: bool,
    /// What the window holds of the server's profiles and projects, when it shows its catalog.
    pub catalog: Option<HeldCatalog>,
}

/// How current the window's catalog is, which each opening of the catalog changes stream says, so
/// the server names only changes since.
#[derive(Clone, Copy, Debug)]
pub(crate) enum HeldCatalog {
    /// The window began reading its catalog then and knows no revisions yet.
    ReadAt(Instant),
    /// The revisions the window was last told to read.
    Revisions(pb::CatalogRevisions),
}

impl HeldCatalog {
    fn request(self, now: Instant) -> pb::WatchCatalogChangesRequest {
        match self {
            Self::ReadAt(read_at) => {
                let held = now.saturating_duration_since(read_at).as_millis();
                pb::WatchCatalogChangesRequest {
                    known: None,
                    held_for_ms: Some(u64::try_from(held).unwrap_or(u64::MAX)),
                }
            }
            Self::Revisions(revisions) => pb::WatchCatalogChangesRequest {
                known: Some(revisions),
                held_for_ms: None,
            },
        }
    }
}

/// Which agents a window follows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AgentsInterest {
    None,
    /// Every agent, as session tabs' marks need.
    Agents,
    /// Every agent and the thread history, as the session window's Agents panel shows.
    AgentsAndThreads,
}

/// Follows the server until the task drops the receiver of `updates`.
pub(crate) async fn follow_server_updates(
    access: ServerAccess,
    mut interests: Interests,
    updates: mpsc::Sender<ServerUpdate>,
) {
    let link = access.link().clone();
    let mut retry_requests = link.retry_requests();
    let mut backoff = ReconnectBackoff::default();
    loop {
        let connected = tokio::select! {
            () = updates.closed() => return,
            connected = connect(&access) => connected,
        };
        let (result, held) = match connected {
            Ok((client, connection)) => {
                link.reached();
                let reached = Instant::now();
                if interests.app_items {
                    tokio::spawn(read_app_names(client.clone(), updates.clone()));
                }
                let result =
                    follow_streams(&client, &connection, &mut interests, &updates, &link).await;
                connection.close().await;
                link.set_remote_hosts(Vec::new());
                (result, Some(reached.elapsed()))
            }
            Err(error) => (Err(error), None),
        };
        let Err(error) = result else {
            return;
        };
        let generation = interests
            .subscription
            .as_ref()
            .map_or(0, |subscription| subscription.borrow().generation);
        // Retries asked for before the window learns of this loss went into the failed attempt.
        retry_requests.borrow_and_update();
        let retry_at = Instant::now() + backoff.next_delay(held);
        link.lost(format!("{error:#}"), retry_at);
        let disconnected = DesktopEvent::Disconnected {
            generation,
            message: RECONNECTING_MESSAGE.to_owned(),
        };
        if updates
            .send(ServerUpdate::Desktop(disconnected))
            .await
            .is_err()
        {
            return;
        }
        tokio::select! {
            () = updates.closed() => return,
            () = tokio::time::sleep_until(retry_at.into()) => {}
            Ok(()) = retry_requests.changed() => {
                backoff.reset();
                link.lost(format!("{error:#}"), Instant::now());
            }
        }
    }
}

/// The wait before each attempt to reconnect, doubling from [`RECONNECT_DELAY_MIN`] up to
/// [`RECONNECT_DELAY_MAX`] across failures, and starting over once a connection held for
/// [`CONNECTION_STABLE_DURATION_MIN`] or the window asks for another attempt.
#[derive(Debug)]
pub(crate) struct ReconnectBackoff {
    delay_next: Duration,
}

impl Default for ReconnectBackoff {
    fn default() -> Self {
        Self {
            delay_next: RECONNECT_DELAY_MIN,
        }
    }
}

impl ReconnectBackoff {
    /// The wait after a failure; `held` is how long the failed connection held, `None` when it
    /// never opened.
    pub(crate) fn next_delay(&mut self, held: Option<Duration>) -> Duration {
        if held.is_some_and(|held| held >= CONNECTION_STABLE_DURATION_MIN) {
            self.reset();
        }
        let delay = self.delay_next;
        self.delay_next = (delay * 2).min(RECONNECT_DELAY_MAX);
        delay
    }

    pub(crate) fn reset(&mut self) {
        self.delay_next = RECONNECT_DELAY_MIN;
    }
}

async fn connect(access: &ServerAccess) -> anyhow::Result<(MimuxClient, StreamConnection)> {
    let client = access.connect().await?;
    require_persistent_sessions::execute(
        (),
        &RpcDesktopClient::new(access.clone(), client.clone()),
    )
    .await?;
    let connection = access.open_stream_connection(&client).await?;
    Ok((client, connection))
}

/// Reads the configured apps' names for their items' rows. Without them the rows still show, so
/// a failure is only logged.
async fn read_app_names(client: MimuxClient, updates: mpsc::Sender<ServerUpdate>) {
    let listed = match client
        .apps()
        .list_apps(request(pb::ListAppsRequest {}))
        .await
    {
        Ok(listed) => listed.into_inner().apps,
        Err(error) => {
            tracing::debug!(error = %error.message(), "listing apps for their names failed");
            return;
        }
    };
    let names = listed
        .into_iter()
        .filter_map(|app| {
            Some((
                AppId::try_new(app.id).ok()?,
                AppName::try_new(app.name).ok()?,
            ))
        })
        .collect();
    let _ = updates.send(ServerUpdate::AppNames(names)).await;
}

/// Forwards every stream's updates; `Ok` once the desktop stopped.
async fn follow_streams(
    client: &MimuxClient,
    connection: &StreamConnection,
    interests: &mut Interests,
    updates: &mpsc::Sender<ServerUpdate>,
    link: &ServerLink,
) -> anyhow::Result<()> {
    let mut activity = connection
        .open(pb::stream_open::Request::Activity(true))
        .await?;
    send_frame(&mut activity, subscribe_frame(&mut interests.activity)).await?;
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest {
                held_fingerprint: None,
            },
        ))
        .await?;
    let mut remote_hosts = connection
        .open(pb::stream_open::Request::RemoteHosts(
            pb::WatchRemoteHostsRequest {
                held_fingerprint: None,
            },
        ))
        .await?;
    let mut selected = interests
        .subscription
        .as_mut()
        .map(|subscription| *subscription.borrow_and_update());
    let mut tabs = match selected {
        Some(selected) => Some(open_profile_tabs(connection, selected).await?),
        None => None,
    };
    let mut agents = AgentsFollower::open(connection, interests.agents).await?;
    let mut followed_activity = TerminalActivitySnapshot::Unavailable;
    let mut usage = open_wanted(connection, interests.usage, USAGE_REQUEST).await?;
    let mut app_items = AppItemsFollower::open(connection, interests.app_items).await?;
    let mut branches = BranchesFollower::open(client, interests.branches).await;
    let mut catalog_changes = CatalogChangesFollower::open(connection, interests.catalog).await?;
    loop {
        let update = tokio::select! {
            () = updates.closed() => return Ok(()),
            Some(changed) = subscription_changed(interests.subscription.as_mut()) => {
                let (Ok(()), Some(subscription)) = (changed, interests.subscription.as_mut())
                else {
                    return Ok(());
                };
                let subscription = *subscription.borrow_and_update();
                selected = Some(subscription);
                tabs = Some(open_profile_tabs(connection, subscription).await?);
                continue;
            }
            changed = interests.activity.changed() => {
                if changed.is_err() {
                    return Ok(());
                }
                send_frame(&mut activity, subscribe_frame(&mut interests.activity)).await?;
                continue;
            }
            Some(message) = profile_tabs_message(tabs.as_mut()) => match message {
                Ok(Some(response)) => saved_tabs(selected, response)?,
                // The server resets the stream of a deleted profile, also at each reconnect, so
                // reading the catalog must not wait for its changes stream to say so.
                ended => {
                    let _ = updates.send(ServerUpdate::CatalogChanged).await;
                    return Err(ended.err().unwrap_or_else(|| {
                        anyhow::anyhow!("the saved tab stream closed")
                    }));
                }
            },
            frame = activity.next() => {
                let frame = frame.context("the activity stream closed")??;
                followed_activity = decode_following(&followed_activity, &frame)?;
                ServerUpdate::Activity(followed_activity.clone())
            }
            message = settings.message::<pb::WatchSystemSettingsResponse>() => {
                tab_title_mode(message?)?
            }
            update = agents.next() => update?,
            Some(message) = usage_message(usage.as_mut()) => {
                // As for agents, a server before usage closes its stream.
                let Some(snapshot) = message? else {
                    usage = None;
                    continue;
                };
                ServerUpdate::Usage(ClaudeUsageSnapshot::try_from(snapshot)?)
            }
            feeds = app_items.next() => ServerUpdate::AppItems(feeds?),
            snapshot = branches.next() => ServerUpdate::Branches(snapshot),
            changed = catalog_changes.next(&mut interests.catalog) => {
                changed?;
                ServerUpdate::CatalogChanged
            }
            message = remote_hosts.message::<pb::WatchRemoteHostsResponse>() => {
                let hosts: Vec<_> = message?
                    .context("the remote host stream closed")?
                    .remote_hosts
                    .into_iter()
                    .map(RemoteHostSessions::try_from)
                    .collect::<Result<_, _>>()?;
                link.set_remote_hosts(hosts.clone());
                ServerUpdate::Desktop(DesktopEvent::RemoteHosts(hosts))
            }
        };
        if updates.send(update).await.is_err() {
            return Ok(());
        }
    }
}

/// Waits for the subscription to change; never resolves without one.
async fn subscription_changed(
    subscription: Option<&mut watch::Receiver<DesktopSubscription>>,
) -> Option<Result<(), watch::error::RecvError>> {
    match subscription {
        Some(subscription) => Some(subscription.changed().await),
        None => std::future::pending().await,
    }
}

/// Reads the next saved-tab message; never resolves without a saved-tab stream.
async fn profile_tabs_message(
    tabs: Option<&mut ClientStream>,
) -> Option<anyhow::Result<Option<pb::WatchProfileTerminalTabsResponse>>> {
    match tabs {
        Some(tabs) => Some(
            tabs.message::<pb::WatchProfileTerminalTabsResponse>()
                .await
                .map_err(anyhow::Error::from),
        ),
        None => std::future::pending().await,
    }
}

fn saved_tabs(
    selected: Option<DesktopSubscription>,
    response: pb::WatchProfileTerminalTabsResponse,
) -> anyhow::Result<ServerUpdate> {
    let tabs = response.tabs.context("server omitted profile tabs")?;
    let selected = selected.context("saved tabs arrived without a subscription")?;
    Ok(ServerUpdate::Desktop(DesktopEvent::snapshot(
        selected,
        ProfileTerminalTabs::try_from(tabs)?,
    )?))
}

/// Opens a stream the window may not want, such as agents for a window without them.
async fn open_wanted(
    connection: &StreamConnection,
    wanted: bool,
    request: pb::stream_open::Request,
) -> anyhow::Result<Option<ClientStream>> {
    if !wanted {
        return Ok(None);
    }
    Ok(Some(connection.open(request).await?))
}

const PENDING_READ_TIMEOUT: Duration = Duration::from_secs(3);
const REMOTE_AGENTS_WAIT: Duration = Duration::from_secs(1);

/// The next tab in the agent tour, including when neither window is running.
pub async fn pending_session(
    access: &ServerAccess,
    focused: Option<&HostSession>,
) -> anyhow::Result<Option<HostSession>> {
    let deadline = tokio::time::Instant::now() + PENDING_READ_TIMEOUT;
    let (_, connection) = tokio::time::timeout_at(deadline, connect(access))
        .await
        .context("timed out connecting to the Mimux server")??;
    let result = tokio::time::timeout_at(deadline, read_agents(&connection)).await;
    connection.close().await;
    let panel = result.context("timed out reading pending sessions")??;
    Ok(panel.next_pending_session(focused))
}

async fn read_agents(connection: &StreamConnection) -> anyhow::Result<AgentsPanel> {
    let mut agents = AgentsFollower::open(connection, AgentsInterest::AgentsAndThreads).await?;
    let mut panel = AgentsPanel::default();
    let mut update = agents
        .snapshot()
        .await?
        .context("the agents stream closed before its first snapshot")?;
    // The first subscriber starts remote observation. Give those hosts time to answer.
    let deadline = tokio::time::Instant::now() + REMOTE_AGENTS_WAIT;
    loop {
        let (snapshot, history) = update;
        let waiting = snapshot
            .remote_hosts
            .iter()
            .any(|host| matches!(host.observation, RemoteHostAgentsObservation::Pending));
        if let Some(history) = history {
            panel.observe_threads(history);
        }
        panel.observe(snapshot);
        if !waiting || tokio::time::Instant::now() >= deadline {
            break;
        }
        let Ok(next) = tokio::time::timeout_at(deadline, agents.snapshot()).await else {
            break;
        };
        let Some(next) = next? else {
            break;
        };
        update = next;
    }
    Ok(panel)
}

/// Every agent, as changes after a first snapshot, and the thread history when the window shows
/// it, which the server sends whole in its first response and again whenever it changes.
struct AgentsFollower {
    /// Absent when the window follows no agents, or once a server without agents closed it.
    stream: Option<ClientStream>,
    followed: Option<AgentsSnapshot>,
    /// The snapshot of a response whose history went out first.
    pending: Option<AgentsSnapshot>,
}

impl AgentsFollower {
    async fn open(connection: &StreamConnection, interest: AgentsInterest) -> anyhow::Result<Self> {
        let threads = match interest {
            AgentsInterest::None | AgentsInterest::Agents => false,
            AgentsInterest::AgentsAndThreads => true,
        };
        let request = pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            held_summary_fingerprint: None,
            local_only: false,
            changes: true,
            summary: false,
            sync: None,
            threads,
        });
        Ok(Self {
            stream: open_wanted(connection, interest != AgentsInterest::None, request).await?,
            followed: None,
            pending: None,
        })
    }

    /// The next update: a response's history before its agents; never resolves without the
    /// stream.
    async fn next(&mut self) -> anyhow::Result<ServerUpdate> {
        if let Some(snapshot) = self.pending.take() {
            return Ok(ServerUpdate::Agents(snapshot));
        }
        let Some((snapshot, history)) = self.snapshot().await? else {
            return std::future::pending().await;
        };
        Ok(match history {
            Some(history) => {
                self.pending = Some(snapshot);
                ServerUpdate::AgentThreads(history)
            }
            None => ServerUpdate::Agents(snapshot),
        })
    }

    async fn snapshot(
        &mut self,
    ) -> anyhow::Result<Option<(AgentsSnapshot, Option<AgentThreadHistory>)>> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(None);
        };
        // A server without agents closes the stream. The other streams still follow it.
        let Some(mut response) = stream.message::<pb::WatchAgentsResponse>().await? else {
            self.stream = None;
            return Ok(None);
        };
        let history = response.threads.take().and_then(decode_thread_history);
        let snapshot = follow_agents(self.followed.as_ref(), response)?;
        self.followed = Some(snapshot.clone());
        Ok(Some((snapshot, history)))
    }
}

/// The history a response carried; one that does not decode is logged and dropped, keeping the
/// connection and the last history, since the agents themselves still follow.
fn decode_thread_history(threads: pb::AgentThreads) -> Option<AgentThreadHistory> {
    AgentThreadHistory::try_from(threads)
        .inspect_err(|error| {
            tracing::warn!(%error, "the agent thread history did not decode, so it was dropped");
        })
        .ok()
}

/// The wait before following branch state again after its stream failed, as on a server whose
/// git module did not start.
const BRANCHES_RETRY_DELAY: Duration = Duration::from_secs(30);

/// The git module's branch state, which its own stream on the client's channel sends whole each
/// time it changes. A failure of that stream leaves the window's other streams following and
/// tries again later.
struct BranchesFollower {
    client: Option<MimuxClient>,
    stream: Option<tonic::Streaming<gtl_wire::v1::WatchProjectBranchesResponse>>,
}

impl BranchesFollower {
    async fn open(client: &MimuxClient, wanted: bool) -> Self {
        let mut follower = Self {
            client: wanted.then(|| client.clone()),
            stream: None,
        };
        follower.reopen().await;
        follower
    }

    async fn reopen(&mut self) {
        let Some(client) = &self.client else {
            return;
        };
        self.stream = match client
            .git_projects()
            .watch_project_branches(gtl_wire::v1::WatchProjectBranchesRequest {
                scope_filter: gtl_wire::v1::ProjectScopeFilter::All.into(),
            })
            .await
        {
            Ok(response) => Some(response.into_inner()),
            Err(error) => {
                tracing::debug!(error = %error.message(), "following branch state failed");
                None
            }
        };
    }

    /// The next state; never resolves for a window that shows none.
    async fn next(&mut self) -> ProjectBranchesSnapshot {
        loop {
            if self.client.is_none() {
                return std::future::pending().await;
            }
            let Some(stream) = self.stream.as_mut() else {
                tokio::time::sleep(BRANCHES_RETRY_DELAY).await;
                self.reopen().await;
                continue;
            };
            let failure = match stream.message().await {
                Ok(Some(response)) => {
                    match gtl_wire::proto::project_branches::decode_snapshot(response) {
                        Ok(snapshot) => return snapshot,
                        Err(error) => error.to_string(),
                    }
                }
                Ok(None) => "the branch state stream closed".to_owned(),
                Err(error) => error.message().to_owned(),
            };
            tracing::debug!(failure, "branch state stopped; following it again later");
            self.stream = None;
        }
    }
}

const USAGE_REQUEST: pb::stream_open::Request =
    pb::stream_open::Request::Usage(pb::WatchUsageRequest {});

/// Follows every app's items in detail, one app per response.
const APP_ITEMS_REQUEST: pb::stream_open::Request =
    pb::stream_open::Request::AppItems(pb::WatchAppItemsRequest {
        held_summary_fingerprint: None,
        summary: false,
        viewed_app_id: None,
    });

/// The configured apps' items, which their stream sends one app per response.
struct AppItemsFollower {
    /// Absent when the window shows no items, or once a server before apps closed the stream.
    stream: Option<ClientStream>,
    /// In configuration order, as the first responses arrive.
    feeds: Vec<Arc<AppFeed>>,
}

impl AppItemsFollower {
    async fn open(connection: &StreamConnection, wanted: bool) -> anyhow::Result<Self> {
        Ok(Self {
            stream: open_wanted(connection, wanted, APP_ITEMS_REQUEST).await?,
            feeds: Vec::new(),
        })
    }

    /// Every app's items after any app's change; never resolves without the stream.
    async fn next(&mut self) -> anyhow::Result<Vec<Arc<AppFeed>>> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return std::future::pending().await;
            };
            // As for agents, a server before apps closes their stream.
            let Some(response) = stream.message::<pb::WatchAppItemsResponse>().await? else {
                self.stream = None;
                continue;
            };
            let Some(feed) = response.app else {
                continue;
            };
            let feed = Arc::new(AppFeed::try_from(feed)?);
            match self
                .feeds
                .iter_mut()
                .find(|followed| followed.app == feed.app)
            {
                Some(followed) => *followed = feed,
                None => self.feeds.push(feed),
            }
            return Ok(self.feeds.clone());
        }
    }
}

/// Reads the next usage snapshot; never resolves without a usage stream.
async fn usage_message(
    usage: Option<&mut ClientStream>,
) -> Option<anyhow::Result<Option<pb::WatchUsageResponse>>> {
    match usage {
        Some(usage) => Some(usage.message().await.map_err(anyhow::Error::from)),
        None => std::future::pending().await,
    }
}

/// Changes of the catalog the window shows.
struct CatalogChangesFollower {
    /// Absent when the window shows no catalog, or once a server before catalog changes closed
    /// the stream.
    stream: Option<ClientStream>,
}

impl CatalogChangesFollower {
    async fn open(
        connection: &StreamConnection,
        held: Option<HeldCatalog>,
    ) -> anyhow::Result<Self> {
        let Some(held) = held else {
            return Ok(Self { stream: None });
        };
        let request = pb::stream_open::Request::CatalogChanges(held.request(Instant::now()));
        Ok(Self {
            stream: Some(connection.open(request).await?),
        })
    }

    /// Waits until the window's catalog changed, noting in `held` the revisions it then reads;
    /// never resolves without the stream.
    async fn next(&mut self, held: &mut Option<HeldCatalog>) -> anyhow::Result<()> {
        loop {
            let Some(stream) = self.stream.as_mut() else {
                return std::future::pending().await;
            };
            // As for agents, a server before catalog changes closes their stream.
            let Some(changes) = stream.message::<pb::WatchCatalogChangesResponse>().await? else {
                self.stream = None;
                continue;
            };
            if let Some(revisions) = changes.revisions {
                *held = Some(HeldCatalog::Revisions(revisions));
            }
            if changes.profiles || changes.projects {
                return Ok(());
            }
        }
    }
}

fn tab_title_mode(
    message: Option<pb::WatchSystemSettingsResponse>,
) -> anyhow::Result<ServerUpdate> {
    let settings = message
        .context("the settings stream closed")?
        .settings
        .context("server omitted system settings")?;
    Ok(ServerUpdate::Desktop(DesktopEvent::TabTitleMode(
        mimux_wire::decode_terminal_tab_title_mode(settings.terminal_tab_title_mode)?,
    )))
}

async fn open_profile_tabs(
    connection: &StreamConnection,
    subscription: DesktopSubscription,
) -> anyhow::Result<ClientStream> {
    Ok(connection
        .open(pb::stream_open::Request::ProfileTabs(
            pb::WatchProfileTerminalTabsRequest {
                held_fingerprint: None,
                profile_id: *subscription.profile_id.as_ref(),
            },
        ))
        .await?)
}

/// Builds the frame before any await, since a watch reference must not live across one.
fn subscribe_frame(interest: &mut watch::Receiver<TerminalActivitySubscriptions>) -> Bytes {
    let subscriptions = interest.borrow_and_update().clone();
    Bytes::from(terminal_activity::encode_client(
        TerminalActivityClientFrame::Subscribe(subscriptions),
    ))
}

async fn send_frame(stream: &mut ClientStream, frame: Bytes) -> anyhow::Result<()> {
    tokio::time::timeout(SEND_TIMEOUT, stream.send(frame))
        .await
        .context("the server stopped reading subscription changes")??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use mimux_client::local_server::LocalEndpoint;
    use mimux_models::connections::ConfiguredServerPort;

    use super::*;
    use crate::server_link::ServerReach;

    /// Bounds each wait for the follower, whose first retries come within a few seconds.
    const WAIT_MAX: Duration = Duration::from_secs(10);

    /// The cause and retry time of the next loss the link reports.
    async fn next_loss(reach: &mut watch::Receiver<ServerReach>) -> Option<(String, Instant)> {
        tokio::time::timeout(WAIT_MAX, reach.changed())
            .await
            .ok()?
            .ok()?;
        match reach.borrow_and_update().clone() {
            ServerReach::Lost { cause, retry_at } => Some((cause, retry_at)),
            ServerReach::Reached | ServerReach::Refused { .. } => None,
        }
    }

    #[test]
    fn only_a_connection_that_held_starts_the_backoff_over() {
        let mut backoff = ReconnectBackoff::default();
        let delays: Vec<_> = std::iter::repeat_with(|| backoff.next_delay(None))
            .take(6)
            .collect();
        assert_eq!(
            delays,
            [500, 1000, 2000, 4000, 5000, 5000].map(Duration::from_millis)
        );

        // A connection that delivered updates but failed within moments keeps backing off.
        let briefly = CONNECTION_STABLE_DURATION_MIN.saturating_sub(Duration::from_millis(1));
        assert_eq!(backoff.next_delay(Some(briefly)), RECONNECT_DELAY_MAX);

        assert_eq!(
            backoff.next_delay(Some(CONNECTION_STABLE_DURATION_MIN)),
            RECONNECT_DELAY_MIN
        );
        assert_eq!(backoff.next_delay(None), RECONNECT_DELAY_MIN * 2);
        backoff.reset();
        assert_eq!(backoff.next_delay(None), RECONNECT_DELAY_MIN);
    }

    #[test]
    fn a_window_claims_its_catalogs_age_until_it_knows_revisions() {
        let read_at = Instant::now();
        let launch = HeldCatalog::ReadAt(read_at).request(read_at + Duration::from_secs(2));
        assert_eq!((launch.known, launch.held_for_ms), (None, Some(2_000)));

        let revisions = pb::CatalogRevisions {
            epoch: 1,
            profiles: 2,
            projects: 3,
            terminal_configuration: 4,
        };
        let resumed = HeldCatalog::Revisions(revisions).request(read_at);
        assert_eq!(
            (resumed.known, resumed.held_for_ms),
            (Some(revisions), None)
        );
    }

    #[tokio::test]
    async fn a_lost_server_reports_each_next_attempt_and_retries_at_once_on_request() {
        let runtime = tempfile::tempdir().unwrap();
        let port = ConfiguredServerPort::DEFAULT;
        let access = ServerAccess::new(
            LocalEndpoint::from_runtime_directory(runtime.path(), port).unwrap(),
            port,
            ServerLink::default(),
        )
        .unwrap();
        let link = access.link().clone();
        let mut reach = link.reach();
        let (_activity, activity) = watch::channel(TerminalActivitySubscriptions::default());
        let (updates, mut received) = mpsc::channel(16);
        let follower = tokio::spawn(follow_server_updates(
            access,
            Interests {
                subscription: None,
                activity,
                agents: AgentsInterest::None,
                usage: false,
                app_items: false,
                branches: false,
                catalog: None,
            },
            updates,
        ));

        let (cause, first_retry) = next_loss(&mut reach).await.unwrap();
        assert!(cause.contains("no mimux server on port 7681"), "{cause}");
        assert!(first_retry.saturating_duration_since(Instant::now()) <= RECONNECT_DELAY_MIN);
        assert!(matches!(
            received.recv().await,
            Some(ServerUpdate::Desktop(DesktopEvent::Disconnected { message, .. }))
                if message == RECONNECTING_MESSAGE
        ));

        // The second attempt waits twice as long; a request cuts that wait short.
        let (_, second_retry) = next_loss(&mut reach).await.unwrap();
        link.retry_now();
        let (_, third_retry) = next_loss(&mut reach).await.unwrap();
        assert!(third_retry < second_retry);

        drop(received);
        tokio::time::timeout(WAIT_MAX, follower)
            .await
            .unwrap()
            .unwrap();
    }
}
