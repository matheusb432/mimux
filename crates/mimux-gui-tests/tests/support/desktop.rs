//! A desktop, quake, or Ask task and a headless window shell against a real server whose
//! multiplexer is a stub executable, answering the task as the GTK window does.
//!
//! The profile `Work` holds the projects `BET` and `ALP`, and `Phone` holds `GAM` and `BET`; each
//! project saves a tab of its main session, which the stub lists as running.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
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
        RenderRequest, ShellCommand, TerminalLauncher, TerminalNotices, WindowSessions,
        WindowShell,
        agents::{self, AgentsPanelView},
        settings_program::{ProgramSearch, SettingsProgram},
        tabs::{NativeTabId, SessionTab},
    },
};
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    connections::ConfiguredServerPort, ghostty::InheritedAppearance,
};
use mimux_terminal_engine::EngineOptions;
use mimux_wire::{pb, terminal::TerminalData, usage_display::UsageDisplayChoices};
use tokio::{sync::mpsc, task::JoinHandle};
use tracing::instrument::WithSubscriber as _;

use super::{ATTACHED_PROGRAM, Server, WAIT_MAX, layout, screen, write_executable};

/// How often a wait rechecks terminal output, which reaches the window without a command.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// How long the desktop and the terminals stay silent before the window counts as quiet.
const QUIET_DURATION: Duration = Duration::from_millis(500);
/// How long [`Window::until_nudged`] answers between nudges.
const NUDGE_INTERVAL: Duration = Duration::from_millis(200);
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

/// Puts a tmux in front of [`session_tmux`]'s stub that answers `arms`, arms of a bash `case`
/// over the command line that may read the stubs' folder as `$directory`, and passes every other
/// command on to the stub.
pub fn overlay_tmux(directory: &Path, arms: &str) {
    std::fs::rename(directory.join("tmux"), directory.join("tmux-sessions")).unwrap();
    write_executable(
        directory,
        "tmux",
        &format!(
            r#"#!/bin/bash
directory="$(dirname "$0")"
case "$*" in
{arms}
  *) exec "$directory/tmux-sessions" "$@" ;;
esac
"#
        ),
    );
}

/// Answers this machine's pane scans with what the bash command `listing` prints, through
/// [`overlay_tmux`].
pub fn panes_listing(directory: &Path, listing: &str) {
    overlay_tmux(
        directory,
        &format!("  '-N -u list-panes -a -F '*)\n    {listing} ;;"),
    );
}

/// Fails to list this machine's sessions while [`Fixture::refuse_listing`] holds, through
/// [`overlay_tmux`].
pub fn refusable_listing(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  'list-sessions '*)
    if [ -e "$directory/refuse-listing" ]; then exit 2; fi
    exec "$directory/tmux-sessions" "$@" ;;"#,
    );
}

/// Lists one pane per running session, `alpha`'s running Claude Code and the others `zsh`, and
/// records typed keys in `calls`.
pub fn agent_panes(directory: &Path) {
    overlay_tmux(
        directory,
        r#"  '-N -u list-panes -a -F '*)
    pane=4
    while read -r name; do
      pane=$((pane + 1))
      command=zsh
      [ "$name" = alpha ] && command=claude
      printf '%%%s\t%s\t1\t%s\t\n' "$pane" "$name" "$command"
    done < "$directory/sessions" ;;
  'send-keys '*) printf '%s\n' "$*" >> "$directory/calls" ;;"#,
    );
}

