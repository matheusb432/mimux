use std::{
    fs,
    num::{NonZeroU16, NonZeroU32},
    os::unix::fs::PermissionsExt as _,
    path::Path,
    time::{Duration, Instant},
};

use mimux_application::ghostty::ports::{NativeSessionTab, NativeTabProject};
use mimux_client::MimuxClient;
use mimux_models::{
    ProjectIcon, ProjectId, ProjectName, SessionName,
    agents::{
        AgentActivity, AgentConversationId, AgentHarness, AgentStatus, AgentStatuses,
        AgentThreadKey,
    },
    connections::{ConfiguredServerPort, ConnectionOrigin},
    ghostty::config::GhosttyConfig,
    project::terminal_tab_title::ProjectTerminalTabTitle,
    terminal_activity::TerminalPaneId,
    terminal_catalog::TerminalCatalogSession,
};
use mimux_terminal_engine::{CellPixelSize, GridSize, Padding};
use mimux_wire::terminal::TerminalRejection;

use super::{
    settings_program::{ProgramSearch, SettingsProgram},
    *,
};
use crate::terminal_cells::terminal_defaults;

/// Nothing answers here, so session tabs keep reattaching without a server.
const NO_SERVER: &str = "http://127.0.0.1:9";
const WAIT_MAX: Duration = Duration::from_secs(10);
/// A picker that stays open until its terminal hangs up.
const PICKER_STAYS: &str = "exec sleep 600";

/// A visible headless window whose Settings tab finds the invented `mimux` in `directory`.
struct Window {
    shell: WindowShell,
    events: mpsc::UnboundedReceiver<ShellEvent>,
    notices: TerminalNotices,
    directory: tempfile::TempDir,
    runtime: tokio::runtime::Runtime,
}

/// `mimux` records its arguments, `MIMUX_CONFIG`, and `TERM` in `call` and appends its process
/// id to `pids`, then runs `script`; `None` installs no `mimux`.
fn window(script: Option<&str>, sessions: WindowSessions) -> Window {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    if let Some(script) = script {
        install_mimux(directory.path(), script);
    }
    let connector = {
        let _context = runtime.enter();
        TerminalStreamConnector::new(
            MimuxClient::connect_lazy(NO_SERVER.to_owned()).unwrap(),
            ConnectionOrigin::parse(NO_SERVER).unwrap(),
        )
    };
    let settings = (sessions == WindowSessions::ProfileTabs).then(|| {
        SettingsProgram::new(
            ConfiguredServerPort::try_new(7681).unwrap(),
            directory.path().join("config.toml"),
            ProgramSearch::new(Some(&directory.path().join("mimux-gui")), None),
        )
    });
    let launcher = TerminalLauncher {
        runtime: runtime.handle().clone(),
        connector,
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
    };
    let (events_sender, events) = mpsc::unbounded_channel();
    let (mut shell, notices) = WindowShell::new(launcher, events_sender, sessions);
    shell.set_window_visible(true);
    Window {
        shell,
        events,
        notices,
        directory,
        runtime,
    }
}

