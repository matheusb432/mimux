//! The window's work off the GTK thread: a Tokio runtime that runs the desktop, quake, or Ask task
//! and the tab terminals' stream tasks, or the development window's program pump.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures_util::FutureExt as _;
use mimux_client::{MimuxClient, local_server};
use mimux_gui::{
    appearance_choices::ShaderFiles,
    ask::{AskOptions, AskTask},
    desktop::{
        DesktopOptions, DesktopTask,
        appearance::{self, AppearanceEditor, AppearancePreview, AppearanceState},
        client::RpcDesktopClient,
        requests::DesktopRequests,
    },
    quake::{
        QuakeOptions, QuakeTask,
        server_wait::{QuakeServerWait, QuakeServerWaitOptions},
    },
    server_access::ServerAccess,
    server_link::ServerLink,
    session_files::SessionFiles,
    session_window_state::SessionWindowStateFile,
    tab_terminal::{
        InputSettings, ProgramCommand, ProgramTerminalOptions, ProgramTerminalProbe,
        StartTabTerminalError, TabTerminal, TabTerminalEvents, TerminalSettings,
        TerminalStreamConnector,
    },
    terminal_cells::terminal_defaults,
    window_capabilities::WindowCapabilities,
    window_shell::{
        ShellCommand, TerminalLauncher, TerminalNotices, WindowShell,
        local_shell::LocalShellProgram,
        settings_program::{ProgramSearch, SettingsProgram},
    },
};
use mimux_models::{
    TerminalTabTitleMode,
    connections::ConfiguredServerPort,
    ghostty::{Appearance, DesktopWindow, PreviewOwner, config::GhosttyConfig},
};
use mimux_terminal_engine::{EngineOptions, SurfaceLayout};
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::mpsc;

use crate::{
    appearance_panel_widget::AppearanceLink,
    config_reload::ConfigWatch,
    launch_timing::{LaunchStep, LaunchTiming},
    surface_layout,
    terminal_config::{
        self, ConfigSource, EarlierLoads, ShaderPrefetch, TerminalConfig, TerminalConfigLoad,
    },
    window_role::WindowRole,
};

/// Stream tasks wait on the network, so two workers serve every tab.
const WORKER_THREADS: usize = 2;
const CONNECT_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the wait for background tasks after the window closed.
const SHUTDOWN_DURATION_MAX: Duration = Duration::from_secs(2);
/// A terminal configuration loading on the blocking pool.
type TerminalLoad = tokio::task::JoinHandle<TimedTerminalLoad>;

/// A loaded terminal configuration, when its load started and finished, and how long translating
/// its shaders ahead took.
struct TimedTerminalLoad {
    load: Result<TerminalConfigLoad, terminal_config::MeasureCellError>,
    started: Instant,
    finished: Instant,
    prefetch: Option<Duration>,
}

/// Desktop commands queued for the GTK main thread before the desktop waits for it.
const COMMAND_CAPACITY: usize = 64;
/// Ghostty's `scrollback-limit` default.
const SCROLLBACK_BYTES_MAX: usize = 10_000_000;

pub(crate) struct Backend {
    runtime: tokio::runtime::Runtime,
}

/// The task that decides which sessions a window shows: the desktop following the selected
/// profile's saved tabs, the quake keeping its own, or the Ask task showing its conversations.
enum Controller {
    Desktop(Box<DesktopTask>),
    Quake(Box<QuakeTask>),
    /// The quake of a launch its server did not answer, which starts once the server does.
    QuakeAwaitingServer(Box<QuakeServerWait>),
    Ask(Box<AskTask>),
}

/// A connected controller, and what the window's tab terminals need.
pub(crate) struct StartedDesktop {
    controller: Controller,
    /// Absent until the server answers a quake that started without it.
    connector: Option<TerminalStreamConnector>,
    files: SessionFiles,
    terminal: TerminalConfigLoad,
    config_source: ConfigSource,
    server_link: ServerLink,
    /// The Settings tab's program, for a window that offers one.
    settings: Option<SettingsProgram>,
    /// Where a window with an Agents panel remembers it.
    window_state: Option<SessionWindowStateFile>,
    /// The port's shared appearance, independent of the role's sessions, which the Appearance
    /// panel edits.
    appearance: AppearanceEditor,
    /// The task answering the appearance editor of a window without the session window's
    /// desktop, which answers its own.
    appearance_task: Option<Box<DesktopTask>>,
    /// Mimux's configuration, which names the shader catalog the Appearance panel offers.
    configuration: PathBuf,
    port: ConfiguredServerPort,
    /// The window whose values the Appearance panel edits first.
    window: DesktopWindow,
    capabilities: WindowCapabilities,
}

