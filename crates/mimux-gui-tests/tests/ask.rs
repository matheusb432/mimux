#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the Ask task and a window shell that keeps its conversations against a real server, as
//! the Ask window's toggle summons them; see [`Fixture`] for the profiles, projects, and sessions.

use std::path::Path;

use mimux_gui::{
    ask::{
        ASK_STARTING_ACTIVITY,
        home::{ASK_HOME_PERSONA, ASK_HOME_SETTINGS},
    },
    summon_context::SummonTab,
    tab_terminal::AttachmentState,
    window_shell::WindowShell,
};
use mimux_models::{
    HostSession, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, SessionName,
    agents::{
        AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentSessionStartSource,
        AgentTaskIds, AgentThreadKey,
    },
    ask::{AskConversation, AskLaunchCommand, AskSettings},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::session_environment::AgentReportPanes, ask::AskContextPointer, pb};
use support::{
    desktop::{
        ASK_ALPHA_PANE, Controller, Fixture, ask_agent_panes, keys, refusable_listing, shell_panes,
        shows, tab, untypeable_panes,
    },
    wait_for_attachment, wait_for_screen, wait_until_screen, within,
};

use crate::support;

async fn start() -> Fixture {
    start_with(shell_panes).await
}

async fn start_with(stub: fn(&Path)) -> Fixture {
    let mut fixture = Box::pin(Fixture::start_ask_with(stub, "")).await;
    fixture
        .window
        .until("closed its startup picker", |shell| keys(shell).is_empty())
        .await;
    fixture
}

fn viewed(session: &str, project: Option<&str>) -> SummonTab {
    SummonTab {
        session: HostSession::local(SessionName::try_new(session.to_owned()).unwrap()),
        project: project.map(|project| ProjectId::try_new(project.to_owned()).unwrap()),
    }
}

/// The session and title of the window's conversation tab, while it shows one.
fn conversation(shell: &WindowShell) -> Option<(String, String)> {
    let tabs = shell.tabs();
    let tab = tabs.session(tabs.shown_in_row()?)?;
    Some((tab.session().name().to_string(), tab.title().to_owned()))
}

/// Waits until the window shows the conversation in `session`, titled `label` and attached.
async fn wait_for_conversation(fixture: &mut Fixture, session: &str, label: &str) {
    let expected = Some((session.to_owned(), label.to_owned()));
    fixture
        .window
        .until(&format!("showed {label} in {session}"), |shell| {
            keys(shell).len() == 1
                && conversation(shell) == expected
                && shows(shell, session, &format!("ATTACHED {session}"))
        })
        .await;
}

fn pointer_path(fixture: &Fixture, base: &str) -> std::path::PathBuf {
    fixture.port_directory().join(format!("ask/{base}.json"))
}

fn pointer(fixture: &Fixture, base: &str) -> AskContextPointer {
    serde_json::from_slice(&std::fs::read(pointer_path(fixture, base)).unwrap()).unwrap()
}

fn new_sessions(fixture: &Fixture) -> usize {
    fixture.tmux_calls().matches("new-session -d").count()
}