fn install_mimux(directory: &Path, script: &str) {
    let path = directory.join("mimux");
    fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             directory=\"$(dirname \"$0\")\"\n\
             printf '%s\\n' \"$@\" \"$MIMUX_CONFIG\" \"$TERM\" >\"$directory/call.partial\"\n\
             mv \"$directory/call.partial\" \"$directory/call\"\n\
             echo $$ >>\"$directory/pids\"\n\
             {script}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Window {
    /// Answers `request` as the desktop's renderer port asks it.
    fn render<T>(&mut self, request: impl FnOnce(Reply<T>) -> RenderRequest) -> T {
        let (reply, answer) = oneshot::channel();
        self.shell.handle(ShellCommand::Render(request(reply)));
        answer.blocking_recv().unwrap().unwrap()
    }

    /// The keys of the tabs the desktop sees.
    fn desktop_keys(&mut self) -> Vec<String> {
        self.render(RenderRequest::Tabs)
            .into_iter()
            .map(|tab| tab.key)
            .collect()
    }

    /// Applies a desktop batch closing `close`, creating `create`, and ordering `order`.
    fn update(&mut self, close: &[NativeTabId], create: &[&str], order: &[&str]) {
        let update = NativeTabUpdate {
            close: close.iter().map(|id| id.get()).collect(),
            create: create
                .iter()
                .map(|name| NativeSessionTab {
                    key: format!("1:{name}"),
                    session: HostSession::local(SessionName::try_new((*name).to_owned()).unwrap()),
                    title: (*name).to_owned(),
                    project: None,
                })
                .collect(),
            order: order.iter().map(|name| format!("1:{name}")).collect(),
        };
        self.render(|reply| RenderRequest::UpdateTabs(update, reply));
    }

    /// The tab row's labels, the selected one marked `*` and stopped ones `!`.
    fn row(&self) -> Vec<String> {
        self.shell
            .tab_row()
            .into_iter()
            .map(|entry| {
                format!(
                    "{}{}{}",
                    if entry.selected { "*" } else { "" },
                    entry.label.primary,
                    if entry.stopped { "!" } else { "" }
                )
            })
            .collect()
    }

    fn session(&self, name: &str) -> NativeTabId {
        self.shell
            .tabs()
            .sessions()
            .iter()
            .find(|tab| tab.session().name().as_ref() == name)
            .unwrap()
            .id()
    }

    fn settings(&self) -> NativeTabId {
        self.shell.tabs().settings().unwrap()
    }

    /// Applies terminal notices until a terminal finished.
    fn until_finished(&mut self) {
        loop {
            let notices = &mut self.notices;
            let notice = self
                .runtime
                .block_on(async { tokio::time::timeout(WAIT_MAX, notices.next()).await })
                .unwrap()
                .unwrap();
            let finished = matches!(notice, TerminalNotice::Finished(..));
            self.shell.terminal_notice(notice);
            if finished {
                return;
            }
        }
    }

    /// Waits for `mimux` to write `name` and returns its lines.
    fn recorded(&self, name: &str) -> Vec<String> {
        let path = self.directory.path().join(name);
        let deadline = Instant::now() + WAIT_MAX;
        while !path.exists() {
            assert!(Instant::now() < deadline, "mimux never wrote {name}");
            std::thread::sleep(Duration::from_millis(10));
        }
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn closes_reported(&mut self) -> usize {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter(|event| matches!(event, ShellEvent::Closed { .. }))
            .count()
    }
}

fn process_exists(pid: &str) -> bool {
    Path::new("/proc").join(pid).exists()
}

#[test]
fn the_settings_tab_runs_the_picker_after_the_session_tabs_and_out_of_the_desktops_sight() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
    assert!(window.shell.open_settings());
    assert_eq!(window.row(), ["alpha", "beta", "*Settings"]);
    let config = window.directory.path().join("config.toml");
    assert_eq!(
        window.recorded("call"),
        [
            "--port",
            "7681",
            "ghostty",
            "settings",
            "--section",
            "appearance",
            config.to_str().unwrap(),
            "xterm-256color",
        ]
    );
    assert_eq!(window.desktop_keys(), ["1:alpha", "1:beta"]);
    let settings = window.settings();
    assert_eq!(window.shell.tabs().find(settings.get()), None);

    window.shell.select(window.session("alpha"));
    assert!(window.shell.open_settings());
    assert_eq!(window.settings(), settings);
    assert_eq!(window.row(), ["alpha", "beta", "*Settings"]);
    window.update(&[], &["gamma"], &["gamma", "beta", "alpha"]);
    assert_eq!(window.row(), ["gamma", "beta", "alpha", "*Settings"]);
    assert_eq!(window.recorded("pids").len(), 1);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn the_desktops_pickers_and_batches_leave_the_settings_tab_alone() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    assert!(window.shell.open_settings());
    assert_eq!(window.row(), ["*Settings"]);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.desktop_keys(), [""]);

    window.update(&[], &["alpha"], &["alpha"]);
    let startup_picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(startup_picker.get(), reply));
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    assert_eq!(window.desktop_keys(), ["1:alpha"]);

    window.shell.request_picker();
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);

    // The last session tab leaves; the desktop keeps a picker in its place.
    window.render(RenderRequest::CreatePickerTab);
    let alpha = window.session("alpha");
    window.update(&[alpha], &[], &[]);
    assert_eq!(window.desktop_keys(), ["settings"]);
    assert!(window.shell.palette_shown());
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["*Settings"]);
    assert_eq!(window.desktop_keys(), ["settings"]);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn closing_the_settings_tab_hangs_its_picker_up_without_telling_the_desktop() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_settings());
    let pid = window.recorded("pids").remove(0);
    window.shell.close_by_user(window.settings());
    assert_eq!(window.row(), ["*alpha"]);
    assert!(!window.shell.retired());
    window.until_finished();
    assert!(window.shell.retired());
    assert!(!process_exists(&pid));
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn the_settings_tab_closes_once_its_picker_quits() {
    let mut window = window(Some("exit 0"), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_settings());
    window.until_finished();
    assert_eq!(window.row(), ["*alpha"]);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn a_failing_picker_stays_stopped_with_its_output_and_reopens() {
    let mut window = window(
        Some("printf 'invented failure'\nexit 3"),
        WindowSessions::ProfileTabs,
    );
    assert!(window.shell.open_settings());
    window.until_finished();
    let settings = window.settings();
    assert_eq!(window.row(), ["*Settings!"]);
    assert_eq!(
        window.shell.stop(settings),
        Some(&TabStop::SettingsFailed(
            "the settings picker exited with status 3".to_owned()
        ))
    );
    let shows_output = window
        .shell
        .terminal(settings)
        .unwrap()
        .frame()
        .with_frame(|frame| {
            frame
                .rows()
                .iter()
                .any(|row| row.text().contains("invented failure"))
        });
    assert!(shows_output);

    window.shell.reopen(settings);
    assert_ne!(window.settings(), settings);
    window.until_finished();
    assert_eq!(window.recorded("pids").len(), 2);
}

#[test]
fn a_missing_mimux_leaves_the_settings_tab_stopped_until_it_is_installed() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    assert!(window.shell.open_settings());
    let settings = window.settings();
    assert_eq!(window.row(), ["*Settings!"]);
    assert_eq!(
        window.shell.stop(settings),
        Some(&TabStop::SettingsFailed(
            "no `mimux` executable is beside mimux-gui or on PATH".to_owned()
        ))
    );

    install_mimux(window.directory.path(), PICKER_STAYS);
    window.shell.reopen(settings);
    assert_eq!(window.row(), ["*Settings"]);
    assert_eq!(window.recorded("pids").len(), 1);
}

