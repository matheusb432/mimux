//! A desktop or quake task and a headless window shell against a real server whose multiplexer is
//! a stub executable, answering the task as the GTK window does.
//!
//! The profile `Work` holds the projects `BET` and `ALP`, and `Phone` holds `GAM` and `BET`; each
//! project saves a tab of its main session, which the stub lists as running.

use std::{path::Path, time::Duration};

use mimux_client::MimuxClient;
use mimux_gui::{
    desktop::{DesktopOptions, DesktopTask, appearance::AppearanceEditor},
    quake::{QuakeOptions, QuakeTask},
    server_access::ServerAccess,
    window_shell::{
        ShellCommand, TerminalLauncher, TerminalNotices, WindowSessions, WindowShell,
        settings_program::{ProgramSearch, SettingsProgram},
        tabs::{NativeTabId, SessionTab},
    },
};
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    connections::ConfiguredServerPort, ghostty::InheritedAppearance,
};
use mimux_terminal_engine::EngineOptions;
use mimux_wire::{pb, terminal::TerminalData};
use tokio::{sync::mpsc, task::JoinHandle};

use super::{ATTACHED_PROGRAM, Server, WAIT_MAX, layout, screen, write_executable};

/// How often a wait rechecks terminal output, which reaches the window without a command.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);
const COMMAND_CAPACITY: usize = 16;

/// The appearance of a Ghostty configuration that sets none of it.
pub fn unconfigured_ghostty() -> InheritedAppearance {
    InheritedAppearance {
        font: None,
        font_size_points: 12,
        theme: None,
        padding_pixels: 2,
        opacity_percent: 100,
        shader_names: Vec::new(),
        animate: true,
        shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
    }
}

/// Runs the sessions named in `sessions` beside itself, initially `alpha`, `beta`, and `gamma`;
/// creating and killing a session edit that list. Attaching runs [`ATTACHED_PROGRAM`], which
/// reports `ATTACHED <session>`. Records every invocation in `calls`, and `systemd-run` runs the
/// command it scopes directly.
pub fn session_tmux(directory: &Path) {
    std::fs::write(directory.join("sessions"), "alpha\nbeta\ngamma\n").unwrap();
    write_executable(
        directory,
        "tmux",
        &format!(
            r#"#!/bin/bash
directory="$(dirname "$0")"
printf '%s\n' "$*" >> "$directory/calls"
running() {{
  grep -qxF -- "$1" "$directory/sessions"
}}
case "$*" in
  'list-sessions -F #{{session_name}}:#{{session_attached}}') sed 's/$/:0/' "$directory/sessions" ;;
  'has-session -t ='*) running "${{3#=}}" ;;
  'refresh-client '*) exit 0 ;;
  'new-session -d -s '*) printf '%s\n' "$4" >> "$directory/sessions" ;;
  'kill-session -t ='*)
    running "${{3#=}}" || exit 1
    grep -vxF -- "${{3#=}}" "$directory/sessions" > "$directory/sessions.next"
    mv "$directory/sessions.next" "$directory/sessions" ;;
  '-N -T sync set-option -w -t ='*)
    for argument in "$@"; do target="$argument"; done
    running "${{target#=}}" || exit 1
    ATTACHED="ATTACHED ${{target#=}}"
    {ATTACHED_PROGRAM} ;;
  *) exit 64 ;;