/// Lists one pane per running session, each waiting at bash with a prompt on its screen, and
/// records typed keys in `calls`. A session [`Fixture::set_busy`] names runs `vim` instead.
pub fn shell_panes(directory: &Path) {
    panes_typing_with(directory, r#"printf '%s\n' "$*" >> "$directory/calls""#);
}

/// As [`shell_panes`], but refuses typed keys as tmux 3.7 does while its latest client is
/// read-only.
pub fn untypeable_panes(directory: &Path) {
    panes_typing_with(directory, "echo 'client is read-only' >&2; exit 1");
}

/// The stub of [`shell_panes`], whose `send-keys` runs `typing`.
fn panes_typing_with(directory: &Path, typing: &str) {
    overlay_tmux(
        directory,
        &format!(
            r#"  '-N -u list-panes -a -F #{{pane_id}}'*'#{{pane_current_path}}')
    pane=0
    while read -r name; do
      pane=$((pane + 1))
      program=bash
      if grep -qxF -- "$name" "$directory/busy" 2>/dev/null; then program=vim; fi
      printf '%%%s\t%s\t0\t0\t1\t%s\t%s\t/bin/bash\t\t/\n' "$pane" "$name" "$$" "$program"
    done < "$directory/sessions" ;;
  '-u capture-pane -p -J -t '*) printf '$ \n' ;;
  'send-keys '*) {typing} ;;"#
        ),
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
        let result = tokio::time::timeout(WAIT_MAX, self.answer_until(&reached)).await;
        assert!(
            result.is_ok(),
            "the window never {what}: {:#?}\n{:#?}",
            self.shell.tab_row(),
            self.shell.palette_view()
        );
    }

    /// Answers the desktop and the terminals until `reached` holds, running `nudge` first and again
    /// whenever it has not held for [`NUDGE_INTERVAL`], for an outcome a nudge can miss while
    /// something it cannot observe is not ready yet.
    pub async fn until_nudged(
        &mut self,
        what: &str,
        reached: impl Fn(&WindowShell) -> bool,
        mut nudge: impl FnMut(),
    ) {
        let result = tokio::time::timeout(WAIT_MAX, async {
            while !reached(&self.shell) {
                nudge();
                let _ = tokio::time::timeout(NUDGE_INTERVAL, self.answer_until(&reached)).await;
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "the window never {what}: {:#?}",
            self.shell.tab_row()
        );
    }

    /// Answers the desktop and the terminals until `reached` holds, however long that takes.
    async fn answer_until(&mut self, reached: &impl Fn(&WindowShell) -> bool) {
        while !reached(&self.shell) {
            self.step().await;
        }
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

    /// Answers the desktop and the terminals until neither said anything for a while.
    pub async fn quiet(&mut self) {
        let result = tokio::time::timeout(WAIT_MAX, async {
            loop {
                tokio::select! {
                    Some(command) = self.commands.recv() => self.shell.handle(command),
                    Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
                    () = tokio::time::sleep(QUIET_DURATION) => return,
                }
            }
        })
        .await;
        assert!(result.is_ok(), "the window never quieted");
    }

    /// Answers the desktop and the terminals until the desktop asks the window to render, and
    /// returns that request unanswered, so the desktop waits on it.
    pub async fn hold_render(&mut self) -> RenderRequest {
        let held = tokio::time::timeout(WAIT_MAX, async {
            loop {
                tokio::select! {
                    Some(command) = self.commands.recv() => match command {
                        ShellCommand::Render(request) => return request,
                        command => self.shell.handle(command),
                    },
                    Some(notice) = self.notices.next() => self.shell.terminal_notice(notice),
                }
            }
        })
        .await;
        assert!(held.is_ok(), "the desktop never asked the window to render");
        held.unwrap()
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

/// The sessions of the window's tab row in order.
pub fn row(shell: &WindowShell) -> Vec<String> {
    shell
        .tabs()
        .sessions()
        .iter()
        .map(|tab| tab.session().name().to_string())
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

/// The Agents panel as the window draws it now, with the default usage choices.
pub fn agents_panel(shell: &WindowShell) -> AgentsPanelView {
    shell.agents_panel(
        agents::current_agent_time(),
        &UsageDisplayChoices::default(),
    )
}

pub fn type_into(shell: &WindowShell, session: &str, text: &str) {
    shell
        .terminal(tab(shell, session).unwrap())
        .unwrap()
        .send_input(TerminalData::try_new(text.as_bytes().to_vec()).unwrap())
        .unwrap();
}