#[test]
fn a_window_keeping_its_own_sessions_offers_the_appearance_panel_but_no_settings_tab() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::Own);
    assert!(!window.shell.open_settings());
    assert_eq!(window.row(), Vec::<String>::new());
    assert!(!window.directory.path().join("call").exists());
    assert_eq!(
        window.shell.palette_context().settings,
        SettingsOffer::Unavailable
    );
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Closed
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Open
    );
}

#[test]
fn the_palettes_settings_row_opens_the_settings_tab_and_then_switches_to_it() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(
        window.shell.palette_context().settings,
        SettingsOffer::Closed
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::OpenSettings));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(window.shell.palette_context().settings, SettingsOffer::Open);
}

#[test]
fn the_palettes_appearance_row_shows_the_panel_beside_agents_and_hides_itself() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_side_panel(SidePanel::Agents));
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert!(window.shell.shows_side_panel(SidePanel::Agents));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["*alpha"]);
    assert!(window.shell.open_side_panel(SidePanel::Appearance));
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Open
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Closed
    );
}

#[test]
fn a_window_keeping_its_own_sessions_offers_only_the_appearance_panel() {
    let mut window = window(None, WindowSessions::Own);
    assert!(!window.shell.toggle_side_panel(SidePanel::Agents));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert!(window.shell.toggle_side_panel(SidePanel::Appearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert!(!window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    window.shell.close_side_panel(SidePanel::Appearance);
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
}

#[test]
fn a_closing_window_opens_no_panel() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.shell.teardown();
    assert!(!window.shell.toggle_side_panel(SidePanel::Appearance));
    assert!(!window.shell.open_side_panel(SidePanel::Agents));
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(window.shell.side_panel(SidePanelSide::Start), None);
}

#[test]
fn only_a_session_end_rejection_or_failure_stops_a_tab() {
    let missing = TerminalRejection::SessionNotFound {
        session_name: SessionName::try_new("alpha".to_owned()).unwrap(),
    };
    assert_eq!(TabStop::from_end(&TabTerminalEnd::Closed), None);
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::SessionEnded),
        Some(TabStop::SessionEnded)
    );
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::Rejected(missing)),
        Some(TabStop::SessionMissing)
    );
    assert_eq!(
        TabStop::from_end(&TabTerminalEnd::Rejected(TerminalRejection::OpenFailed)),
        Some(TabStop::AttachFailed)
    );
}

