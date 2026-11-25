use mimux_models::agents::{
    AgentActivity, AgentActivityRevision, AgentFailure, AgentPending, AgentQuestion,
    AgentQuestions, AgentStatus, AgentStatuses, AgentStep, AgentText, AgentToolName,
    AgentsSnapshot,
};

use super::*;
use crate::{
    server_link::ServerReach,
    test_fixtures::{HeadlessWindow, agent_status, session_tab},
    window_capabilities::WindowCapabilities,
    window_shell::{
        ShellCommand, ShellEvent,
        agents::{
            AgentRequestKind,
            tests::threads::{awaiting, closed_at, history, thread},
        },
        catalog_editor::{CatalogEditorCommand, CatalogEditorTarget, ProfileEdit},
    },
};

const MINUTE: i64 = 60 * 1_000_000;

fn text(raw: &str) -> AgentText {
    AgentText::from_text(raw).unwrap()
}

fn agent(name: &str, activity: AgentActivity, changed_minute: i64) -> AgentStatus {
    AgentStatus {
        activity,
        activity_revision: AgentActivityRevision::new(3),
        activity_changed_at: AgentTime::from_unix_micros(changed_minute * MINUTE),
        ..agent_status(name)
    }
}

fn permission() -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Permission(AgentStep {
        tool: AgentToolName::from_text("Bash").unwrap(),
        summary: AgentText::from_text("just test"),
    }))
}

fn question() -> AgentActivity {
    AgentActivity::Waiting(AgentPending::Questions(
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                None,
                text("How should pipelines move?"),
                false,
                vec![text("Shim"), text("Rewrite")],
            )
            .unwrap(),
        ])
        .unwrap(),
    ))
}

fn failed() -> AgentActivity {
    AgentActivity::Errored(AgentFailure {
        kind: text("overloaded"),
        message: None,
    })
}

/// A quake holding `atlas` and `quill`, which reports `agents`.
fn quake(agents: Vec<AgentStatus>) -> HeadlessWindow {
    let mut window = HeadlessWindow::new(WindowCapabilities::QUAKE);
    window.restore(vec![session_tab("atlas", None), session_tab("quill", None)]);
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(agents).unwrap(),
        remote_hosts: Vec::new(),
    }));
    window.sent();
    window
}

fn waiting_three() -> Vec<AgentStatus> {
    vec![
        agent("lumen", failed(), 1),
        agent("quill", question(), 20),
        agent("atlas", permission(), 10),
    ]
}