/// Counts the stub's calls that contain `call`, read from the file at `calls`.
fn count_calls(calls: &Path, call: &str) -> usize {
    std::fs::read_to_string(calls)
        .unwrap_or_default()
        .matches(call)
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_summon_starts_its_conversation_in_the_ask_home_and_later_summons_reuse_it() {
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    let home = fixture.ask_home();
    let calls = fixture.tmux_calls();
    assert!(
        calls.contains(&format!(
            "new-session -d -s ask-alpha -c {}",
            home.display()
        )),
        "{calls}"
    );
    let alpha = AskConversation::Project {
        id: ProjectId::try_new("ALP".to_owned()).unwrap(),
        mux_session_name: ProjectMuxSessionName::try_new("alpha".to_owned()).unwrap(),
        name: ProjectName::try_new("alpha".to_owned()).unwrap(),
        path: ProjectPath::try_new(fixture.projects.path().join("alpha")).unwrap(),
    };
    let line = AskLaunchCommand::try_new(
        &alpha,
        &AskSettings::default(),
        &pointer_path(&fixture, "ask-alpha"),
    )
    .unwrap();
    assert!(
        calls.contains(&format!("-l -- {}", line.as_str())),
        "{calls}"
    );
    let summoned = pointer(&fixture, "ask-alpha");
    assert_eq!(
        summoned.project.map(|project| project.id.to_string()),
        Some("ALP".to_owned())
    );
    assert_eq!(
        summoned.viewed_session.map(|session| session.to_string()),
        Some("alpha".to_owned())
    );

    // Another tab of the project points the same conversation at itself.
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha-2", Some("ALP"))));
    let path = pointer_path(&fixture, "ask-alpha");
    support::wait_for_file(&path, r#""viewed_session":"alpha-2""#).await;
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    // A relaunch keeps the conversations whose sessions run.
    fixture.relaunch(Controller::Ask).await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    assert_eq!(new_sessions(&fixture), 1, "{}", fixture.tmux_calls());
}

/// Reports, as Claude Code's `SessionStart` hook would, an agent starting in `ask-alpha`'s pane.
async fn report_ask_alpha_agent_started(fixture: &Fixture) {
    let request = AgentReport {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("ask-1".to_owned()).unwrap(),
        },
        pane: AgentReportPanes::tmux(
            fixture.server.tmux_socket(),
            TerminalPaneId::new(ASK_ALPHA_PANE),
        ),
        observed_at: mimux_gui::window_shell::agents::current_agent_time(),
        tasks: AgentTaskIds::default(),
        claude_home: None,
        working_directory: None,
        event: AgentEvent::SessionStarted(AgentSessionStartSource::Other),
    };
    let mut agents = fixture.client.agents();
    within(
        "the agent's report",
        agents.report_agent_event(pb::ReportAgentEventRequest::from(&request)),
    )
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_conversation_says_it_is_starting_until_its_agent_reports() {
    let starting = |shell: &WindowShell| shell.status().activity == ASK_STARTING_ACTIVITY;
    let mut fixture = start_with(ask_agent_panes).await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    fixture
        .window
        .until("said the conversation is starting", starting)
        .await;

    report_ask_alpha_agent_started(&fixture).await;
    fixture
        .window
        .until("stopped saying the conversation is starting", |shell| {
            shell.status().activity.is_empty()
        })
        .await;

    // Summoning the running conversation starts nothing to wait on.
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha-2", Some("ALP"))));
    let path = pointer_path(&fixture, "ask-alpha");
    support::wait_for_file(&path, r#""viewed_session":"alpha-2""#).await;
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    assert!(!starting(&fixture.window.shell));
    assert_eq!(new_sessions(&fixture), 1, "{}", fixture.tmux_calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summon_away_from_every_project_shows_the_plain_conversation() {
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;
    let calls = fixture.tmux_calls();
    assert!(
        calls.contains(&format!(
            "new-session -d -s ask -c {}",
            fixture.ask_home().display()
        )),
        "{calls}"
    );
    let typed = calls
        .lines()
        .find(|line| line.contains("--name ask"))
        .unwrap();
    assert!(!typed.contains("--add-dir"), "{typed}");
    let summoned = pointer(&fixture, "ask");
    assert_eq!(summoned.project, None);
    assert_eq!(
        summoned.viewed_session.map(|session| session.to_string()),
        Some("notes".to_owned())
    );
    assert!(
        fixture.tmux_calls().matches("kill-session").count() == 0,
        "switching conversations keeps the other running"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_conversation_is_forgotten_and_the_next_summon_starts_a_fresh_one() {
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    fixture.set_running("ask-alpha", false);
    support::desktop::type_into(&fixture.window.shell, "ask-alpha", "exit\n");
    fixture
        .window
        .until("closed the ended conversation", |shell| {
            keys(shell).is_empty()
        })
        .await;
    let saved = fixture.port_directory().join("ask.json");
    assert!(
        !std::fs::read_to_string(&saved)
            .unwrap()
            .contains("ask-alpha"),
        "the ended conversation was forgotten"
    );

    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    assert_eq!(new_sessions(&fixture), 2, "{}", fixture.tmux_calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_whose_launcher_is_not_installed_says_so_until_the_next_summon() {
    let mut fixture = start().await;
    let configuration = fixture.configuration.path().join("config.toml");
    let launcher = "claude-not-installed";
    std::fs::write(&configuration, format!("[ask]\nlauncher = '{launcher}'\n")).unwrap();
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    fixture.set_running("ask-alpha", false);
    support::desktop::type_into(&fixture.window.shell, "ask-alpha", "exit\n");
    // The window hides once its last tab leaves, unless it already says why.
    fixture
        .window
        .until("closed the ended conversation", |shell| {
            let message = &shell.status().message;
            assert!(!keys(shell).is_empty() || message.starts_with("Ask needs Claude Code."));
            keys(shell).is_empty() && message.contains(launcher)
        })
        .await;

    std::fs::write(&configuration, "[ask]\nlauncher = 'sh'\n").unwrap();
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    fixture
        .window
        .until("stopped asking for Claude Code", |shell| {
            shell.status().message.is_empty()
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_conversation_start_restores_the_ask_home() {
    let mut fixture = start().await;
    let home = fixture.ask_home();
    let persona = home.join("CLAUDE.md");
    let settings = home.join(".claude/settings.json");
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    assert_eq!(std::fs::read_to_string(&persona).unwrap(), ASK_HOME_PERSONA);
    std::fs::write(&settings, "{}").unwrap();

    fixture.relaunch(Controller::Ask).await;
    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;
    assert_eq!(
        std::fs::read_to_string(&settings).unwrap(),
        ASK_HOME_SETTINGS
    );

    std::fs::remove_dir_all(&home).unwrap();
    fixture.set_running("ask", false);
    fixture.window.shell.summon(Some(viewed("notes", None)));
    let calls = fixture.executables.path().join("calls");
    fixture
        .window
        .until("started the plain conversation again", |_| {
            count_calls(&calls, "new-session -d") == 3
        })
        .await;
    assert_eq!(std::fs::read_to_string(&persona).unwrap(), ASK_HOME_PERSONA);
    assert_eq!(
        std::fs::read_to_string(&settings).unwrap(),
        ASK_HOME_SETTINGS
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_starts_with_the_overrides_beside_the_configuration() {
    let mut fixture = start().await;
    let overrides = fixture.ask_overrides();
    std::fs::create_dir_all(&overrides).unwrap();
    let persona = "# Made-up persona\n";
    std::fs::write(overrides.join("CLAUDE.md"), persona).unwrap();
    std::fs::write(
        overrides.join("settings.json"),
        r#"{ "effortLevel": "low" }"#,
    )
    .unwrap();

    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;

    let home = fixture.ask_home();
    assert_eq!(
        std::fs::read_to_string(home.join("CLAUDE.md")).unwrap(),
        persona
    );
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.join(".claude/settings.json")).unwrap())
            .unwrap();
    let built_in: serde_json::Value = serde_json::from_str(ASK_HOME_SETTINGS).unwrap();
    assert_eq!(settings["effortLevel"], "low");
    assert_eq!(settings["hooks"], built_in["hooks"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_settings_override_is_named_and_starts_no_conversation_until_corrected() {
    let mut fixture = start().await;
    let overrides = fixture.ask_overrides();
    std::fs::create_dir_all(&overrides).unwrap();
    let settings_override = overrides.join("settings.json");
    std::fs::write(&settings_override, r#"{ "effortLevel": "#).unwrap();
    let named = settings_override.display().to_string();
    let override_named = |shell: &WindowShell| shell.status().message.contains(&named);

    fixture.window.shell.summon(Some(viewed("notes", None)));
    fixture
        .window
        .until("named the invalid settings override", override_named)
        .await;
    fixture.window.quiet().await;
    assert!(
        override_named(&fixture.window.shell),
        "{:?}",
        fixture.window.shell.status()
    );
    assert_eq!(new_sessions(&fixture), 0, "{}", fixture.tmux_calls());

    std::fs::write(&settings_override, r#"{ "effortLevel": "low" }"#).unwrap();
    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;
    fixture
        .window
        .until("stopped naming the override", |shell| {
            shell.status().message.is_empty()
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_that_ended_just_before_a_summon_starts_afresh_in_a_new_tab() {
    let mut fixture = start().await;
    let alpha = || Some(viewed("alpha", Some("ALP")));
    fixture.window.shell.summon(alpha());
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    let ended = tab(&fixture.window.shell, "ask-alpha").unwrap();

    // Claude Code exited and its session ended, but its terminal has not reported the end yet.
    fixture.set_running("ask-alpha", false);
    fixture.window.shell.summon(alpha());
    fixture
        .window
        .until("showed the new conversation in a new tab", |shell| {
            tab(shell, "ask-alpha").is_some_and(|id| id != ended && shell.stop(id).is_none())
                && keys(shell).len() == 1
                && shows(shell, "ask-alpha", "ATTACHED ask-alpha")
        })
        .await;
    assert_eq!(new_sessions(&fixture), 2, "{}", fixture.tmux_calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_whose_launch_was_not_typed_ends_its_session_and_says_why() {
    let mut fixture = start_with(untypeable_panes).await;
    let calls = fixture.executables.path().join("calls");
    let sessions = fixture.executables.path().join("sessions");
    for attempt in 1..=2 {
        fixture
            .window
            .shell
            .summon(Some(viewed("alpha", Some("ALP"))));
        fixture
            .window
            .until("ended the session it could not type into", |shell| {
                count_calls(&calls, "kill-session -t =ask-alpha") == attempt
                    && !std::fs::read_to_string(&sessions)
                        .unwrap()
                        .contains("ask-alpha")
                    && shell
                        .status()
                        .message
                        .contains("ask-alpha started, but the command was not typed into it")
            })
            .await;
    }
    let calls = fixture.tmux_calls();
    assert_eq!(
        calls.matches("new-session -d -s ask-alpha -c").count(),
        2,
        "each attempt reuses the name: {calls}"
    );
    assert_eq!(keys(&fixture.window.shell), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_model_is_named_and_starts_no_conversation_until_corrected() {
    let model_named = |shell: &WindowShell| shell.status().message.contains("`ask.model`");
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    let configuration = fixture.configuration.path().join("config.toml");
    std::fs::write(&configuration, "[ask]\nmodel = 'two words'\n").unwrap();
    fixture.relaunch(Controller::Ask).await;
    fixture
        .window
        .until("named the invalid model", model_named)
        .await;

    // A running conversation still shows.
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;
    fixture
        .window
        .until("kept the model named", model_named)
        .await;

    fixture.window.shell.summon(Some(viewed("notes", None)));
    support::wait_for_file(&pointer_path(&fixture, "ask"), "notes").await;
    fixture.window.quiet().await;
    assert!(
        model_named(&fixture.window.shell),
        "{:?}",
        fixture.window.shell.status()
    );
    assert_eq!(new_sessions(&fixture), 1, "{}", fixture.tmux_calls());

    std::fs::write(
        &configuration,
        "[ask]\nmodel = 'opus'\nlauncher = 'claude-alt'\npermission_mode = 'plan'\n",
    )
    .unwrap();
    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;
    assert!(
        fixture
            .tmux_calls()
            .contains("claude-alt --permission-mode plan --model opus"),
        "{}",
        fixture.tmux_calls()
    );
    fixture
        .window
        .until("stopped naming the model", |shell| {
            shell.status().message.is_empty()
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summon_whose_project_is_not_read_keeps_the_conversation_and_says_why() {
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    fixture
        .window
        .shell
        .summon(Some(viewed("zeta", Some("ZET"))));
    fixture
        .window
        .until("named the failed summon", |shell| {
            !shell.status().message.is_empty()
        })
        .await;
    assert!(
        fixture.window.shell.status().message.contains("ZET"),
        "{:?}",
        fixture.window.shell.status()
    );
    assert_eq!(
        conversation(&fixture.window.shell),
        Some(("ask-alpha".to_owned(), "ask · alpha".to_owned()))
    );
    assert_eq!(new_sessions(&fixture), 1, "{}", fixture.tmux_calls());

    // A terminal that stops is no request, so the failure stays named.
    support::desktop::type_into(&fixture.window.shell, "ask-alpha", "detach\n");
    fixture
        .window
        .until("stopped the detached conversation's tab", |shell| {
            tab(shell, "ask-alpha").is_some_and(|id| shell.stop(id).is_some())
        })
        .await;
    fixture.window.quiet().await;
    assert!(
        fixture.window.shell.status().message.contains("ZET"),
        "{:?}",
        fixture.window.shell.status()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ask_window_reattaches_its_conversation_and_accepts_summons_after_a_server_restart() {
    let mut fixture = start().await;
    fixture
        .window
        .shell
        .summon(Some(viewed("alpha", Some("ALP"))));
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    let shell = &fixture.window.shell;
    let alpha = tab(shell, "ask-alpha").unwrap();
    let terminal = shell.terminal(alpha).unwrap();
    let input = terminal.input();
    support::desktop::type_into(shell, "ask-alpha", "before restart\n");
    wait_for_screen(terminal, "ECHO before restart").await;

    fixture.server.restart(fixture.executables.path());
    fixture
        .window
        .until("showed the Ask window reconnecting", |shell| {
            !shell.status().connected && shell.status().message.starts_with("Reconnecting")
        })
        .await;
    fixture
        .window
        .until("reconnected", |shell| {
            shell.status().connected && shell.status().message.is_empty()
        })
        .await;
    wait_for_conversation(&mut fixture, "ask-alpha", "ask · alpha").await;

    // The old screen also says ATTACHED until the terminal reattaches on its own.
    let shell = &fixture.window.shell;
    let terminal = shell.terminal(alpha).unwrap();
    assert!(input.same_terminal(&terminal.input()));
    wait_until_screen(terminal, "showed a fresh attachment", |screen| {
        screen.contains("ATTACHED ask-alpha") && !screen.contains("before restart")
    })
    .await;
    wait_for_attachment(terminal, |state| matches!(state, AttachmentState::Attached)).await;
    support::desktop::type_into(shell, "ask-alpha", "after restart\n");
    wait_for_screen(terminal, "ECHO after restart").await;
    assert!(!shows(shell, "ask-alpha", "before restart"));

    fixture.window.shell.summon(Some(viewed("notes", None)));
    wait_for_conversation(&mut fixture, "ask", "ask").await;
    assert_eq!(new_sessions(&fixture), 2, "{}", fixture.tmux_calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_reconnect_stays_named_and_is_retried_until_the_ask_window_reconnects() {
    let mut fixture = start_with(refusable_listing).await;

    fixture.refuse_listing(true);
    fixture.server.restart(fixture.executables.path());
    fixture
        .window
        .until("named the failed reconnect", |shell| {
            !shell.status().connected
                && shell
                    .status()
                    .message
                    .contains("terminal sessions are unavailable")
        })
        .await;
    fixture.refuse_listing(false);
    fixture
        .window
        .until("reconnected once a retry listed the sessions", |shell| {
            shell.status().connected && shell.status().message.is_empty()
        })
        .await;
}
