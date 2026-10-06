use std::{
    path::Path,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures_util::StreamExt as _;
use mimux_application::ghostty::{
    Desktop, DesktopEvent, DesktopSubscription, apply_desktop_event,
    execute_desktop_action::{self, ExecuteDesktopAction},
    expire_desktop_preview,
    focus_existing_desktop::{self, FocusExistingDesktop},
    initialize_desktop::{self, InitializeDesktop},
    require_tmux,
    restore_desktop_appearance::{self, RestoreDesktopAppearance},
};
use mimux_client::{request, streaming::StreamConnection};
use mimux_infra::ghostty::{
    control::GhosttyProxy, launch, renderer::GhosttyRenderer, settings::Settings,
};
use mimux_models::{
    ProfileTerminalTabs, connections::ConfiguredServerPort, ghostty::ActivationToken,
};
use mimux_wire::{pb, terminal_activity};
use tokio::{sync::mpsc, task::JoinSet};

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
    match bus
        .request_name_with_flags(
            desktop::name(port.get()),
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await
    {
        Ok(
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner,
        ) => {}
        Err(zbus::Error::NameTaken) => {
            focus_existing(port, profile).await?;
            return Ok(Supervision::FocusedExisting);
        }
        Ok(other) => anyhow::bail!("unexpected desktop name ownership: {other:?}"),
        Err(error) => return Err(error.into()),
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
    let mut watcher = tasks.spawn(watch(port, subscription, sender.clone()));
    tasks.spawn(watch_titles(port, sender.clone()));
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut hangup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup())?;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // Release the caller's output before the loop answers the request `open` waits on.
    redirect_output(port, config)?;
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
                        if let Err(error) = apply_desktop_event::execute(event, &mut desktop, &mut client, &renderer).await {
                            desktop.report_error(&error);
                        }
                    },
                },
                _ = tick.tick() => expire_desktop_preview::execute(Instant::now(), &mut desktop, &renderer, &settings).await?,
                Some(_) = tasks.join_next() => {},
            }
            let next = desktop.subscription();
            if next != subscription {
                watcher.abort();
                subscription = next;
                watcher = tasks.spawn(watch(port, subscription, sender.clone()));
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
        Ok(()) => Ok(desktop.state().clone()),
        Err(error) => {
            desktop.report_error(&error);
            Err(desktop.state().message.clone())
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
    subscription: DesktopSubscription,
    sender: mpsc::Sender<Event>,
) {
    let mut delay = Duration::from_millis(500);
    loop {
        if let Err(error) = watch_subscription(port, subscription, &sender, &mut delay).await
            && sender
                .send(Event::Desktop(DesktopEvent::Disconnected {
                    generation: subscription.generation,
                    message: format!("Reconnecting: {error:#}"),
                }))
                .await
                .is_err()
        {
            return;
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

async fn watch_subscription(
    port: ConfiguredServerPort,
    subscription: DesktopSubscription,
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
    let mut stream = connection
        .open(pb::stream_open::Request::ProfileTabs(
            pb::WatchProfileTerminalTabsRequest {
                profile_id: *subscription.profile_id.as_ref(),
            },
        ))
        .await?;
    loop {
        let message: pb::WatchProfileTerminalTabsResponse =
            stream.message().await?.context("tab subscription closed")?;
        let tabs =
            ProfileTerminalTabs::try_from(message.tabs.context("server omitted profile tabs")?)?;
        sender
            .send(Event::Desktop(DesktopEvent::snapshot(subscription, tabs)?))
            .await?;
        *delay = Duration::from_millis(500);
    }
}

/// Follows program titles and the tab title mode; a lost connection leaves the last ones in place.
async fn watch_titles(port: ConfiguredServerPort, sender: mpsc::Sender<Event>) {
    let mut delay = Duration::from_millis(500);
    let mut reported = false;
    loop {
        let result = watch_title_streams(port, &sender, &mut delay, &mut reported).await;
        if sender.is_closed() {
            return;
        }
        if let Err(error) = result
            && !std::mem::replace(&mut reported, true)
        {
            eprintln!("tab title updates interrupted: {error:#}");
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

async fn watch_title_streams(
    port: ConfiguredServerPort,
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
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest {},
        ))
        .await?;
    loop {
        let event = tokio::select! {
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
                    Ok((_, key, reason)) => Event::Desktop(DesktopEvent::Closed { key, reason }),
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
