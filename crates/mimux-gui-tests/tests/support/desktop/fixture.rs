//! The fixture's server, profiles, and projects, and the desktop, quake, or Ask task it starts
//! beside a window.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use mimux_client::MimuxClient;
use mimux_gui::{
    ask::{AskOptions, AskTask},
    desktop::{DesktopOptions, DesktopTask, appearance::AppearanceEditor},
    port_directory,
    quake::{QuakeOptions, QuakeTask},
    server_access::ServerAccess,
    tab_terminal::HiddenRemoteStream,
    window_shell::{
        TerminalLauncher, WindowSessions, WindowShell,
        settings_program::{ProgramSearch, SettingsProgram},
    },
};
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    connections::ConfiguredServerPort, ghostty::InheritedAppearance,
};
use mimux_terminal_engine::EngineOptions;
use mimux_wire::pb;
use tokio::{sync::mpsc, task::JoinHandle};
use tracing::instrument::WithSubscriber as _;

use super::{POLL_INTERVAL, Window, keys, session_tmux, shows};
use crate::support::{Server, WAIT_MAX, defaults, layout};

const COMMAND_CAPACITY: usize = 16;

/// The appearance of a Ghostty configuration that sets none of it.
pub fn unconfigured_ghostty() -> InheritedAppearance {
    InheritedAppearance {
        font: None,
        font_size_points: 12,
        theme: None,
        padding_points: 2,
        opacity_percent: 100,
        shaders: Vec::new(),
        animate: mimux_models::ghostty::config::CustomShaderAnimation::Focused,
        shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
    }
}

pub struct Fixture {
    pub window: Window,
    /// The desktop, quake, or Ask task.
    pub desktop: JoinHandle<anyhow::Result<()>>,
    /// The desktop's appearance editor; the quake and the Ask task have none.
    pub appearance: Option<AppearanceEditor>,
    pub server: Server,
    pub access: ServerAccess,
    pub client: MimuxClient,
    pub work: i64,
    pub phone: i64,
    pub executables: tempfile::TempDir,
    pub configuration: tempfile::TempDir,
    /// Holds each project's directory, named after its main session.
    pub projects: tempfile::TempDir,
}

/// The task that decides which sessions the fixture's window shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Controller {
    /// The desktop task on `Work`, following its saved tabs.
    Desktop,
    /// The quake task, keeping its own sessions apart from every profile.
    Quake,
    /// The Ask task, keeping its conversations in the configuration's `ask-home`.
    Ask,
}

impl Fixture {
    /// Saves the profiles' tabs, then starts the desktop on `Work` beside a window that has not
    /// answered it yet.
    pub async fn start() -> Self {
        Self::start_with(|_| {}, "").await
    }

    /// As [`Self::start`], with `executables` changed by `stub` and `config` as the server's
    /// configuration.
    pub async fn start_with(stub: impl FnOnce(&Path), config: &str) -> Self {
        Self::start_controller(Controller::Desktop, stub, config, "").await
    }

    /// Saves the profiles' tabs, then starts the quake beside a window that keeps its own
    /// sessions, with `config` as the server's configuration.
    pub async fn start_quake(config: &str) -> Self {
        Self::start_controller(Controller::Quake, |_| {}, config, "").await
    }

    /// Starts the quake as [`Self::start_quake`] does, after `stub` changes the stub executables.
    pub async fn start_quake_with(stub: impl FnOnce(&Path), config: &str) -> Self {
        Self::start_controller(Controller::Quake, stub, config, "").await
    }

    /// Starts the quake as [`Self::start_quake`] does, reading `window_config` as its own
    /// configuration file.
    pub async fn start_quake_configured(window_config: &str) -> Self {
        Self::start_controller(Controller::Quake, |_| {}, "", window_config).await
    }

    /// Saves the profiles' tabs, then starts the Ask task beside a window that keeps its own
    /// sessions, after `stub` changes the stub executables.
    pub async fn start_ask_with(stub: impl FnOnce(&Path), config: &str) -> Self {
        Self::start_controller(Controller::Ask, stub, config, "").await
    }