#[test]
fn an_agents_session_shows_its_attached_tab_and_reattaches_a_stopped_one() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let beta = window.session("beta");
    window.shell.select(beta);
    let session = |name: &str| HostSession::local(SessionName::try_new(name.to_owned()).unwrap());
    let agent_requests = |window: &mut Window| -> Vec<agents::AgentRequestKind> {
        std::iter::from_fn(|| window.events.try_recv().ok())
            .filter_map(|event| match event {
                ShellEvent::Agent(request) => Some(request.kind),
                _ => None,
            })
            .collect()
    };
    agent_requests(&mut window);

    window.shell.open_agent_session(session("alpha"));
    assert_eq!(window.row(), ["*alpha", "beta"]);
    assert_eq!(agent_requests(&mut window), []);

    window
        .shell
        .terminal_notice(TerminalNotice::Finished(beta, TabTerminalEnd::SessionEnded));
    assert_eq!(window.row(), ["*alpha", "beta!"]);
    window.shell.open_agent_session(session("beta"));
    assert_eq!(
        agent_requests(&mut window),
        [agents::AgentRequestKind::Open(session("beta"))]
    );
}

#[test]
fn open_tabs_follow_their_project_appearance_in_the_latest_catalog() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    let atlas = HostSession::local(SessionName::try_new("atlas".to_owned()).unwrap());
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![NativeSessionTab {
            key: "1:atlas".to_owned(),
            session: atlas.clone(),
            title: "atlas".to_owned(),
            project: Some(NativeTabProject {
                id: ProjectId::try_new("ATL".to_owned()).unwrap(),
                name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
                appearance: ProjectAppearance::default(),
            }),
        }],
        order: vec!["1:atlas".to_owned()],
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    assert_eq!(window.row(), ["atlas"]);

    let rocket = ProjectAppearance::default()
        .with_icon(ProjectIcon::try_new("rocket".to_owned()).unwrap())
        .with_terminal_tab_title(ProjectTerminalTabTitle::IconProjectName);
    let mut catalog = TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![TerminalCatalogSession {
            project: ProjectId::try_new("ATL".to_owned()).unwrap(),
            project_name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
            session: atlas,
            appearance: rocket.clone(),
            live: true,
            in_profile: true,
            host_offer: false,
        }],
        remote_hosts: Vec::new(),
    };
    window.shell.handle(ShellCommand::Catalog(catalog.clone()));

    assert_eq!(window.row(), ["Atlas"]);
    let project = window.shell.tab_row()[0].project.clone().unwrap();
    assert_eq!(project.appearance, rocket);

    let flame =
        ProjectAppearance::default().with_icon(ProjectIcon::try_new("flame".to_owned()).unwrap());
    let quill = HostSession::local(SessionName::try_new("quill".to_owned()).unwrap());
    catalog.sessions.push(TerminalCatalogSession {
        project: ProjectId::try_new("QUI".to_owned()).unwrap(),
        project_name: ProjectName::try_new("Quill".to_owned()).unwrap(),
        session: quill,
        appearance: flame.clone(),
        live: true,
        in_profile: false,
        host_offer: false,
    });
    window.shell.handle(ShellCommand::Catalog(catalog));
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(vec![
            working_agent("atlas"),
            working_agent("quill"),
            working_agent("lumen"),
        ])
        .unwrap(),
        remote_hosts: Vec::new(),
    }));
    let panel = window.shell.agents_panel(
        AgentTime::from_unix_micros(0),
        &mimux_wire::usage_display::UsageDisplayChoices::default(),
    );
    let appearance = |session: &str| {
        panel
            .rows()
            .find(|row| row.session.key() == session)
            .map(|row| row.project.clone())
    };
    assert_eq!(
        appearance("atlas"),
        Some(project.appearance),
        "an agent takes its tab's project"
    );
    assert_eq!(
        appearance("quill"),
        Some(flame),
        "an agent without a tab takes the catalog's project"
    );
    assert_eq!(appearance("lumen"), Some(ProjectAppearance::default()));
}

