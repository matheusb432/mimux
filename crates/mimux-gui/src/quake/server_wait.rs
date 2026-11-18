//! A quake that started without its server: its window shows the lost-server panel, which offers
//! local shells, while this tries the server again and again, as a window that lost its server
//! does, until the server answers or refuses the quake, after which it tries again only when the
//! window asks. Once the server answers, it starts the quake's appearance editor and sessions and
//! runs them as a quake that started with its server does, beside the local shells the window
//! opened meanwhile.

use std::path::PathBuf;

use anyhow::Context as _;
use mimux_client::{MimuxClient, RpcError};
use mimux_models::{
    connections::{ConfiguredServerPort, ConnectionCredential},
    ghostty::InheritedAppearance,
};
use tokio::{
    sync::mpsc,
    time::{Duration, Instant},
};

use super::{QuakeOptions, QuakeTask};
use crate::{
    desktop::{
        DesktopOptions, DesktopTask, appearance::AwaitingAppearanceRequests,
        client::RpcDesktopClient, server_updates::ReconnectBackoff,
    },
    server_access::{ServerAccess, can_retry},
    server_link::ServerLink,
    session_files::SessionFilesConnection,
    tab_terminal::{HiddenRemoteStream, TerminalStreamConnector},
    window_shell::{ShellCommand, ShellEvent},
};

/// Bounds one attempt's connection to the server and the appearance editor's start, which leave
/// nothing behind when cut short; the quake's sessions start afterwards, unbounded, since cutting
/// that short could leave sessions it started unremembered.
const CONNECT_DURATION_MAX: Duration = Duration::from_secs(20);
/// What the Appearance panel says while the server has not answered.
const APPEARANCE_WAITS: &str = "The appearance needs the Mimux server, which has not answered yet";

/// What the quake needs from the composition root to wait for its server.
pub struct QuakeServerWaitOptions {
    /// The link the window follows, which the wait reports each attempt to.
    pub link: ServerLink,
    /// Why the server did not answer at launch.
    pub cause: String,
    pub port: ConfiguredServerPort,
    /// Mimux's configuration file; the quake keeps its state beside it under `gui/<port>/`.
    pub configuration: PathBuf,
    /// Reads the host credential the window presents, which a server that never started has not
    /// written yet.
    pub credential: fn() -> anyhow::Result<ConnectionCredential>,
    /// Reads the appearance the user's Ghostty configuration resolves to without the appearance
    /// choices.
    pub inherited: fn() -> InheritedAppearance,
    pub hidden_remote: HiddenRemoteStream,
    /// Gives the window's file reads their client once the server answers.
    pub files: SessionFilesConnection,
    /// The window's appearance editor's other end, which the appearance editor adopts.
    pub appearance: AwaitingAppearanceRequests,
}

/// Waits for the quake's server, then runs the quake.
pub struct QuakeServerWait {
    options: QuakeServerWaitOptions,
    /// Why the last attempt failed, which the panel's Details show.
    cause: String,
    /// When the next attempt starts on its own; `None` once the server refused the quake.
    retry_at: Option<Instant>,
    backoff: ReconnectBackoff,
}

/// The server's clients and the quake's appearance editor, started against the server that
/// answered.
struct ConnectedServer {
    access: ServerAccess,
    client: RpcDesktopClient,
    terminals: MimuxClient,
    appearance: DesktopTask,
}

/// The quake's sessions and appearance editor, started against the server that answered, and the
/// connector its tabs' streams open through.
struct StartedQuake {
    quake: QuakeTask,
    appearance: DesktopTask,
    connector: TerminalStreamConnector,
}

impl QuakeServerWait {
    /// Reports the launch's cause and the first retry to the window's link, so the window shows
    /// its lost-server panel from the start.
    #[must_use]
    pub fn new(options: QuakeServerWaitOptions) -> Self {
        let mut backoff = ReconnectBackoff::default();
        let retry_at = Instant::now() + backoff.next_delay(None);
        options
            .link
            .lost(options.cause.clone(), retry_at.into_std());
        Self {
            cause: options.cause.clone(),
            options,
            retry_at: Some(retry_at),
            backoff,
        }
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender:
    /// first waiting for the server, then as [`QuakeTask::run`].
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        mut events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let Some(started) = Box::pin(self.wait(&mut events)).await else {
            return Ok(());
        };
        let QuakeServerWaitOptions {
            link,
            files,
            appearance: awaiting,
            ..
        } = self.options;
        let StartedQuake {
            quake,
            mut appearance,
            connector,
        } = started;
        link.reached();
        files.connect(connector.client().clone());
        if commands
            .send(ShellCommand::ServerConnected(Box::new(connector)))
            .await
            .is_err()
        {
            return Ok(());
        }
        appearance.adopt_appearance_editor(awaiting);
        let stop = tokio_util::sync::CancellationToken::new();
        let editing = tokio::spawn(run_appearance(
            appearance,
            stop.clone(),
            quake.tab_title_modes(),
        ));
        let result = Box::pin(quake.run(commands, events)).await;
        stop.cancel();
        if let Err(error) = editing.await {
            tracing::warn!(%error, "the appearance editor ended abnormally");
        }
        result
    }

