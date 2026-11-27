//! Values and a headless window shell the crate's unit tests build their cases from.

use std::num::{NonZeroU16, NonZeroU32};

use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabProject, NativeTabUpdate};
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession, ProjectAppearance, ProjectId, ProjectName, RemoteHost, SessionName,
    TerminalTabTitleMode,
    agents::{
        AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentStatus,
        AgentThreadKey, AgentTime,
    },
    connections::ConnectionOrigin,
    ghostty::{
        Appearance, InheritedAppearance,
        config::{CustomShaderAnimation, GhosttyConfig, ShaderFrameRate},
    },
    terminal_activity::TerminalPaneId,
};
use mimux_terminal_engine::{CellPixelSize, EngineOptions, GridSize, Padding, SurfaceLayout};
use mimux_wire::ghostty::{Catalog, State};
use tokio::sync::{mpsc, oneshot};

use crate::{
    tab_terminal::TerminalStreamConnector,
    terminal_cells::terminal_defaults,
    window_capabilities::WindowCapabilities,
    window_shell::{
        RenderRequest, Reply, ShellCommand, ShellEvent, TerminalLauncher, TerminalNotices,
        WindowShell, local_shell::LocalShellProgram, settings_program::SettingsProgram,
    },
};

/// Nothing answers here, so a headless window's session tabs keep reattaching without a server.
const NO_SERVER: &str = "http://127.0.0.1:9";

pub fn session_name(name: &str) -> SessionName {
    SessionName::try_new(name.to_owned()).unwrap()
}

pub fn host(name: &str) -> RemoteHost {
    RemoteHost::try_new(name.to_owned()).unwrap()
}

pub fn local(name: &str) -> HostSession {
    HostSession::local(session_name(name))
}

pub fn remote(host_name: &str, name: &str) -> HostSession {
    HostSession::remote(host(host_name), session_name(name))
}

pub fn project_id(id: &str) -> ProjectId {
    ProjectId::try_new(id.to_owned()).unwrap()
}

/// The tab of the local `session`, keyed as the desktop keys profile tabs, in the project `id`
/// when one is named.
pub fn session_tab(session: &str, project: Option<&str>) -> NativeSessionTab {
    NativeSessionTab {
        key: format!("1:{session}"),
        session: local(session),
        title: session.to_owned(),
        project: project.map(|id| NativeTabProject {
            id: project_id(id),
            name: ProjectName::try_new(id.to_owned()).unwrap(),
            appearance: ProjectAppearance::default(),
        }),
    }
}

/// A Claude Code agent at work in `session`'s first pane, in the conversation
/// `conversation-<session>`, last changed at the epoch; a case sets the fields it is about.
pub fn agent_status(session: &str) -> AgentStatus {
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("conversation-{session}")).unwrap(),
        },
        session: session_name(session),
        pane: TerminalPaneId::new(1),
        activity: AgentActivity::Working,
        activity_revision: AgentActivityRevision::new(1),
        step: None,
        turn_started_at: None,
        activity_changed_at: AgentTime::from_unix_micros(0),
        context: None,
        tasks: Vec::new(),
        running_tool: None,
        answering: false,
        live_subagents: 0,
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}

/// The appearance of a Ghostty configuration that sets none of it.
pub fn unconfigured_ghostty() -> InheritedAppearance {
    InheritedAppearance {
        font: None,
        font_size_points: 12,
        theme: None,
        padding_points: 2,
        opacity_percent: 100,
        shaders: Vec::new(),
        animate: CustomShaderAnimation::Focused,
        shader_fps: ShaderFrameRate::default(),
    }
}

/// A connected desktop's state on profile 1, with nothing in its catalog, showing `message`.
pub fn desktop_state(message: &str) -> State {
    State {
        schema_version: 1,
        profile: 1,
        catalog: Catalog {
            profiles: Vec::new(),
            sessions: Vec::new(),
        },
        tabs: Vec::new(),
        stopped: Vec::new(),
        connected: true,
        message: message.to_owned(),
        appearance: Appearance::default(),
        inherited: unconfigured_ghostty(),
        previewing: false,
        preview_owner: None,
        tab_title_mode: TerminalTabTitleMode::default(),
        remote_tabs: Vec::new(),
        remote_stopped: Vec::new(),
        offline_hosts: Vec::new(),
    }
}

/// A visible window shell without a toolkit or a server, what it tells its task, what its
/// terminals report, and the runtime they run on.
pub struct HeadlessWindow {
    pub shell: WindowShell,
    pub events: mpsc::UnboundedReceiver<ShellEvent>,
    pub notices: TerminalNotices,
    pub runtime: tokio::runtime::Runtime,
}

impl HeadlessWindow {
    /// A window without a Settings tab.
    pub fn new(sessions: WindowCapabilities) -> Self {
        Self::with_settings(sessions, None)
    }

    /// A window whose Settings tab runs `settings`, when given.
    pub fn with_settings(sessions: WindowCapabilities, settings: Option<SettingsProgram>) -> Self {
        Self::with_programs(sessions, settings, None)
    }

    /// A window whose Settings tab runs `settings` and whose local shell tabs run `local_shell`,
    /// when given.
    pub fn with_programs(
        sessions: WindowCapabilities,
        settings: Option<SettingsProgram>,
        local_shell: Option<LocalShellProgram>,
    ) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let connector = {
            let _context = runtime.enter();
            TerminalStreamConnector::new(
                MimuxClient::connect_lazy(NO_SERVER.to_owned()).unwrap(),
                ConnectionOrigin::parse(NO_SERVER).unwrap(),
            )
        };
        let launcher = TerminalLauncher {
            runtime: runtime.handle().clone(),
            connector: Some(connector),
            engine: EngineOptions {
                layout: SurfaceLayout {
                    grid: GridSize::new(NonZeroU16::new(80).unwrap(), NonZeroU16::new(24).unwrap()),
                    cell: CellPixelSize::new(
                        NonZeroU32::new(10).unwrap(),
                        NonZeroU32::new(20).unwrap(),
                    ),
                    padding: Padding::default(),
                },
                scrollback_bytes_max: 0,
            },
            defaults: terminal_defaults(&GhosttyConfig::default()),
            settings,
            local_shell,
        };
        let (events_sender, events) = mpsc::unbounded_channel();
        let (mut shell, notices) = WindowShell::new(launcher, events_sender, sessions);
        shell.set_window_visible(true);
        Self {
            shell,
            events,
            notices,
            runtime,
        }
    }

    /// Opens `tabs` in their order in place of the startup picker, as a task restoring them does.
    pub fn restore(&mut self, tabs: Vec<NativeSessionTab>) {
        let order = tabs.iter().map(|tab| tab.key.clone()).collect();
        let picker = self.shell.tabs().picker();
        self.render(|reply| {
            RenderRequest::UpdateTabs(
                NativeTabUpdate {
                    close: Vec::new(),
                    create: tabs,
                    order,
                },
                reply,
            )
        });
        if let Some(picker) = picker {
            self.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
        }
    }

    /// Asks the shell what a task's renderer port asks it, as `request` builds the request.
    fn render(&mut self, request: impl FnOnce(Reply<()>) -> RenderRequest) {
        let (reply, answer) = oneshot::channel();
        self.shell.handle(ShellCommand::Render(request(reply)));
        answer.blocking_recv().unwrap().unwrap();
    }

    /// The events the shell sent its task since the last call.
    pub fn sent(&mut self) -> Vec<ShellEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }
}
