//! What a window's task follows on the server, over one streaming connection: the selected
//! profile's saved tabs when it follows them, the activity of this machine's sessions it shows,
//! the tab title setting, and remote host listings.
//!
//! A profile change reopens only the saved-tab stream. Any failure ends the connection; the
//! desktop learns it is disconnected, and a new connection opens after a bounded backoff and
//! starts every stream with a fresh snapshot.

use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_application::ghostty::{DesktopEvent, DesktopSubscription, require_tmux};
use mimux_client::streaming::{ClientStream, StreamConnection};
use mimux_models::{
    ProfileTerminalTabs, RemoteHostSessions,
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

pub(crate) enum ServerUpdate {
    Desktop(DesktopEvent),
    Activity(TerminalActivitySnapshot),
}

/// What the task asks to follow; a change reaches the open connection's streams. Without a
/// subscription, no saved tabs are followed.
pub(crate) struct Interests {
    pub subscription: Option<watch::Receiver<DesktopSubscription>>,
    pub activity: watch::Receiver<TerminalActivitySubscriptions>,
}

/// Follows the server until the task drops the receiver of `updates`.
pub(crate) async fn follow_server_updates(
    access: ServerAccess,
    mut interests: Interests,
    updates: mpsc::Sender<ServerUpdate>,
) {
    let mut delay = RECONNECT_DELAY_MIN;
    loop {
        let connected = tokio::select! {
            () = updates.closed() => return,
            connected = connect(&access) => connected,
        };
        let result = match connected {
            Ok(connection) => {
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
        let disconnected = DesktopEvent::Disconnected {
            generation,
            message: format!("Reconnecting: {error:#}"),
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
            () = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(RECONNECT_DELAY_MAX);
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
                let settings = message?
                    .context("the settings stream closed")?
                    .settings
                    .context("server omitted system settings")?;
                ServerUpdate::Desktop(DesktopEvent::TabTitleMode(
                    mimux_wire::decode_terminal_tab_title_mode(settings.terminal_tab_title_mode)?,
                ))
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