    /// Starts `controller` with `config` as the server's configuration file and `window_config`
    /// as the window's, which the server does not read.
    async fn start_controller(
        controller: Controller,
        stub: impl FnOnce(&Path),
        config: &str,
        window_config: &str,
    ) -> Self {
        let executables = tempfile::tempdir().unwrap();
        session_tmux(executables.path());
        stub(executables.path());
        let server = Server::start(executables.path(), config);
        let access = server.access();
        let client = server.client().await;
        let work = create_profile(&client, "Work").await;
        let phone = create_profile(&client, "Phone").await;
        let projects = tempfile::tempdir().unwrap();
        for (id, session, profile) in [
            ("BET", "beta", work),
            ("ALP", "alpha", work),
            ("GAM", "gamma", phone),
        ] {
            let profile = Some(profile);
            create_project(&client, projects.path(), id, session, session, profile).await;
        }
        client
            .profiles()
            .add_profile_projects(pb::AddProfileProjectsRequest {
                profile_id: phone,
                project_ids: vec!["BET".to_owned()],
            })
            .await
            .unwrap();
        for (profile, session) in [(work, "alpha"), (work, "beta"), (phone, "gamma")] {
            client
                .profile_terminal_tabs()
                .open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
                    profile_id: profile,
                    session_name: session.to_owned(),
                    host: None,
                    insert_after: None,
                })
                .await
                .unwrap();
        }

        // The quake lists the active profile's projects first.
        client
            .profiles()
            .set_active_profile(pb::SetActiveProfileRequest { profile_id: work })
            .await
            .unwrap();
        let configuration = tempfile::tempdir().unwrap();
        std::fs::write(configuration.path().join("config.toml"), window_config).unwrap();
        let (window, desktop, appearance) = open_window(
            controller,
            &server,
            &access,
            configuration.path(),
            executables.path(),
        )
        .await;
        Self {
            window,
            desktop,
            appearance,
            server,
            access,
            client,
            work,
            phone,
            executables,
            configuration,
            projects,
        }
    }

    /// Closes the window as the toolkit does, waits for its task to stop, and opens a new window
    /// and task beside the same server and configuration, as a relaunch does.
    pub async fn relaunch(&mut self, controller: Controller) {
        self.window.shell.teardown();
        let stopped = self.window.during(&mut self.desktop).await;
        stopped.unwrap().unwrap();
        let (window, desktop, appearance) = open_window(
            controller,
            &self.server,
            &self.access,
            self.configuration.path(),
            self.executables.path(),
        )
        .await;
        self.window = window;
        self.desktop = desktop;
        self.appearance = appearance;
    }

    /// Waits for the quake's scratch session `quake` to attach.
    pub async fn quake_attached(&mut self) {
        self.window
            .until("attached its scratch session", |shell| {
                shows(shell, "quake", "ATTACHED quake")
            })
            .await;
    }

    /// The folder where the windows of the fixture's server port keep their files.
    pub fn port_directory(&self) -> PathBuf {
        port_directory::path(
            &self.configuration.path().join("config.toml"),
            ConfiguredServerPort::try_new(self.server.port()).unwrap(),
        )
    }

    /// Waits for `Work`'s saved tabs to replace the startup picker and attach.
    pub async fn restored(&mut self) {
        self.window
            .until("restored Work's saved tabs", |shell| {
                keys(shell) == ["1:beta", "1:alpha"]
                    && ["beta", "alpha"]
                        .iter()
                        .all(|session| shows(shell, session, &format!("ATTACHED {session}")))
            })
            .await;
    }

    /// The sessions the server saves as `profile`'s tabs, in order.
    pub async fn saved_tabs(&mut self, profile: i64) -> Vec<String> {
        self.window
            .during(saved_tabs(&self.access, &self.client, profile))
            .await
    }

    /// Waits until the server saves `expected` as `profile`'s tabs.
    pub async fn wait_for_saved_tabs(&mut self, profile: i64, expected: &[&str]) {
        let saved = tokio::time::timeout(WAIT_MAX, async {
            while self.saved_tabs(profile).await != expected {
                tokio::time::sleep(POLL_INTERVAL).await;
            }
        })
        .await;
        assert!(
            saved.is_ok(),
            "the server never saved {expected:?} as tabs: {:?}",
            self.saved_tabs(profile).await
        );
    }

    /// The project IDs the server keeps in `profile`, in order.
    pub async fn profile_projects(&mut self, profile: i64) -> Vec<String> {
        let mut profiles = self.client.profiles();
        let response = self
            .window
            .during(profiles.get_profile(pb::GetProfileRequest {
                profile_id: profile,
            }))
            .await
            .unwrap()
            .into_inner();
        response
            .profile
            .unwrap()
            .projects
            .into_iter()
            .map(|project| project.project_id)
            .collect()
    }

    /// Replaces the window's own configuration file, which the next launch reads.
    pub fn configure_window(&self, window_config: &str) {
        std::fs::write(self.configuration.path().join("config.toml"), window_config).unwrap();
    }

    /// Adds a project named `name` to no profile, whose sessions are named after `session` and
    /// start in a folder of that name.
    pub async fn add_project(&mut self, id: &str, name: &str, session: &str) {
        let (client, projects) = (self.client.clone(), self.projects.path().to_owned());
        self.window
            .during(create_project(&client, &projects, id, name, session, None))
            .await;
    }

    pub async fn pause_project(&mut self, id: &str) {
        let mut projects = self.client.projects();
        self.window
            .during(projects.pause_project(pb::PauseProjectRequest {
                project_id: id.to_owned(),
            }))
            .await
            .unwrap();
    }

    /// The folder of the project whose sessions are named after `session`.
    pub fn project_directory(&self, session: &str) -> PathBuf {
        self.projects.path().join(session)
    }

    pub fn tmux_calls(&self) -> String {
        std::fs::read_to_string(self.executables.path().join("calls")).unwrap()
    }

    /// Makes [`refusable_listing`]'s stub fail to list sessions, or with `refused` false list them.
    pub fn refuse_listing(&self, refused: bool) {
        let path = self.executables.path().join("refuse-listing");
        if refused {
            std::fs::write(path, "").unwrap();
        } else {
            std::fs::remove_file(path).unwrap();
        }
    }

    /// Makes the pane [`shell_panes`] lists for `session` run `vim` rather than wait at its shell.
    pub fn set_busy(&self, session: &str) {
        std::fs::write(self.executables.path().join("busy"), format!("{session}\n")).unwrap();
    }

    /// Adds `session` to the sessions the stub runs, or with `running` false ends it there.
    pub fn set_running(&self, session: &str, running: bool) {
        let path = self.executables.path().join("sessions");
        let mut sessions: Vec<String> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .filter(|line| *line != session)
            .map(str::to_owned)
            .collect();
        if running {
            sessions.push(session.to_owned());
        }
        std::fs::write(&path, sessions.join("\n") + "\n").unwrap();
    }

    /// The Ask task's home, the conversations' working directory.
    pub fn ask_home(&self) -> PathBuf {
        ask_home(self.configuration.path())
    }

    /// What the quake's latest launch wrote to its log.
    pub fn quake_log(&self) -> String {
        std::fs::read_to_string(quake_log(self.configuration.path())).unwrap()
    }
}

