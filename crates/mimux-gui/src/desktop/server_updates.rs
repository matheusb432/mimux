//! What a window's task follows on the server, over one streaming connection: the selected
//! profile's saved tabs when it follows them, the activity of the sessions it shows on every host,
//! the tab title setting, remote host listings, every agent when it marks tabs or shows them, and
//! Claude usage when it shows that.
//!
//! A profile change reopens only the saved-tab stream. Any failure ends the connection; the
//! desktop learns it is disconnected, the server's [`ServerLink`] reports the loss and when the
//! next attempt starts, and a new connection opens after a bounded backoff, or at once when the
//! window asks, and starts every stream with a fresh snapshot.
//!
//! [`ServerLink`]: crate::server_link::ServerLink

use std::time::{Duration, Instant};

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_application::ghostty::{DesktopEvent, DesktopSubscription, require_tmux};
use mimux_client::streaming::{ClientStream, StreamConnection};
use mimux_models::{
    ProfileTerminalTabs, RemoteHostSessions,
    agents::AgentsSnapshot,
    claude_usage::ClaudeUsageSnapshot,
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions},
};
use mimux_wire::{
    pb,
    terminal_activity::{self, TerminalActivityClientFrame},
};
use tokio::sync::{mpsc, watch};

use super::client::RpcDesktopClient;
use crate::server_access::ServerAccess;

const RECONNECT_DELAY_MIN: Duration = Duration::from_millis(500);
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(5);
/// Bounds one subscription frame; a server that stops reading for this long counts as lost.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
/// The desktop's message while it is disconnected; the server link carries the cause.
const RECONNECTING_MESSAGE: &str = "Reconnecting…";

pub(crate) enum ServerUpdate {
    Desktop(DesktopEvent),
    Activity(TerminalActivitySnapshot),
    Agents(AgentsSnapshot),
    Usage(ClaudeUsageSnapshot),
}

/// What the task asks to follow; a change reaches the open connection's streams. Without a
/// subscription, no saved tabs are followed.
pub(crate) struct Interests {
    pub subscription: Option<watch::Receiver<DesktopSubscription>>,
    pub activity: watch::Receiver<TerminalActivitySubscriptions>,
    /// Whether the window follows agents, as session tabs' marks and the Agents panel do.
    pub agents: bool,
    /// Whether the window shows Claude usage, as the session window's Agents panel does.
    pub usage: bool,
}

/// Follows the server until the task drops the receiver of `updates`.
pub(crate) async fn follow_server_updates(
    access: ServerAccess,
    mut interests: Interests,
    updates: mpsc::Sender<ServerUpdate>,
) {
    let link = access.link().clone();
    let mut retry_requests = link.retry_requests();
    let mut delay = RECONNECT_DELAY_MIN;
    loop {
        let connected = tokio::select! {
            () = updates.closed() => return,
            connected = connect(&access) => connected,
        };
        let result = match connected {
            Ok(connection) => {
                link.reached();
                let result =
                    follow_streams(&connection, &mut interests, &updates, &mut delay).await;
                connection.close().await;
                result
            }
            Err(error) => Err(error),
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
        let retry_at = Instant::now() + delay;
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
            () = tokio::time::sleep_until(retry_at.into()) => {
                delay = (delay * 2).min(RECONNECT_DELAY_MAX);
            }
            Ok(()) = retry_requests.changed() => {
                delay = RECONNECT_DELAY_MIN;
                link.lost(format!("{error:#}"), Instant::now());
            }
        }
    }
}

async fn connect(access: &ServerAccess) -> anyhow::Result<StreamConnection> {
    let client = access.connect().await?;
    require_tmux::execute((), &RpcDesktopClient::new(access.clone(), client.clone())).await?;
    Ok(access.open_stream_connection(&client).await?)
}

