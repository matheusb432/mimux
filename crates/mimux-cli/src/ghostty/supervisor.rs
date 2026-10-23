use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_application::ghostty::{
    Desktop, DesktopEvent, DesktopSubscription, apply_desktop_event,
    execute_desktop_action::{self, ExecuteDesktopAction},
    expire_desktop_preview,
    focus_existing_desktop::{self, FocusExistingDesktop},
    initialize_desktop::{self, InitializeDesktop},
    ports::NativeTabCloseReason,
    require_tmux,
    restore_desktop_appearance::{self, RestoreDesktopAppearance},
};
use mimux_client::{request, streaming::StreamConnection};
use mimux_infra::ghostty::{
    control::GhosttyProxy, launch, renderer::GhosttyRenderer, settings::Settings,
};
use mimux_models::{
    ProfileTerminalTabs, RemoteHostSessions, connections::ConfiguredServerPort,
    ghostty::ActivationToken, terminal_activity::TerminalActivitySubscriptions,
};
use mimux_wire::{
    pb,
    terminal_activity::{self, TerminalActivityClientFrame},
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};

use super::desktop;
use crate::rpc::desktop_client::RpcDesktopClient;

const RENDERER_CALL_TIMEOUT: Duration = Duration::from_secs(10);

enum Event {
    Desktop(DesktopEvent),
    Quit,
}

pub(super) enum Supervision {
    FocusedExisting,
    Ended,
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    profile: Option<String>,
    binary: &Path,
    config: &Path,
) -> anyhow::Result<Supervision> {
    nix::unistd::setsid().context("detaching the desktop from the terminal")?;
    let bus = match session_bus().await {
        Ok(bus) => bus,
        Err(error) => {
            super::binary::require(binary, config)?;
            return Err(error).context("connecting to the desktop session bus");
        }
    };
    let (requests, mut incoming) = mpsc::channel(32);
    desktop::serve(&bus, requests).await?;
    if !claim_desktop_name(&bus, port).await? {
        focus_existing(port, profile).await?;
        return Ok(Supervision::FocusedExisting);
    }
    super::binary::require(binary, config)?;
    let mut client = RpcDesktopClient::connect(port).await?;
    let settings = Settings::new(config, port.get())?;
    mimux_infra::ghostty::desktop_entry::install_if_missing(port.get(), &settings, config)
        .context("registering the desktop with the application launcher")?;
    let inherited = mimux_infra::ghostty::inherited::read(binary, &settings).await?;
    let mut desktop = initialize_desktop::execute(
        InitializeDesktop {
            requested_profile: profile,
            inherited,
        },
        &client,
        &settings,
    )
    .await?;
    let (mut child, renderer) = launch::start(&bus, port.get(), binary, &settings, config).await?;
    let (sender, mut events) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    start_native_events(renderer.proxy(), &mut tasks, sender.clone()).await?;
    let mut subscription = desktop.subscription();
    let (profile_changes, profiles) = watch::channel(subscription);
    tasks.spawn(watch(port, profiles, sender.clone()));
    let (activity_interest, activity_interests) =
        watch::channel(desktop.activity_subscriptions(None));
    tasks.spawn(watch_metadata(port, activity_interests, sender.clone()));
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut hangup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // Release the caller's output before the loop answers the request `open` waits on.
    redirect_output(port, config)?;
    let mut published = desktop.state();
    let outcome: anyhow::Result<()> = async {
        loop {
            tokio::select! {
                status = child.wait() => { status?; break; }
                _ = tokio::signal::ctrl_c() => break,
                _ = terminate.recv() => break,
                _ = hangup.recv() => break,
                Some(request) = incoming.recv() => {
                    answer(request, &mut desktop, &mut client, &renderer, &settings).await;
                }
                Some(event) = events.recv() => match event {
                    Event::Quit => break,
                    Event::Desktop(event) => {
                        if let Err(error) = apply_desktop_event::execute(event, &mut desktop, &mut client, &renderer, &settings).await {
                            desktop.report_error(&error);
                        }
                    },
                },
                _ = tick.tick() => expire_desktop_preview::execute(Instant::now(), &mut desktop, &renderer, &settings).await?,
                Some(_) = tasks.join_next() => {},
            }
            let next = desktop.subscription();
            if next != subscription {
                subscription = next;
                profile_changes.send_replace(next);
            }
            follow_tabs_activity(&activity_interest, &desktop);
            let next_state = desktop.state();
            if next_state != published {
                desktop::notify_changed(&bus).await?;
                published = next_state;
            }
        }
        Ok(())
    }.await;
    let cleanup = shutdown(&mut desktop, &renderer, &settings, &mut tasks, &mut child).await;
    let ended = outcome
        .and(cleanup)
        .and(refresh_launcher(port, &settings, config));
    ended.map(|()| Supervision::Ended)
}