/// A visible window shell that has not answered its task yet, the task, which keeps its
/// settings beside `configuration`, and a desktop's appearance editor. A desktop's Settings tab
/// runs the `mimux` in `executables`.
async fn open_window(
    controller: Controller,
    server: &Server,
    access: &ServerAccess,
    configuration: &Path,
    executables: &Path,
) -> (
    Window,
    JoinHandle<anyhow::Result<()>>,
    Option<AppearanceEditor>,
) {
    let port = ConfiguredServerPort::try_new(server.port()).unwrap();
    let home = ask_home(configuration);
    let configuration = configuration.join("config.toml");
    let (events, events_receiver) = mpsc::unbounded_channel();
    let (shell, notices) = WindowShell::new(
        TerminalLauncher {
            runtime: tokio::runtime::Handle::current(),
            // As each window role's connector does.
            connector: server
                .connector()
                .await
                .with_hidden_remote_stream(match controller {
                    Controller::Quake => HiddenRemoteStream::StaysAttached,
                    Controller::Desktop | Controller::Ask => HiddenRemoteStream::DetachesAfterGrace,
                }),
            engine: EngineOptions {
                layout: layout(80, 24),
                scrollback_bytes_max: 1024 * 1024,
            },
            defaults: defaults(),
            settings: (controller == Controller::Desktop).then(|| {
                SettingsProgram::new(
                    port,
                    configuration.clone(),
                    ProgramSearch::new(Some(&executables.join("mimux-gui")), None),
                )
            }),
        },
        events,
        match controller {
            Controller::Desktop => WindowSessions::ProfileTabs,
            Controller::Quake => WindowSessions::Own,
            Controller::Ask => WindowSessions::Conversations,
        },
    );
    let (commands, commands_receiver) = mpsc::channel(COMMAND_CAPACITY);
    let mut window = Window {
        shell,
        commands: commands_receiver,
        notices,
    };
    let (task, appearance) = match controller {
        Controller::Desktop => {
            let mut desktop = DesktopTask::start(DesktopOptions {
                access: access.clone(),
                port,
                profile: Some("Work".to_owned()),
                configuration,
                inherited: unconfigured_ghostty,
            })
            .await
            .unwrap();
            let appearance = desktop.appearance_editor();
            (
                tokio::spawn(desktop.run(commands, events_receiver)),
                Some(appearance),
            )
        }
        Controller::Quake => {
            let log = quake_log(configuration.parent().unwrap());
            let quake = QuakeTask::start(QuakeOptions {
                access: access.clone(),
                port,
                configuration,
            })
            .await
            .unwrap();
            // As `mimux-gui quake` does, the quake starts before its warnings reach its log.
            let log = tracing_subscriber::fmt()
                .with_writer(Mutex::new(std::fs::File::create(log).unwrap()))
                .with_max_level(tracing::Level::WARN)
                .finish();
            // As the quake window does, its restored tabs open before the window shows.
            window.shell.open_launch_tabs(quake.launch_tabs());
            let run = quake.run(commands, events_receiver).with_subscriber(log);
            (tokio::spawn(run), None)
        }
        Controller::Ask => {
            let ask = AskTask::start(AskOptions {
                access: access.clone(),
                port,
                configuration,
                home,
            })
            .await
            .unwrap();
            (tokio::spawn(ask.run(commands, events_receiver)), None)
        }
    };
    // Each task's commands wait for the first step, which follows the window showing.
    window.shell.set_window_visible(true);
    (window, task, appearance)
}

