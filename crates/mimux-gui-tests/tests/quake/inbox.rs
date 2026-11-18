//! The quake's needs-you inbox against agents that report from stub panes as Claude Code's hooks
//! would: what it lists, its answers, peeks, and jumps, and the sessions outside every project
//! that open in the quake.

use mimux_gui::window_shell::agents::{
    PeekScreen,
    app_items::NeedsYouRow,
    current_agent_time,
    inbox::{InboxCommand, InboxView},
};
use mimux_models::{
    agents::{
        AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentStep, AgentTaskIds,
        AgentText, AgentThreadKey, AgentToolName,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::agents::session_environment::AgentReportPanes;
use support::{desktop::two_agent_panes, within};

use super::*;

/// Reports `event` from the agent in conversation `conversation` running in pane `%pane`.
async fn report(fixture: &Fixture, conversation: &str, pane: u32, event: AgentEvent) {
    let request = AgentReport {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        },
        pane: AgentReportPanes::tmux(fixture.server.tmux_socket(), TerminalPaneId::new(pane)),
        observed_at: current_agent_time(),
        tasks: AgentTaskIds::default(),
        claude_home: None,
        working_directory: None,
        event,
    };
    within(
        "the agent's report",
        fixture
            .client
            .agents()
            .report_agent_event(pb::ReportAgentEventRequest::from(&request)),
    )
    .await
    .unwrap();
}

/// Has the agent in `%pane` ask to run `command`.
async fn ask_permission(fixture: &Fixture, conversation: &str, pane: u32, command: &str) {
    report(fixture, conversation, pane, AgentEvent::PromptSubmitted).await;
    report(
        fixture,
        conversation,
        pane,
        AgentEvent::PermissionRequested(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text(command),
        }),
    )
    .await;
}

fn sheet(shell: &WindowShell) -> Option<InboxView> {
    shell.agents_inbox_view(current_agent_time())
}

fn listed(shell: &WindowShell) -> Vec<String> {
    sheet(shell).map_or_else(Vec::new, |view| {
        view.rows
            .iter()
            .filter_map(NeedsYouRow::agent)
            .map(|row| row.session.key())
            .collect()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn the_inbox_lists_a_waiting_agent_peeks_at_its_screen_and_an_answer_clears_it() {
    let mut fixture = Fixture::start_quake_with(two_agent_panes, "").await;
    fixture.quake_attached().await;
    ask_permission(&fixture, "conversation-alpha", 5, "just test").await;
    fixture
        .window
        .until("counted the waiting agent", |shell| {
            shell
                .agents_inbox_strip()
                .is_some_and(|strip| strip.count == 1)
        })
        .await;

    fixture
        .window
        .shell
        .agents_inbox_command(InboxCommand::Toggle);
    assert_eq!(listed(&fixture.window.shell), ["alpha"]);
    fixture
        .window
        .until("read the agent's screen", |shell| {
            sheet(shell).and_then(|view| view.peek)
                == Some(PeekScreen::Read(
                    "Bash(just test)\n  Waiting for permission\n".to_owned(),
                ))
        })
        .await;
    let row = sheet(&fixture.window.shell).unwrap().rows[0]
        .agent()
        .cloned()
        .unwrap();
    assert_eq!(row.ask.unwrap().detail, "just test");
    assert_eq!(
        quake_keys(&fixture.window.shell),
        ["quake"],
        "peeking attaches nothing"
    );

    fixture
        .window
        .shell
        .agents_inbox_command(InboxCommand::Allow);
    fixture
        .window
        .until("cleared the answered agent", |shell| {
            shell.agents_inbox_strip().is_none() && sheet(shell).is_none()
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("send-keys -t %5 1"),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(
        selected(&fixture.window.shell),
        tab(&fixture.window.shell, "quake"),
        "answering leaves the quake where it was"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_jump_lands_on_the_longest_waiting_agent_and_defers_it_to_the_next() {
    let mut fixture = Fixture::start_quake_with(two_agent_panes, "").await;
    fixture.quake_attached().await;
    ask_permission(&fixture, "conversation-alpha", 5, "just test").await;
    ask_permission(&fixture, "conversation-beta", 6, "just check").await;
    fixture
        .window
        .until("counted both waiting agents", |shell| {
            shell
                .agents_inbox_strip()
                .is_some_and(|strip| strip.count == 2)
        })
        .await;

    fixture.window.shell.jump_to_waiting_agent();
    fixture
        .window
        .until("showed alpha, which waited longest", |shell| {
            selected(shell).is_some() && selected(shell) == tab(shell, "alpha")
        })
        .await;
    fixture.window.shell.jump_to_waiting_agent();
    fixture
        .window
        .until("moved alpha back and showed beta", |shell| {
            selected(shell).is_some() && selected(shell) == tab(shell, "beta")
        })
        .await;
    fixture.window.shell.jump_to_waiting_agent();
    fixture
        .window
        .until(
            "came back to alpha, first at the back of the line",
            |shell| selected(shell) == tab(shell, "alpha"),
        )
        .await;
    assert_eq!(
        quake_keys(&fixture.window.shell),
        ["quake", "alpha", "beta"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_outside_every_project_opens_in_the_quake_when_launched_there() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.set_running("delta", true);

    fixture
        .window
        .shell
        .open_session_when_connected(local("delta"));
    fixture
        .window
        .until("showed delta among its own sessions", |shell| {
            selected(shell).is_some()
                && selected(shell) == tab(shell, "delta")
                && shows(shell, "delta", "ATTACHED delta")
        })
        .await;
    assert_eq!(quake_keys(&fixture.window.shell), ["quake", "delta"]);
}
