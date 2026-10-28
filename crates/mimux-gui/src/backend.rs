//! The window's work off the GTK thread: a Tokio runtime that runs the desktop or quake task and
//! the tab terminals' stream tasks, or the development window's program pump.

use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use mimux_client::local_server;
use mimux_gui::{
    desktop::{
        DesktopOptions, DesktopTask, appearance::AppearanceEditor, requests::DesktopRequests,
    },
    file_preview::FilePreviewReader,
    port_directory,
    quake::{QuakeOptions, QuakeTask},
    server_access::ServerAccess,
    server_link::ServerLink,
    session_window_state::SessionWindowStateFile,
    tab_terminal::{
        InputSettings, ProgramCommand, ProgramTerminalOptions, StartTabTerminalError, TabTerminal,
        TabTerminalEvents, TerminalSettings, TerminalStreamConnector,
    },
    terminal_cells::terminal_defaults,
    window_shell::{
        ShellCommand, TerminalLauncher, TerminalNotices, WindowSessions, WindowShell,
        settings_program::{ProgramSearch, SettingsProgram},
    },
};
use mimux_models::{connections::ConfiguredServerPort, ghostty::config::GhosttyConfig};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout};
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::mpsc;

use crate::{
    appearance_panel_widget::AppearanceLink,
    surface_layout,
    terminal_config::{self, ConfigSource, TerminalConfig, TerminalConfigLoad},
    window_role::WindowRole,
};

/// Stream tasks wait on the network, so two workers serve every tab.
const WORKER_THREADS: usize = 2;
const CONNECT_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the wait for background tasks after the window closed.
const SHUTDOWN_DURATION_MAX: Duration = Duration::from_secs(2);
/// Desktop commands queued for the GTK main thread before the desktop waits for it.
const COMMAND_CAPACITY: usize = 64;
/// Ghostty's `scrollback-limit` default.
const SCROLLBACK_BYTES_MAX: usize = 10_000_000;

pub(crate) struct Backend {
    runtime: tokio::runtime::Runtime,
}

/// The task that decides which sessions a window shows: the desktop following the selected
/// profile's saved tabs, or the quake keeping its own.
enum Controller {
    Desktop(Box<DesktopTask>),
    Quake(Box<QuakeTask>),
}

/// A connected controller, and what the window's tab terminals need.
pub(crate) struct StartedDesktop {
    controller: Controller,
    connector: TerminalStreamConnector,
    file_reader: FilePreviewReader,
    terminal: TerminalConfigLoad,
    config_source: ConfigSource,
    server_link: ServerLink,
    /// The session window's Settings tab program; the quake has no Settings tab.
    settings: Option<SettingsProgram>,
    /// Where the session window remembers itself; the quake keeps its own settings.
    window_state: Option<SessionWindowStateFile>,
    /// The port's shared appearance, independent of the role's sessions.
    appearance: AppearanceEditor,
    appearance_task: Option<Box<DesktopTask>>,
    /// Mimux's configuration, which names the shader catalog the Appearance panel offers.
    configuration: PathBuf,
}

impl StartedDesktop {
    /// Logs the terminal configuration's files, diagnostics, and font.
    pub(crate) fn log_terminal_config(&self) {
        self.terminal.log();
    }

    /// Has the session window's desktop answer settings pickers' `requests`; the quake keeps
    /// no appearance to answer for.
    pub(crate) fn answer_requests(&mut self, requests: DesktopRequests) {
        if let Controller::Desktop(task) = &mut self.controller {
            task.answer_requests(requests);
        }
    }
}