/// Resubscribes the title stream only when the desktop's own tabs change.
fn follow_tabs_activity(
    interest: &watch::Sender<TerminalActivitySubscriptions>,
    desktop: &Desktop,
) {
    let next = desktop.activity_subscriptions(None);
    interest.send_if_modified(|current| {
        let changed = *current != next;
        *current = next;
        changed
    });
}

/// Claims the port's desktop name; false when another desktop already owns it.
async fn claim_desktop_name(
    bus: &zbus::Connection,
    port: ConfiguredServerPort,
) -> anyhow::Result<bool> {
    match bus
        .request_name_with_flags(
            desktop::name(port.get()),
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await
    {
        Ok(
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner,
        ) => Ok(true),
        Err(zbus::Error::NameTaken) => Ok(false),
        Ok(other) => anyhow::bail!("unexpected desktop name ownership: {other:?}"),
        Err(error) => Err(error.into()),
    }
}

async fn answer(
    request: desktop::Request,
    desktop: &mut Desktop,
    client: &mut RpcDesktopClient,
    renderer: &GhosttyRenderer,
    settings: &Settings,
) {
    let result = execute_desktop_action::execute(
        ExecuteDesktopAction {
            action: request.action,
            now: Instant::now(),
        },
        desktop,
        client,
        renderer,
        settings,
    )
    .await;
    let reply = match result {
        Ok(()) => Ok(desktop.state()),
        Err(error) => {
            desktop.report_error(&error);
            Err(desktop.state().message)
        }
    };
    let _ = request.reply.send(reply);
}

/// Applies launcher entry changes once the window is gone, so no open window keeps the old one.
fn refresh_launcher(
    port: ConfiguredServerPort,
    settings: &Settings,
    config: &Path,
) -> anyhow::Result<()> {
    mimux_infra::ghostty::desktop_entry::install(port.get(), settings, config)
        .context("refreshing the application launcher entry")
}

/// Bounds every call the companion makes, so a renderer stuck closing a tab fails the request
/// instead of stalling every later desktop event.
async fn session_bus() -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .method_timeout(RENDERER_CALL_TIMEOUT)
        .build()
        .await
}

fn redirect_output(port: ConfiguredServerPort, config: &Path) -> anyhow::Result<()> {
    let path = mimux_infra::ghostty::settings::companion_log_path(config, port.get())?;
    let log = mimux_infra::ghostty::settings::create_log(&path)
        .with_context(|| format!("creating `{}`", path.display()))?;
    nix::unistd::dup2_stdout(&log)?;
    nix::unistd::dup2_stderr(&log)?;
    Ok(())
}

/// Raises the running desktop with the launcher's activation token, when it passed one, so the
/// shell lets the window take focus.
async fn focus_existing(port: ConfiguredServerPort, profile: Option<String>) -> anyhow::Result<()> {
    let activation_token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok())
        .and_then(|token| ActivationToken::try_new(token).ok());
    focus_existing_desktop::execute(
        FocusExistingDesktop {
            requested_profile: profile,
            activation_token,
        },
        &RpcDesktopClient::for_port(port),
        &mimux_infra::ghostty::controller::Controller::new(port.get()),
    )
    .await?;
    Ok(())
}

async fn shutdown(
    desktop: &mut Desktop,
    renderer: &GhosttyRenderer,
    settings: &Settings,
    tasks: &mut JoinSet<()>,
    child: &mut tokio::process::Child,
) -> anyhow::Result<()> {
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    restore_desktop_appearance::execute(
        RestoreDesktopAppearance::Shutdown,
        desktop,
        renderer,
        settings,
    )
    .await?;
    let _ = tokio::time::timeout(Duration::from_secs(2), renderer.proxy().quit()).await;
    if tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
    }
    Ok(())
}