fn working_agent(session: &str) -> AgentStatus {
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(format!("conversation-{session}")).unwrap(),
        },
        session: SessionName::try_new(session.to_owned()).unwrap(),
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
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
    }
}

#[test]
fn a_finished_upload_pastes_nothing_into_a_terminal_that_is_not_attached() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    let project = NativeTabProject {
        id: ProjectId::try_new("ATL".to_owned()).unwrap(),
        name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
        appearance: ProjectAppearance::default(),
    };
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![NativeSessionTab {
            key: "1:atlas".to_owned(),
            session: HostSession::local(SessionName::try_new("atlas".to_owned()).unwrap()),
            title: "atlas".to_owned(),
            project: Some(project),
        }],
        order: vec!["1:atlas".to_owned()],
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    let atlas = window.session("atlas");
    window.shell.select(atlas);

    // Nothing answers, so the terminal keeps reattaching and would drop a paste.
    assert!(
        window
            .shell
            .drop_files(vec![PathBuf::from("/tmp/notes.md")])
    );
    let id = std::iter::from_fn(|| window.events.try_recv().ok())
        .find_map(|event| match event {
            ShellEvent::Upload(UploadRequest::Send(batch)) => Some(batch.id),
            _ => None,
        })
        .unwrap();
    window.shell.take_effects();
    let stored = "/srv/atlas/.mimux/uploaded/notes.md";
    window
        .shell
        .handle(ShellCommand::Upload(UploadReply::Finished {
            id,
            outcomes: vec![uploads::FileOutcome::Stored(stored.to_owned())],
        }));

    let status = window.shell.upload_status().unwrap();
    assert_eq!(
        status.text,
        "Uploaded 1 file; atlas is reconnecting, so its path was not pasted"
    );
    assert_eq!(status.state, uploads::UploadStatusState::Failed);
    assert_eq!(
        status.detail.as_deref(),
        Some(format!("Stored at:\n{stored}").as_str())
    );
    assert!(
        !window
            .shell
            .take_effects()
            .contains(&WindowEffect::FocusTerminal)
    );
}

#[test]
fn enter_reopens_the_shown_stopped_tab_unless_the_palette_or_lost_server_panel_covers_its_card() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let alpha = window.session("alpha");
    window.shell.select(alpha);
    window.shell.terminal_notice(TerminalNotice::Finished(
        alpha,
        TabTerminalEnd::SessionEnded,
    ));
    let press = |shell: &mut WindowShell| {
        let action = shell.press_enter(EnterPress {
            modified: false,
            terminal_focused: true,
        });
        shell.release_enter();
        action
    };
    let reopen = EnterOutcome::Perform(alpha, StatusCardAction::Reopen);
    assert_eq!(press(&mut window.shell), reopen);

    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(press(&mut window.shell), EnterOutcome::Pass);
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert_eq!(press(&mut window.shell), reopen);

    window.shell.set_server_reach(ServerReach::Lost {
        cause: "invented outage".to_owned(),
        retry_at: Instant::now(),
    });
    assert_eq!(press(&mut window.shell), EnterOutcome::Pass);
    window.shell.set_server_reach(ServerReach::Reached);
    assert_eq!(press(&mut window.shell), reopen);

    // Beta's terminal keeps reattaching without a server, so its card never offers Reopen.
    window.shell.select(window.session("beta"));
    assert!(!matches!(
        press(&mut window.shell),
        EnterOutcome::Perform(_, StatusCardAction::Reopen)
    ));
}