/// Forwards every stream's updates; `Ok` once the desktop stopped.
async fn follow_streams(
    connection: &StreamConnection,
    interests: &mut Interests,
    updates: &mpsc::Sender<ServerUpdate>,
    delay: &mut Duration,
) -> anyhow::Result<()> {
    let mut activity = connection
        .open(pb::stream_open::Request::Activity(true))
        .await?;
    send_frame(&mut activity, subscribe_frame(&mut interests.activity)).await?;
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest {},
        ))
        .await?;
    let mut remote_hosts = connection
        .open(pb::stream_open::Request::RemoteHosts(
            pb::WatchRemoteHostsRequest {},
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
    let agents_request =
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest { local_only: false });
    let mut agents = open_wanted(connection, interests.agents, agents_request).await?;
    let usage_request = pb::stream_open::Request::Usage(pb::WatchUsageRequest {});
    let mut usage = open_wanted(connection, interests.usage, usage_request).await?;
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
            Some(message) = profile_tabs_message(tabs.as_mut()) => {
                let tabs = message?
                    .context("the saved tab stream closed")?
                    .tabs
                    .context("server omitted profile tabs")?;
                let selected = selected.context("saved tabs arrived without a subscription")?;
                ServerUpdate::Desktop(DesktopEvent::snapshot(
                    selected,
                    ProfileTerminalTabs::try_from(tabs)?,
                )?)
            }
            frame = activity.next() => {
                let frame = frame.context("the activity stream closed")??;
                ServerUpdate::Activity(terminal_activity::decode(&frame)?)
            }
            message = settings.message::<pb::WatchSystemSettingsResponse>() => {
                tab_title_mode(message?)?
            }
            Some(message) = agents_message(agents.as_mut()) => {
                // A server without agents closes the stream; the other streams still follow it.
                let Some(snapshot) = message? else {
                    agents = None;
                    continue;
                };
                ServerUpdate::Agents(AgentsSnapshot::try_from(snapshot)?)
            }
            Some(message) = usage_message(usage.as_mut()) => {
                // As for agents, a server before usage closes its stream.
                let Some(snapshot) = message? else {
                    usage = None;
                    continue;
                };
                ServerUpdate::Usage(ClaudeUsageSnapshot::try_from(snapshot)?)
            }
            message = remote_hosts.message::<pb::WatchRemoteHostsResponse>() => {
                let hosts = message?
                    .context("the remote host stream closed")?
                    .remote_hosts;
                ServerUpdate::Desktop(DesktopEvent::RemoteHosts(
                    hosts
                        .into_iter()
                        .map(RemoteHostSessions::try_from)
                        .collect::<Result<_, _>>()?,
                ))
            }
        };
        if updates.send(update).await.is_err() {
            return Ok(());
        }
        *delay = RECONNECT_DELAY_MIN;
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

/// Reads the next agent snapshot; never resolves without an agent stream.
async fn agents_message(
    agents: Option<&mut ClientStream>,
) -> Option<anyhow::Result<Option<pb::WatchAgentsResponse>>> {
    match agents {
        Some(agents) => Some(agents.message().await.map_err(anyhow::Error::from)),
        None => std::future::pending().await,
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
    use std::net::TcpListener;

    use mimux_models::connections::ConnectionCredential;

    use super::*;
    use crate::server_link::ServerReach;

    /// Bounds each wait for the follower, whose first retries come within a few seconds.
    const WAIT_MAX: Duration = Duration::from_secs(10);

    /// A loopback port nothing listens on, so every connection is refused at once.
    fn refused_port() -> u16 {
        TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port()
    }

    /// The cause and retry time of the next loss the link reports.
    async fn next_loss(reach: &mut watch::Receiver<ServerReach>) -> Option<(String, Instant)> {
        tokio::time::timeout(WAIT_MAX, reach.changed())
            .await
            .ok()?
            .ok()?;
        match reach.borrow_and_update().clone() {
            ServerReach::Lost { cause, retry_at } => Some((cause, retry_at)),
            ServerReach::Reached => None,
        }
    }

    #[tokio::test]
    async fn a_lost_server_reports_each_next_attempt_and_retries_at_once_on_request() {
        let access =
            ServerAccess::loopback(refused_port(), &ConnectionCredential::from_bytes([7; 32]))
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
                agents: false,
                usage: false,
            },
            updates,
        ));

        let (cause, first_retry) = next_loss(&mut reach).await.unwrap();
        assert!(cause.contains("transport error"), "{cause}");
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