impl StartedDesktop {
    /// Logs the terminal configuration's files, diagnostics, and font.
    pub(crate) fn log_terminal_config(&self) {
        self.terminal.log();
    }

    /// Has the session window's desktop answer settings pickers' `requests`; the quake and Ask
    /// windows serve no settings picker.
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
    /// What the window's configuration reloads from.
    pub(crate) config: ConfigWatch,
    /// What the controller learns about reaching the server, and the window's retry requests.
    pub(crate) server_link: ServerLink,
    /// Where the window remembers whether its Agents panel is open; absent without one.
    pub(crate) window_state: Option<SessionWindowStateFile>,
    /// The Appearance panel's editor.
    pub(crate) appearance: AppearanceLink,
    pub(crate) files: SessionFiles,
    /// The server's port, which names the port's other windows, such as its quake.
    pub(crate) port: ConfiguredServerPort,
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
    /// launch errors, and loads the terminal configuration and measures its font. The controller,
    /// the configuration's load, and the terminals' client start together, except that the
    /// configuration loads after a controller that writes the appearance choices it reads.
    /// Records its steps in `timing`.
    pub(crate) fn start_desktop(
        &self,
        start: DesktopStart,
        timing: &mut LaunchTiming,
    ) -> anyhow::Result<StartedDesktop> {
        let DesktopStart {
            role,
            port,
            profile,
            configuration,
            scale,
            shaders,
        } = start;
        let config_source = ConfigSource::user(&configuration, port, role.desktop_window());
        let capabilities = role.capabilities();
        let settings = capabilities.settings_tab.then(|| {
            SettingsProgram::new(port, configuration.clone(), ProgramSearch::from_process())
        });
        let window_state = capabilities
            .agents_panel
            .then(|| SessionWindowStateFile::new(&configuration, port));
        let credential = local_server::read_host_credential()
            .context("reading the host credential for the window")?;
        let access = ServerAccess::loopback(port.get(), &credential)?;
        let options = DesktopOptions {
            access: access.clone(),
            port,
            profile,
            configuration: configuration.clone(),
            inherited: terminal_config::inherited_appearance,
        };
        let load = TerminalLoadPlan {
            source: config_source.clone(),
            scale,
            shaders,
        };
        let (started, client) = self.runtime.block_on(async {
            let controller = async {
                match role {
                    WindowRole::Main => start_main(options, load).await,
                    // Boxed, as their tasks and appearance editors start side by side.
                    WindowRole::Quake => Box::pin(start_quake(options, load)).await,
                    WindowRole::Ask => Box::pin(start_ask(options, load)).await,
                }
            };
            tokio::try_join!(controller, connect_terminals(&access, port))
        })?;
        timing.finish_at(LaunchStep::SessionsRead, started.sessions_read);
        let terminal = self.finish_terminal_load(started.terminal, timing)?;
        Ok(StartedDesktop {
            controller: started.controller,
            files: SessionFiles::new(client.clone(), self.runtime.handle().clone()),
            connector: Some(access.terminal_connector(client, role.hidden_remote_stream())),
            terminal,
            config_source,
            server_link: access.link().clone(),
            settings,
            window_state,
            appearance: started.appearance,
            appearance_task: started.appearance_task,
            configuration,
            port,
            window: role.desktop_window(),
            capabilities,
        })
    }