    /// Tries the server at each retry, or at once when the window asks, until the quake starts
    /// against it; `None` once the window closes first. A server that refuses the quake is tried
    /// again only when the window asks. Meanwhile the Appearance panel's requests fail, saying
    /// why.
    async fn wait(
        &mut self,
        events: &mut mpsc::UnboundedReceiver<ShellEvent>,
    ) -> Option<StartedQuake> {
        let link = self.options.link.clone();
        let mut retry_requests = link.retry_requests();
        let mut editor_open = true;
        loop {
            loop {
                tokio::select! {
                    () = sleep_until_retry(self.retry_at) => break,
                    Ok(()) = retry_requests.changed() => {
                        self.backoff.reset();
                        break;
                    }
                    event = events.recv() => if closes_window(event.as_ref()) {
                        return None;
                    },
                    open = self.options.appearance.refuse_next(APPEARANCE_WAITS), if editor_open => {
                        editor_open = open;
                    }
                }
            }
            retry_requests.borrow_and_update();
            link.lost(self.cause.clone(), std::time::Instant::now());
            let connected = tokio::select! {
                connected = self.connect_within_bound() => connected,
                () = window_closed(events) => return None,
            };
            // The window's events wait meanwhile, for the quake or the next wait to read.
            let started = match connected {
                Ok(connected) => Box::pin(self.start(connected)).await,
                Err(error) => Err(error),
            };
            let error = match started {
                Ok(started) => return Some(started),
                Err(error) => error,
            };
            self.cause = format!("{error:#}");
            if can_retry(&error) {
                tracing::info!(error = self.cause, "the quake's server does not answer yet");
                let retry_at = Instant::now() + self.backoff.next_delay(None);
                self.retry_at = Some(retry_at);
                link.lost(self.cause.clone(), retry_at.into_std());
            } else {
                tracing::warn!(error = self.cause, "the quake's server refused the quake");
                self.retry_at = None;
                link.refused(refusal_reason(&error), self.cause.clone());
            }
        }
    }

    /// Connects as [`Self::connect`] does, failing past [`CONNECT_DURATION_MAX`].
    async fn connect_within_bound(&self) -> anyhow::Result<ConnectedServer> {
        tokio::time::timeout(CONNECT_DURATION_MAX, self.connect())
            .await
            .with_context(|| {
                format!(
                    "the Mimux server on port {} did not answer within {} seconds",
                    self.options.port,
                    CONNECT_DURATION_MAX.as_secs()
                )
            })?
    }

    /// Connects to the server and starts the quake's appearance editor, whose start checks that
    /// the server keeps sessions and has a profile, before the quake starts any session.
    async fn connect(&self) -> anyhow::Result<ConnectedServer> {
        let options = &self.options;
        let credential =
            (options.credential)().context("reading the host credential for the window")?;
        let access =
            ServerAccess::loopback_sharing(options.port.get(), &credential, options.link.clone())?;
        let terminals = access
            .connect()
            .await
            .context("connecting the terminal client")?;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {}", options.port))?;
        let appearance = Box::pin(DesktopTask::start_appearance(
            DesktopOptions {
                access: access.clone(),
                port: options.port,
                profile: None,
                configuration: options.configuration.clone(),
                inherited: options.inherited,
            },
            client.clone(),
        ))
        .await
        .context("starting the appearance editor")?;
        Ok(ConnectedServer {
            access,
            client,
            terminals,
            appearance,
        })
    }

    /// Starts the quake's sessions on the connected server, as a quake that started with its
    /// server does.
    async fn start(&self, connected: ConnectedServer) -> anyhow::Result<StartedQuake> {
        let ConnectedServer {
            access,
            client,
            terminals,
            appearance,
        } = connected;
        let quake = Box::pin(QuakeTask::start(QuakeOptions {
            access: access.clone(),
            client,
            port: self.options.port,
            configuration: self.options.configuration.clone(),
        }))
        .await
        .context("starting the quake window's sessions")?;
        Ok(StartedQuake {
            quake,
            appearance,
            connector: access.terminal_connector(terminals, self.options.hidden_remote),
        })
    }
}

/// Why the server refused the quake, in a few words: a rejected credential by name, else the
/// failure's innermost error.
fn refusal_reason(error: &anyhow::Error) -> String {
    let code = error.chain().find_map(|cause| {
        cause
            .downcast_ref::<tonic::Status>()
            .map(tonic::Status::code)
            .or_else(|| cause.downcast_ref::<RpcError>().map(RpcError::code))
    });
    if matches!(
        code,
        Some(tonic::Code::Unauthenticated | tonic::Code::PermissionDenied)
    ) {
        return "the host credential was rejected; it may belong to another server's data directory"
            .to_owned();
    }
    error.root_cause().to_string()
}

/// Waits until `retry_at`, or for good without one.
async fn sleep_until_retry(retry_at: Option<Instant>) {
    match retry_at {
        Some(retry_at) => tokio::time::sleep_until(retry_at).await,
        None => std::future::pending().await,
    }
}

/// Answers the window's Appearance panel until `stop`, logging why it stopped early.
async fn run_appearance(
    task: DesktopTask,
    stop: tokio_util::sync::CancellationToken,
    tab_title_modes: tokio::sync::watch::Receiver<mimux_models::TerminalTabTitleMode>,
) {
    if let Err(error) = task.run_appearance(stop, tab_title_modes).await {
        tracing::warn!(
            error = format!("{error:#}"),
            "the appearance editor stopped"
        );
    }
}

/// Whether `event`, `None` once the window dropped its sender, ends the window.
const fn closes_window(event: Option<&ShellEvent>) -> bool {
    matches!(event, None | Some(ShellEvent::WindowClosing))
}

/// Waits until the window closes, ignoring its other events, which concern sessions the quake
/// has not started.
async fn window_closed(events: &mut mpsc::UnboundedReceiver<ShellEvent>) {
    while !closes_window(events.recv().await.as_ref()) {}
}