async fn watch(
    port: ConfiguredServerPort,
    mut subscription: watch::Receiver<DesktopSubscription>,
    sender: mpsc::Sender<Event>,
) {
    let mut delay = Duration::from_millis(500);
    loop {
        if let Err(error) = watch_subscription(port, &mut subscription, &sender, &mut delay).await {
            let generation = subscription.borrow().generation;
            if sender
                .send(Event::Desktop(DesktopEvent::Disconnected {
                    generation,
                    message: format!("Reconnecting: {error:#}"),
                }))
                .await
                .is_err()
            {
                return;
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

async fn watch_subscription(
    port: ConfiguredServerPort,
    subscription: &mut watch::Receiver<DesktopSubscription>,
    sender: &mpsc::Sender<Event>,
    delay: &mut Duration,
) -> anyhow::Result<()> {
    let client = crate::rpc::connect(port).await?;
    require_tmux::execute((), &RpcDesktopClient::new(port, client.clone())).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await?
        .into_inner();
    let connection =
        StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}")).await?;
    loop {
        let selected = *subscription.borrow_and_update();
        let mut stream = connection
            .open(pb::stream_open::Request::ProfileTabs(
                pb::WatchProfileTerminalTabsRequest {
                    profile_id: *selected.profile_id.as_ref(),
                },
            ))
            .await?;
        loop {
            let message: pb::WatchProfileTerminalTabsResponse = tokio::select! {
                biased;
                changed = subscription.changed() => { changed?; break; }
                message = stream.message() => message?.context("tab subscription closed")?,
            };
            let tabs = ProfileTerminalTabs::try_from(
                message.tabs.context("server omitted profile tabs")?,
            )?;
            sender
                .send(Event::Desktop(DesktopEvent::snapshot(selected, tabs)?))
                .await?;
            *delay = Duration::from_millis(500);
        }
    }
}

/// Follows server-owned titles, settings, and remote host observations.
async fn watch_metadata(
    port: ConfiguredServerPort,
    mut interests: watch::Receiver<TerminalActivitySubscriptions>,
    sender: mpsc::Sender<Event>,
) {
    let mut delay = Duration::from_millis(500);
    let mut reported = false;
    loop {
        let result =
            watch_metadata_streams(port, &mut interests, &sender, &mut delay, &mut reported).await;
        if sender.is_closed() {
            return;
        }
        if let Err(error) = result
            && !std::mem::replace(&mut reported, true)
        {
            eprintln!("desktop metadata updates interrupted: {error:#}");
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

async fn watch_metadata_streams(
    port: ConfiguredServerPort,
    interests: &mut watch::Receiver<TerminalActivitySubscriptions>,
    sender: &mpsc::Sender<Event>,
    delay: &mut Duration,
    reported: &mut bool,
) -> anyhow::Result<()> {
    let client = crate::rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await?
        .into_inner();
    let connection =
        StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}")).await?;
    let mut activity = connection
        .open(pb::stream_open::Request::Activity(true))
        .await?;
    // A watch reference must not live across an await, so each frame is built before sending.
    let subscribe = |interests: &mut watch::Receiver<TerminalActivitySubscriptions>| {
        let subscriptions = interests.borrow_and_update().clone();
        bytes::Bytes::from(terminal_activity::encode_client(
            TerminalActivityClientFrame::Subscribe(subscriptions),
        ))
    };
    activity.send(subscribe(interests)).await?;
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
    loop {
        let event = tokio::select! {
            changed = interests.changed() => {
                changed?;
                activity.send(subscribe(interests)).await?;
                continue;
            }
            frame = activity.next() => {
                let frame = frame.context("activity stream closed")??;
                DesktopEvent::session_titles(&terminal_activity::decode(&frame)?)
            }
            message = settings.message::<pb::WatchSystemSettingsResponse>() => {
                let settings = message?
                    .context("settings stream closed")?
                    .settings
                    .context("server omitted system settings")?;
                DesktopEvent::TabTitleMode(mimux_wire::decode_terminal_tab_title_mode(
                    settings.terminal_tab_title_mode,
                )?)
            }
            message = remote_hosts.message::<pb::WatchRemoteHostsResponse>() => {
                let hosts = message?.context("remote host stream closed")?.remote_hosts;
                DesktopEvent::RemoteHosts(hosts.into_iter()
                    .map(RemoteHostSessions::try_from)
                    .collect::<Result<_, _>>()?)
            }
        };
        sender.send(Event::Desktop(event)).await?;
        *delay = Duration::from_millis(500);
        *reported = false;
    }
}

async fn start_native_events(
    ghostty: &GhosttyProxy<'static>,
    tasks: &mut JoinSet<()>,
    sender: mpsc::Sender<Event>,
) -> anyhow::Result<()> {
    let mut signals = ghostty.inner().receive_all_signals().await?;
    tasks.spawn(async move {
        while let Some(signal) = signals.next().await {
            let event = match signal
                .header()
                .member()
                .map(zbus::names::MemberName::as_str)
            {
                Some("TabClosed") => match signal.body().deserialize::<(u64, String, String)>() {
                    Ok((_, key, reason)) => Event::Desktop(DesktopEvent::Closed {
                        key,
                        reason: NativeTabCloseReason::from_ghostty(&reason),
                    }),
                    Err(_) => break,
                },
                Some("WindowClosing") => Event::Quit,
                Some("NewTabRequested") => Event::Desktop(DesktopEvent::NewTab),
                _ => continue,
            };
            if sender.send(event).await.is_err() {
                return;
            }
        }
        let _ = sender.send(Event::Quit).await;
    });
    Ok(())
}