/// The Ask task's home beside the configuration in `directory`.
fn ask_home(directory: &Path) -> PathBuf {
    directory.join("ask-home")
}

/// The quake's log beside the configuration in `directory`, which each launch starts anew.
fn quake_log(directory: &Path) -> PathBuf {
    directory.join("quake.log")
}

async fn create_profile(client: &MimuxClient, name: &str) -> i64 {
    client
        .profiles()
        .create_profile(pb::CreateProfileRequest {
            profile_name: name.to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id
}

async fn create_project(
    client: &MimuxClient,
    projects: &Path,
    id: &str,
    name: &str,
    session: &str,
    profile: Option<i64>,
) {
    let directory = projects.join(session);
    std::fs::create_dir(&directory).unwrap();
    let project = NewProject::new(
        ProjectId::try_new(id.to_owned()).unwrap(),
        ProjectName::try_new(name.to_owned()).unwrap(),
        ProjectPath::try_new(directory).unwrap(),
        ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
    );
    client
        .projects()
        .create_project(pb::CreateProjectRequest {
            project: Some((&project).into()),
            profile_id: profile,
        })
        .await
        .unwrap();
}

async fn saved_tabs(access: &ServerAccess, client: &MimuxClient, profile: i64) -> Vec<String> {
    let connection = access.open_stream_connection(client).await.unwrap();
    let mut stream = connection
        .open(pb::stream_open::Request::ProfileTabs(
            pb::WatchProfileTerminalTabsRequest {
                profile_id: profile,
            },
        ))
        .await
        .unwrap();
    let message = stream
        .message::<pb::WatchProfileTerminalTabsResponse>()
        .await
        .unwrap()
        .unwrap();
    message
        .tabs
        .unwrap()
        .tabs
        .into_iter()
        .map(|tab| tab.session_name)
        .collect()
}