/// The window's ends of the desktop and its terminals.
pub(crate) struct WindowLink {
    pub(crate) shell: WindowShell,
    pub(crate) notices: TerminalNotices,
    pub(crate) commands: mpsc::Receiver<ShellCommand>,
    pub(crate) desktop: tokio::task::JoinHandle<anyhow::Result<()>>,
    pub(crate) terminal: TerminalConfig,
    /// Where the terminal configuration loads from, which the window loads again on reloads.
    pub(crate) config_source: ConfigSource,
    /// The files the terminal configuration depends on, which the window watches.
    pub(crate) config_files: Vec<PathBuf>,
    /// What the controller learns about reaching the server, and the window's retry requests.
    pub(crate) server_link: ServerLink,
    /// Where the session window remembers whether its Agents panel is open; absent for the quake.
    pub(crate) window_state: Option<SessionWindowStateFile>,
    pub(crate) appearance: AppearanceLink,
    pub(crate) file_reader: FilePreviewReader,
}

impl Backend {
    pub(crate) fn new() -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKER_THREADS)
            .thread_name("mimux-gui-worker")
            .enable_all()
            .build()
            .context("starting the background runtime")?;
        Ok(Self { runtime })
    }

    /// Starts the role's controller before the window opens, so its failures print like other
    /// launch errors, and loads the terminal configuration and measures its font at `scale`, the
    /// content scale the window is expected to open at. Only the session window selects
    /// `profile`.
    pub(crate) fn start_desktop(
        &self,
        role: WindowRole,
        port: ConfiguredServerPort,
        profile: Option<String>,
        configuration: PathBuf,
        scale: ContentScale,
    ) -> anyhow::Result<StartedDesktop> {
        let config_source = ConfigSource::User {
            appearance: port_directory::appearance_config_path(&configuration, port),
        };
        let load_terminal = || {
            let source = config_source.clone();
            self.runtime.spawn_blocking(move || source.load(scale))
        };
        let settings = (role == WindowRole::Main).then(|| {
            SettingsProgram::new(port, configuration.clone(), ProgramSearch::from_process())
        });
        let window_state =
            (role == WindowRole::Main).then(|| SessionWindowStateFile::new(&configuration, port));
        let credential = local_server::read_host_credential()
            .context("reading the host credential for the window")?;
        let access = ServerAccess::loopback(port.get(), &credential)?;
        let (controller, terminal, appearance, appearance_task) = match role {
            WindowRole::Main => {
                let mut task = self
                    .runtime
                    .block_on(DesktopTask::start(DesktopOptions {
                        access: access.clone(),
                        port,
                        profile,
                        configuration: configuration.clone(),
                        inherited: terminal_config::inherited_appearance,
                    }))
                    .context("starting the desktop")?;
                let editor = task.appearance_editor();
                // Starting writes the saved appearance choices, which the terminals load.
                (
                    Controller::Desktop(Box::new(task)),
                    load_terminal(),
                    editor,
                    None,
                )
            }
            WindowRole::Quake => {
                let controller = self
                    .runtime
                    .block_on(QuakeTask::start(QuakeOptions {
                        access: access.clone(),
                        port,
                        configuration: configuration.clone(),
                    }))
                    .map(|task| Controller::Quake(Box::new(task)))
                    .context("starting the quake window's sessions")?;
                let mut task = self
                    .runtime
                    .block_on(DesktopTask::start_appearance(DesktopOptions {
                        access: access.clone(),
                        port,
                        profile: None,
                        configuration: configuration.clone(),
                        inherited: terminal_config::inherited_appearance,
                    }))
                    .context("starting the quake appearance editor")?;
                let editor = task.appearance_editor();
                (controller, load_terminal(), editor, Some(Box::new(task)))
            }
        };
        let client = self
            .runtime
            .block_on(async { tokio::time::timeout(CONNECT_DURATION_MAX, access.connect()).await })
            .with_context(|| {
                format!(
                    "the Mimux server on port {port} did not accept a connection within {} seconds",
                    CONNECT_DURATION_MAX.as_secs()
                )
            })?
            .context("connecting the terminal client")?;
        let terminal = self
            .runtime
            .block_on(terminal)
            .context("loading the terminal configuration")?
            .context("measuring the terminal font")?;
        Ok(StartedDesktop {
            controller,
            file_reader: FilePreviewReader::new(client.clone(), self.runtime.handle().clone()),
            connector: access.terminal_connector(client),
            terminal,
            config_source,
            server_link: access.link().clone(),
            settings,
            window_state,
            appearance,
            appearance_task,
            configuration,
        })
    }

    /// Runs the controller against a new window shell; call it on the GTK main thread, which
    /// owns the shell.
    pub(crate) fn link_window(&self, started: StartedDesktop) -> WindowLink {
        let (commands, commands_receiver) = mpsc::channel(COMMAND_CAPACITY);
        let (events, events_receiver) = mpsc::unbounded_channel();
        let (desktop, sessions) = match started.controller {
            Controller::Desktop(task) => (
                self.runtime.spawn((*task).run(commands, events_receiver)),
                WindowSessions::ProfileTabs,
            ),
            Controller::Quake(task) => (
                {
                    let stop = tokio_util::sync::CancellationToken::new();
                    let appearance = started.appearance_task.map(|appearance| {
                        self.runtime
                            .spawn((*appearance).run_appearance(commands.clone(), stop.clone()))
                    });
                    self.runtime.spawn(run_quake(
                        *task,
                        commands,
                        events_receiver,
                        stop,
                        appearance,
                    ))
                },
                WindowSessions::Own,
            ),
        };
        let launcher = TerminalLauncher {
            runtime: self.runtime.handle().clone(),
            connector: started.connector,
            engine: engine_options(surface_layout::initial_layout(
                started.terminal.config.initial_metrics(),
            )),
            defaults: terminal_defaults(&started.terminal.config.ghostty),
            settings: started.settings,
        };
        let (mut shell, notices) = WindowShell::new(launcher, events, sessions);
        shell.set_terminal_settings(terminal_settings(&started.terminal.config));
        WindowLink {
            shell,
            notices,
            commands: commands_receiver,
            desktop,
            config_source: started.config_source,
            config_files: started.terminal.watched_files(),
            terminal: started.terminal.config,
            server_link: started.server_link,
            window_state: started.window_state,
            file_reader: started.file_reader,
            appearance: AppearanceLink {
                editor: started.appearance,
                configuration: started.configuration,
                runtime: self.runtime.handle().clone(),
            },
        }
    }

    /// Starts `command` on a local pseudo-terminal laid out as `layout`, with `config`'s colors and
    /// cursor, for the development window.
    pub(crate) fn start_program(
        &self,
        command: &ProgramCommand,
        config: &GhosttyConfig,
        layout: SurfaceLayout,
    ) -> Result<(TabTerminal, TabTerminalEvents), StartTabTerminalError> {
        let options = ProgramTerminalOptions {
            engine: engine_options(layout),
            defaults: terminal_defaults(config),
        };
        TabTerminal::start_program(self.runtime.handle(), command, options)
    }

    /// Runs `task` on the background runtime.
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(task);
    }

    /// Runs `future` on the background runtime until it finishes; call it outside the GTK main
    /// loop.
    pub(crate) fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// Stops background tasks, waiting a bounded time for them to finish.
    pub(crate) fn shut_down(self) {
        self.runtime.shutdown_timeout(SHUTDOWN_DURATION_MAX);
    }
}

async fn run_quake(
    task: QuakeTask,
    commands: mpsc::Sender<ShellCommand>,
    events: mpsc::UnboundedReceiver<mimux_gui::window_shell::ShellEvent>,
    stop: tokio_util::sync::CancellationToken,
    appearance: Option<tokio::task::JoinHandle<anyhow::Result<()>>>,
) -> anyhow::Result<()> {
    let result = task.run(commands, events).await;
    stop.cancel();
    if let Some(appearance) = appearance {
        appearance.await??;
    }
    result
}

/// What `config` decides about running terminals.
pub(crate) fn terminal_settings(config: &TerminalConfig) -> TerminalSettings {
    TerminalSettings {
        defaults: terminal_defaults(&config.ghostty),
        input: InputSettings::from_config(&config.ghostty),
    }
}

fn engine_options(layout: SurfaceLayout) -> EngineOptions {
    EngineOptions {
        layout,
        scrollback_bytes_max: SCROLLBACK_BYTES_MAX,
    }
}