    /// Starts a quake whose server did not answer at launch, for `cause`: its window opens on the
    /// lost-server panel while its controller waits for the server, and the terminal
    /// configuration loads at once, with the appearance choices last written.
    pub(crate) fn start_quake_awaiting_server(
        &self,
        start: DesktopStart,
        cause: String,
        timing: &mut LaunchTiming,
    ) -> anyhow::Result<StartedDesktop> {
        let DesktopStart {
            role,
            port,
            profile: _,
            configuration,
            scale,
            shaders,
        } = start;
        let config_source = ConfigSource::user(&configuration, port, role.desktop_window());
        let load = {
            let _runtime = self.runtime.enter();
            TerminalLoadPlan {
                source: config_source.clone(),
                scale,
                shaders,
            }
            .spawn()
        };
        let owner = PreviewOwner::try_new(std::process::id())
            .context("the process id cannot own appearance previews")?;
        let (appearance, awaiting) = appearance::awaiting_desktop(
            owner,
            AppearanceState {
                appearance: Appearance::default(),
                saved: Appearance::default(),
                inherited: terminal_config::inherited_appearance(),
                preview: AppearancePreview::Saved,
                tab_title_mode: TerminalTabTitleMode::default(),
            },
        );
        let (files, files_connection) =
            SessionFiles::awaiting_server(self.runtime.handle().clone());
        let server_link = ServerLink::default();
        let wait = QuakeServerWait::new(QuakeServerWaitOptions {
            link: server_link.clone(),
            cause,
            port,
            configuration: configuration.clone(),
            credential: || Ok(local_server::read_host_credential()?),
            inherited: terminal_config::inherited_appearance,
            hidden_remote: role.hidden_remote_stream(),
            files: files_connection,
            appearance: awaiting,
        });
        let terminal = self.finish_terminal_load(load, timing)?;
        Ok(StartedDesktop {
            controller: Controller::QuakeAwaitingServer(Box::new(wait)),
            connector: None,
            files,
            terminal,
            config_source,
            server_link,
            settings: None,
            window_state: None,
            appearance,
            appearance_task: None,
            configuration,
            port,
            window: role.desktop_window(),
            capabilities: role.capabilities(),
        })
    }

    /// Waits for `load`, recording when it finished and how long it took in `timing`.
    fn finish_terminal_load(
        &self,
        load: TerminalLoad,
        timing: &mut LaunchTiming,
    ) -> anyhow::Result<TerminalConfigLoad> {
        let TimedTerminalLoad {
            load,
            started,
            finished,
            prefetch,
        } = self
            .runtime
            .block_on(load)
            .context("loading the terminal configuration")?;
        let load = load.context("measuring the terminal font")?;
        timing.finish_at(LaunchStep::Configured, finished);
        let work = timing.work_mut();
        work.config_load = Some(finished.saturating_duration_since(started));
        work.shader_translation = Some(load.shader_translation_duration());
        work.shader_prefetch = prefetch;
        Ok(load)
    }