esac
"#
        ),
    );
    write_executable(
        directory,
        "systemd-run",
        r#"#!/bin/bash
while [[ $# -gt 0 && $1 != -- ]]; do shift; done
shift
exec "$@"
"#,
    );
}

/// A window shell answering the desktop, as the GTK main thread would.
pub struct Window {
    pub shell: WindowShell,
    commands: mpsc::Receiver<ShellCommand>,
    notices: TerminalNotices,
}

impl Window {
    /// Answers the desktop and the terminals until `reached` holds.
    pub async fn until(&mut self, what: &str, reached: impl Fn(&WindowShell) -> bool) {
        let result = tokio::time::timeout(WAIT_MAX, async {
            while !reached(&self.shell) {
                self.step().await;
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "the window never {what}: {:#?}\n{:#?}",
            self.shell.tab_row(),
            self.shell.palette_view()
        );
    }

    /// Answers the desktop and the terminals while `work` runs.
    pub async fn during<T>(&mut self, work: impl Future<Output = T>) -> T {
        let result = tokio::time::timeout(WAIT_MAX, async {
            tokio::pin!(work);
            loop {
                tokio::select! {
                    output = &mut work => return output,
                    () = self.step() => {}
                }
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "the work did not finish while the window ran"
        );
        result.unwrap()
    }

    async fn step(&mut self) {
        tokio::select! {
            Some(command) = self.commands.recv() => self.shell.handle(command),
            Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
            () = tokio::time::sleep(POLL_INTERVAL) => {}
        }
    }
}

pub struct Fixture {
    pub window: Window,
    /// The desktop or quake task.
    pub desktop: JoinHandle<anyhow::Result<()>>,
    /// The desktop's appearance editor; the quake has none.
    pub appearance: Option<AppearanceEditor>,
    pub server: Server,
    pub access: ServerAccess,
    pub client: MimuxClient,
    pub work: i64,
    pub phone: i64,
    pub executables: tempfile::TempDir,
    pub configuration: tempfile::TempDir,
    _projects: tempfile::TempDir,
}

/// The task that decides which sessions the fixture's window shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Controller {
    /// The desktop task on `Work`, following its saved tabs.
    Desktop,
    /// The quake task, keeping its own sessions apart from every profile.
    Quake,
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
        Self::start_controller(Controller::Desktop, stub, config).await
    }

    /// Saves the profiles' tabs, then starts the quake beside a window that keeps its own
    /// sessions, with `config` as the server's configuration.
    pub async fn start_quake(config: &str) -> Self {
        Self::start_controller(Controller::Quake, |_| {}, config).await
    }

    async fn start_controller(
        controller: Controller,
        stub: impl FnOnce(&Path),
        config: &str,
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
        for (id, session, profile) in [("BET", "beta", work), ("ALP", "alpha", work)] {
            create_project(&client, projects.path(), id, session, profile).await;
        }
        create_project(&client, projects.path(), "GAM", "gamma", phone).await;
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
            _projects: projects,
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

    pub fn tmux_calls(&self) -> String {
        std::fs::read_to_string(self.executables.path().join("calls")).unwrap()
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
    let configuration = configuration.join("config.toml");
    let (events, events_receiver) = mpsc::unbounded_channel();
    let (shell, notices) = WindowShell::new(
        TerminalLauncher {
            runtime: tokio::runtime::Handle::current(),
            connector: server.connector().await,
            engine: EngineOptions {
                layout: layout(80, 24),
                scrollback_bytes_max: 1024 * 1024,
            },
            defaults: super::defaults(),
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
        },
    );
    let (commands, commands_receiver) = mpsc::channel(COMMAND_CAPACITY);
    let mut window = Window {
        shell,
        commands: commands_receiver,
        notices,
    };
    window.shell.set_window_visible(true);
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
            let quake = QuakeTask::start(QuakeOptions {
                access: access.clone(),
                port,
                configuration,
            })
            .await
            .unwrap();
            (tokio::spawn(quake.run(commands, events_receiver)), None)
        }
    };
    (window, task, appearance)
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
    session: &str,
    profile: i64,
) {
    let directory = projects.join(session);
    std::fs::create_dir(&directory).unwrap();
    let project = NewProject::new(
        ProjectId::try_new(id.to_owned()).unwrap(),
        ProjectName::try_new(session.to_owned()).unwrap(),
        ProjectPath::try_new(directory).unwrap(),
        ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
    );
    client
        .projects()
        .create_project(pb::CreateProjectRequest {
            project: Some((&project).into()),
            profile_id: Some(profile),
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

/// The window's tab keys in order, the picker's included.
pub fn keys(shell: &WindowShell) -> Vec<String> {
    shell
        .tabs()
        .inventory()
        .into_iter()
        .map(|tab| tab.key)
        .collect()
}

pub fn tab(shell: &WindowShell, session: &str) -> Option<NativeTabId> {
    shell
        .tabs()
        .sessions()
        .iter()
        .find(|tab| tab.session().name().as_ref() == session)
        .map(SessionTab::id)
}

pub fn shows(shell: &WindowShell, session: &str, text: &str) -> bool {
    tab(shell, session)
        .and_then(|id| shell.terminal(id))
        .is_some_and(|terminal| screen(terminal).contains(text))
}

pub fn selected(shell: &WindowShell) -> Option<NativeTabId> {
    shell
        .tab_row()
        .into_iter()
        .find(|entry| entry.selected)
        .map(|entry| entry.id)
}

pub fn type_into(shell: &WindowShell, session: &str, text: &str) {
    shell
        .terminal(tab(shell, session).unwrap())
        .unwrap()
        .send_input(TerminalData::try_new(text.as_bytes().to_vec()).unwrap())
        .unwrap();
}