/// The answers the window asked for, each as its agent's session and answer.
fn answers(window: &mut HeadlessWindow) -> Vec<(String, AgentAnswer)> {
    window
        .sent()
        .into_iter()
        .filter_map(|event| match event {
            ShellEvent::Agent(request) => match request.kind {
                AgentRequestKind::Answer(answer) => {
                    Some((answer.thread.conversation.to_string(), answer.answer))
                }
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn opened(events: Vec<ShellEvent>) -> Vec<String> {
    events
        .into_iter()
        .filter_map(|event| match event {
            ShellEvent::Open(open) => Some(open.session.key()),
            _ => None,
        })
        .collect()
}

fn row_sessions(view: &InboxView) -> Vec<String> {
    view.rows
        .iter()
        .filter_map(NeedsYouRow::agent)
        .map(|row| row.session.key())
        .collect()
}

#[test]
fn the_strip_counts_what_needs_the_owner_tinted_by_the_most_urgent_mark() {
    let window = quake(waiting_three());
    assert_eq!(
        window.shell.agents_inbox_strip(),
        Some(InboxStripView {
            count: 3,
            mark: SessionMark::NeedsOwner,
            open: false,
        })
    );
    let failed_only = quake(vec![agent("lumen", failed(), 1)]);
    assert_eq!(
        failed_only
            .shell
            .agents_inbox_strip()
            .map(|strip| strip.mark),
        Some(SessionMark::Failed)
    );
    assert_eq!(quake(Vec::new()).shell.agents_inbox_strip(), None);

    let mut main = HeadlessWindow::new(WindowCapabilities::MAIN);
    main.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(waiting_three()).unwrap(),
        remote_hosts: Vec::new(),
    }));
    main.shell.agents_inbox_command(InboxCommand::Toggle);
    assert_eq!(
        main.shell.agents_inbox_strip(),
        None,
        "the session window has no inbox"
    );
    assert_eq!(main.shell.agents_inbox_view(current_agent_time()), None);
}

#[test]
fn the_sheet_lists_waits_oldest_first_then_failures_and_answers_its_keys() {
    let mut window = quake(waiting_three());
    assert_eq!(window.shell.agents_inbox_view(current_agent_time()), None);
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    let view = window
        .shell
        .agents_inbox_view(current_agent_time())
        .unwrap();
    assert_eq!(row_sessions(&view), ["atlas", "quill", "lumen"]);
    assert_eq!(view.selected, Some(0));
    assert_eq!(view.peek, Some(PeekScreen::Reading));
    let peeks: Vec<_> = window
        .sent()
        .into_iter()
        .filter_map(|event| match event {
            ShellEvent::Agent(request) => match request.kind {
                AgentRequestKind::Peek { session, .. } => Some(session.key()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        peeks,
        ["atlas"],
        "opening reads the selected agent's screen"
    );

    let shell = &mut window.shell;
    shell.agents_inbox_command(InboxCommand::Choose(0));
    shell.agents_inbox_command(InboxCommand::Allow);
    shell.agents_inbox_command(InboxCommand::Down);
    shell.agents_inbox_command(InboxCommand::Deny);
    shell.agents_inbox_command(InboxCommand::Choose(5));
    shell.agents_inbox_command(InboxCommand::Choose(1));
    shell.agents_inbox_command(InboxCommand::Down);
    shell.agents_inbox_command(InboxCommand::Retry);
    assert_eq!(
        answers(&mut window),
        [
            ("conversation-atlas".to_owned(), AgentAnswer::AllowOnce),
            ("conversation-quill".to_owned(), AgentAnswer::Option(1)),
            ("conversation-lumen".to_owned(), AgentAnswer::Retry),
        ],
        "each key answers only what its row offers"
    );
    assert!(
        window
            .shell
            .agents_inbox_view(current_agent_time())
            .is_some(),
        "answering keeps the sheet open"
    );
}

#[test]
fn enter_opens_the_selected_agents_session_and_closes_the_sheet() {
    let mut window = quake(waiting_three());
    let shell = &mut window.shell;
    shell.agents_inbox_command(InboxCommand::Toggle);
    shell.agents_inbox_command(InboxCommand::Select(2));
    window.sent();
    window.shell.agents_inbox_command(InboxCommand::Activate {
        activation_token: None,
    });
    assert_eq!(opened(window.sent()), ["lumen"]);
    assert_eq!(window.shell.agents_inbox_view(current_agent_time()), None);
    assert!(
        window
            .shell
            .agents_inbox_strip()
            .is_some_and(|strip| !strip.open)
    );
}

#[test]
fn the_sheet_closes_once_nothing_needs_the_owner() {
    let mut window = quake(vec![agent("atlas", permission(), 10)]);
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    assert!(
        window
            .shell
            .agents_inbox_view(current_agent_time())
            .is_some()
    );
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(vec![agent("atlas", AgentActivity::Working, 11)]).unwrap(),
        remote_hosts: Vec::new(),
    }));
    assert_eq!(window.shell.agents_inbox_view(current_agent_time()), None);
    assert_eq!(window.shell.agents_inbox_strip(), None);
}

#[test]
fn a_failed_turn_closed_in_the_session_window_leaves_the_sheet_and_the_jump() {
    let mut window = quake(vec![
        agent("lumen", failed(), 1),
        agent("atlas", permission(), 10),
    ]);
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    let lumen_closed = || {
        ShellCommand::AgentThreads(history(
            Vec::new(),
            vec![closed_at(thread("lumen", "tower", failed(), 3, 1), 5)],
        ))
    };
    window.shell.handle(lumen_closed());
    let view = window
        .shell
        .agents_inbox_view(current_agent_time())
        .unwrap();
    assert_eq!(row_sessions(&view), ["atlas"]);
    assert_eq!(
        window.shell.agents_inbox_strip().map(|strip| strip.count),
        Some(1)
    );
    window.sent();
    window.shell.jump_to_waiting_agent();
    window.shell.jump_to_waiting_agent();
    assert_eq!(shown(&window).as_deref(), Some("atlas"));
    assert_eq!(
        opened(window.sent()),
        Vec::<String>::new(),
        "lumen is never jumped to"
    );

    let mut failed_only = quake(vec![agent("lumen", failed(), 1)]);
    failed_only.shell.agents_inbox_command(InboxCommand::Toggle);
    failed_only.shell.handle(lumen_closed());
    assert_eq!(
        failed_only.shell.agents_inbox_view(current_agent_time()),
        None
    );
    assert_eq!(failed_only.shell.agents_inbox_strip(), None);
}

#[test]
fn an_agent_in_a_scratch_companion_lands_on_its_sessions_tab() {
    let mut window = quake(vec![
        agent("scratch-quill", permission(), 10),
        agent("atlas", permission(), 20),
    ]);
    window.shell.jump_to_waiting_agent();
    assert_eq!(shown(&window).as_deref(), Some("quill"));
    window.shell.jump_to_waiting_agent();
    assert_eq!(
        shown(&window).as_deref(),
        Some("atlas"),
        "quill's tab showed the companion's agent, so the jump moved on"
    );
    assert_eq!(opened(window.sent()), Vec::<String>::new());
}

#[test]
fn without_a_usable_server_the_inbox_hides_and_the_jump_does_nothing() {
    let mut window = quake(waiting_three());
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    window.shell.set_server_reach(ServerReach::Lost {
        cause: "connection refused".to_owned(),
        retry_at: std::time::Instant::now(),
    });
    assert_eq!(window.shell.agents_inbox_strip(), None);
    assert_eq!(window.shell.agents_inbox_view(current_agent_time()), None);
    window.sent();
    window.shell.jump_to_waiting_agent();
    assert_eq!(opened(window.sent()), Vec::<String>::new());

    window.shell.set_server_reach(ServerReach::Reached);
    assert!(window.shell.agents_inbox_strip().is_some());
    window.shell.jump_to_waiting_agent();
    assert_eq!(
        shown(&window).as_deref(),
        Some("quill"),
        "atlas showed already, so the jump moved it to the back"
    );
}

/// The session of the tab the quake shows.
fn shown(window: &HeadlessWindow) -> Option<String> {
    let tabs = window.shell.tabs();
    let id = tabs.shown_in_row()?;
    Some(tabs.session(id)?.session().key())
}

#[test]
fn the_jump_lands_on_the_longest_waiting_and_defers_it_once_it_shows() {
    let mut window = quake(waiting_three());
    window.shell.set_window_visible(false);
    window.shell.jump_to_waiting_agent();
    assert_eq!(
        shown(&window).as_deref(),
        Some("atlas"),
        "a hidden quake shows no agent, so the jump defers none"
    );
    window.shell.set_window_visible(true);
    window.shell.jump_to_waiting_agent();
    assert_eq!(shown(&window).as_deref(), Some("quill"));
    window.shell.jump_to_waiting_agent();
    assert_eq!(
        opened(window.sent()),
        ["lumen"],
        "the quake opens the session it lacks"
    );
}

#[test]
fn the_jump_closes_the_catalog_editor_and_asks_first_about_unsaved_details() {
    let mut window = quake(waiting_three());
    let before = shown(&window);
    let open = |window: &mut HeadlessWindow, name: &str| {
        window
            .shell
            .open_catalog_editor(CatalogEditorTarget::NewProfile);
        window
            .shell
            .catalog_editor_command(CatalogEditorCommand::EditProfile(ProfileEdit::Name(
                name.to_owned(),
            )));
    };
    open(&mut window, "Work");
    window.shell.jump_to_waiting_agent();
    assert!(window.shell.catalog_editor_shown());
    assert_eq!(shown(&window), before);
    window
        .shell
        .catalog_editor_command(CatalogEditorCommand::Confirm);
    assert!(!window.shell.catalog_editor_shown());
    assert_eq!(shown(&window).as_deref(), Some("quill"));

    window.sent();
    open(&mut window, "");
    window.shell.jump_to_waiting_agent();
    assert!(!window.shell.catalog_editor_shown());
    assert_eq!(opened(window.sent()), ["lumen"]);

    let mut idle = quake(Vec::new());
    open(&mut idle, "");
    idle.shell.jump_to_waiting_agent();
    assert!(idle.shell.catalog_editor_shown(), "no agent waits");
}

#[test]
fn s_opens_a_shell_in_the_selected_agents_working_directory_beside_its_tab() {
    let mut window = quake(waiting_three());
    window.shell.handle(ShellCommand::AgentThreads(history(
        vec![awaiting(thread("atlas", "tower", permission(), 3, 10))],
        Vec::new(),
    )));
    window.shell.agents_inbox_command(InboxCommand::Toggle);
    let view = window
        .shell
        .agents_inbox_view(current_agent_time())
        .unwrap();
    assert_eq!(row_sessions(&view), ["atlas", "quill", "lumen"]);

    window.shell.agents_inbox_command(InboxCommand::Down);
    window.sent();
    window.shell.agents_inbox_command(InboxCommand::OpenShell);
    assert!(
        !window
            .sent()
            .iter()
            .any(|event| matches!(event, ShellEvent::StartScratch { .. })),
        "a row without a known folder opens nothing"
    );
    assert!(window.shell.agents_inbox_strip().unwrap().open);

    window.shell.agents_inbox_command(InboxCommand::Up);
    window.sent();
    window.shell.agents_inbox_command(InboxCommand::OpenShell);
    let started: Vec<_> = window
        .sent()
        .into_iter()
        .filter(|event| matches!(event, ShellEvent::StartScratch { .. }))
        .collect();
    assert_eq!(
        started,
        [ShellEvent::StartScratch {
            host: None,
            insert_after: Some(crate::test_fixtures::local("atlas")),
            folder: ScratchFolder::Chosen(
                mimux_models::ProjectPath::try_new("/work/atlas".into()).unwrap()
            ),
        }]
    );
    assert!(
        !window.shell.agents_inbox_strip().unwrap().open,
        "the sheet steps aside for the new tab"
    );
}