    /// Runs work off the GTK thread, as the Appearance panel reads its choice lists.
    pub(crate) fn runtime_handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    /// Runs the controller against a new window shell; call it on the GTK main thread, which
    /// owns the shell. The quake's restored tabs open at once, so their terminals attach while the
    /// window builds.
    pub(crate) fn link_window(&self, started: StartedDesktop) -> WindowLink {
        let (commands, commands_receiver) = mpsc::channel(COMMAND_CAPACITY);
        let (events, events_receiver) = mpsc::unbounded_channel();
        let launch_tabs = match &started.controller {
            Controller::Quake(task) => Some(task.launch_tabs()),
            Controller::Desktop(_) | Controller::QuakeAwaitingServer(_) | Controller::Ask(_) => {
                None
            }
        };
        let stop = tokio_util::sync::CancellationToken::new();
        // The quake and Ask tasks follow the tab title setting their window's appearance editor
        // shows; the session window's desktop answers its own editor.
        let tab_title_modes = match &started.controller {
            Controller::Quake(task) => Some(task.tab_title_modes()),
            Controller::Ask(task) => Some(task.tab_title_modes()),
            // The quake awaiting its server starts its appearance editor once the server answers.
            Controller::Desktop(_) | Controller::QuakeAwaitingServer(_) => None,
        };
        let appearance =
            started
                .appearance_task
                .zip(tab_title_modes)
                .map(|(appearance, tab_title_modes)| {
                    self.runtime
                        .spawn(run_appearance(*appearance, stop.clone(), tab_title_modes))
                });
        let controller = match started.controller {
            Controller::Desktop(task) => (*task).run(commands, events_receiver).boxed(),
            Controller::Quake(task) => (*task).run(commands, events_receiver).boxed(),
            Controller::QuakeAwaitingServer(wait) => (*wait).run(commands, events_receiver).boxed(),
            Controller::Ask(task) => (*task).run(commands, events_receiver).boxed(),
        };
        let desktop = self
            .runtime
            .spawn(run_beside_appearance(controller, stop, appearance));
        let launcher = TerminalLauncher {
            runtime: self.runtime.handle().clone(),
            connector: started.connector,
            engine: engine_options(surface_layout::initial_layout(
                started.terminal.config.initial_metrics(),
            )),
            defaults: terminal_defaults(&started.terminal.config.ghostty),
            settings: started.settings,
            local_shell: started
                .capabilities
                .local_shell
                .then(LocalShellProgram::from_process)
                .flatten(),
        };
        let (mut shell, notices) = WindowShell::new(launcher, events, started.capabilities);
        shell.set_terminal_settings(terminal_settings(&started.terminal.config));
        shell.set_tab_inherit_working_directory(
            started
                .terminal
                .config
                .ghostty
                .tab_inherit_working_directory,
        );
        if let Some(launch_tabs) = launch_tabs {
            shell.open_launch_tabs(launch_tabs);
        }
        WindowLink {
            shell,
            notices,
            commands: commands_receiver,
            desktop,
            config: ConfigWatch {
                source: started.config_source,
                files: started.terminal.watched_files(),
                earlier: started.terminal.earlier(),
            },
            terminal: started.terminal.config,
            server_link: started.server_link,
            window_state: started.window_state,
            files: started.files,
            port: started.port,
            appearance: AppearanceLink {
                editor: started.appearance,
                configuration: started.configuration,
                shader_files: ShaderFiles::Ghostty,
                runtime: self.runtime.handle().clone(),
                window: started.window,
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
        self.start_probed_program(command, config, layout, None)
    }

    /// Starts `command` as [`Self::start_program`] does, with `probe` hearing its terminal.
    pub(crate) fn start_probed_program(
        &self,
        command: &ProgramCommand,
        config: &GhosttyConfig,
        layout: SurfaceLayout,
        probe: Option<std::sync::Arc<dyn ProgramTerminalProbe>>,
    ) -> Result<(TabTerminal, TabTerminalEvents), StartTabTerminalError> {
        let options = ProgramTerminalOptions {
            engine: engine_options(layout),
            defaults: terminal_defaults(config),
            probe,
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

/// What a window's launch starts before the window opens.
pub(crate) struct DesktopStart {
    pub(crate) role: WindowRole,
    pub(crate) port: ConfiguredServerPort,
    /// The profile the session window selects; the other roles keep their own sessions.
    pub(crate) profile: Option<String>,
    /// Mimux's configuration file.
    pub(crate) configuration: PathBuf,
    /// The content scale the window is expected to open at, which the font is measured at.
    pub(crate) scale: ContentScale,
    /// The custom shaders translating ahead of the configuration's load.
    pub(crate) shaders: ShaderPrefetch,
}

/// A role's started controller, when it had read the sessions it shows, its terminal
/// configuration loading, and the Appearance panel's editor.
struct RoleStart {
    controller: Controller,
    sessions_read: Instant,
    terminal: TerminalLoad,
    appearance: AppearanceEditor,
    appearance_task: Option<Box<DesktopTask>>,
}

/// A terminal configuration to load once the appearance choices it reads are written.
struct TerminalLoadPlan {
    source: ConfigSource,
    scale: ContentScale,
    shaders: ShaderPrefetch,
}

impl TerminalLoadPlan {
    /// Loads the configuration on the blocking pool, taking the translations of the shaders
    /// translated ahead.
    fn spawn(self) -> TerminalLoad {
        tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let prefetched = self.shaders.wait();
            let load = self.source.load_reusing(
                self.scale,
                &EarlierLoads::from_translations(prefetched.translated),
            );
            TimedTerminalLoad {
                load,
                started,
                finished: Instant::now(),
                prefetch: prefetched.duration,
            }
        })
    }
}

/// Starts the session window's desktop, whose start writes the appearance choices the terminals
/// load, then their load.
async fn start_main(options: DesktopOptions, load: TerminalLoadPlan) -> anyhow::Result<RoleStart> {
    let mut task = DesktopTask::start(options)
        .await
        .context("starting the desktop")?;
    let sessions_read = Instant::now();
    let editor = task.appearance_editor();
    Ok(RoleStart {
        controller: Controller::Desktop(Box::new(task)),
        sessions_read,
        terminal: load.spawn(),
        appearance: editor,
        appearance_task: None,
    })
}

/// Starts the quake's sessions beside its appearance editor, whose start writes the appearance
/// choices the terminals load, then their load.
async fn start_quake(options: DesktopOptions, load: TerminalLoadPlan) -> anyhow::Result<RoleStart> {
    let client = connect_controller(&options).await?;
    let quake = QuakeOptions {
        access: options.access.clone(),
        client: client.clone(),
        port: options.port,
        configuration: options.configuration.clone(),
    };
    let sessions = async {
        let task = QuakeTask::start(quake)
            .await
            .context("starting the quake window's sessions")?;
        anyhow::Ok((task, Instant::now()))
    };
    let ((quake, sessions_read), appearance) =
        tokio::try_join!(sessions, start_appearance_editor(options, client, load))?;
    Ok(appearance.into_role_start(Controller::Quake(Box::new(quake)), sessions_read))
}

/// Starts the Ask window's conversations, whose home lies beside the selected database, beside
/// its appearance editor, whose start writes the appearance choices the terminals load, then
/// their load.
async fn start_ask(options: DesktopOptions, load: TerminalLoadPlan) -> anyhow::Result<RoleStart> {
    let client = connect_controller(&options).await?;
    let ask = AskOptions {
        access: options.access.clone(),
        client: client.clone(),
        port: options.port,
        configuration: options.configuration.clone(),
        home: local_server::ask_home_path().context("locating the Ask home")?,
    };
    let ask = async {
        let task = AskTask::start(ask)
            .await
            .context("starting the Ask window's conversations")?;
        anyhow::Ok((task, Instant::now()))
    };
    let ((ask, sessions_read), appearance) =
        tokio::try_join!(ask, start_appearance_editor(options, client, load))?;
    Ok(appearance.into_role_start(Controller::Ask(Box::new(ask)), sessions_read))
}

/// The appearance editor of a window without the session window's desktop, with the terminal
/// configuration loading after the editor's start wrote the choices it reads.
struct StartedAppearanceEditor {
    task: DesktopTask,
    editor: AppearanceEditor,
    terminal: TerminalLoad,
}

impl StartedAppearanceEditor {
    fn into_role_start(self, controller: Controller, sessions_read: Instant) -> RoleStart {
        RoleStart {
            controller,
            sessions_read,
            terminal: self.terminal,
            appearance: self.editor,
            appearance_task: Some(Box::new(self.task)),
        }
    }
}

/// Connects the client a quake or Ask window's task and its appearance editor share.
async fn connect_controller(options: &DesktopOptions) -> anyhow::Result<RpcDesktopClient> {
    RpcDesktopClient::connect(options.access.clone())
        .await
        .with_context(|| format!("connecting to the Mimux server on port {}", options.port))
}

async fn start_appearance_editor(
    options: DesktopOptions,
    client: RpcDesktopClient,
    load: TerminalLoadPlan,
) -> anyhow::Result<StartedAppearanceEditor> {
    let mut task = DesktopTask::start_appearance(options, client)
        .await
        .context("starting the appearance editor")?;
    let editor = task.appearance_editor();
    Ok(StartedAppearanceEditor {
        task,
        editor,
        terminal: load.spawn(),
    })
}

/// Connects the client the window's terminals and file reads share.
async fn connect_terminals(
    access: &ServerAccess,
    port: ConfiguredServerPort,
) -> anyhow::Result<MimuxClient> {
    tokio::time::timeout(CONNECT_DURATION_MAX, access.connect())
        .await
        .with_context(|| {
            format!(
                "the Mimux server on port {port} did not accept a connection within {} seconds",
                CONNECT_DURATION_MAX.as_secs()
            )
        })?
        .context("connecting the terminal client")
}

/// Runs a window's controller until its window closes, then stops its appearance editor; the
/// window follows the controller's result alone, since the editor logs its own failure.
async fn run_beside_appearance(
    controller: impl Future<Output = anyhow::Result<()>>,
    stop: tokio_util::sync::CancellationToken,
    appearance: Option<tokio::task::JoinHandle<()>>,
) -> anyhow::Result<()> {
    let result = controller.await;
    stop.cancel();
    if let Some(appearance) = appearance
        && let Err(error) = appearance.await
    {
        tracing::warn!(%error, "the appearance editor ended abnormally");
    }
    result
}

/// Answers the window's Appearance panel until `stop`, logging why it stopped early, which leaves
/// the panel's requests failing while the window's sessions carry on.
async fn run_appearance(
    task: DesktopTask,
    stop: tokio_util::sync::CancellationToken,
    tab_title_modes: tokio::sync::watch::Receiver<TerminalTabTitleMode>,
) {
    if let Err(error) = task.run_appearance(stop, tab_title_modes).await {
        tracing::warn!(
            error = format!("{error:#}"),
            "the appearance editor stopped"
        );
    }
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
