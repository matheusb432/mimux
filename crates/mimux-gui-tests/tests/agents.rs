#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's Agents panel through the desktop task against a real server, to
//! which a stub agent in `alpha`'s pane reports as Claude Code's hooks would.

use std::path::Path;

use mimux_gui::window_shell::{
    WindowShell,
    agents::{self, AgentState, AgentsPanelView},
};
use mimux_models::{
    HostSession, SessionName,
    agents::{
        AgentAnswer, AgentConversationId, AgentEvent, AgentReport, AgentStep, AgentTaskIds,
        AgentText, AgentToolName,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::AgentReportRequest, pb};
use support::{
    desktop::{Fixture, selected, tab},
    write_executable,
};

mod support;

/// Lists one pane per running session, `alpha`'s running the agent, and records typed keys in
/// `calls`; every other command reaches the desktop fixture's tmux.
fn agent_panes(directory: &Path) {
    std::fs::rename(directory.join("tmux"), directory.join("tmux-sessions")).unwrap();
    write_executable(
        directory,
        "tmux",
        r#"#!/bin/bash
directory="$(dirname "$0")"
case "$*" in
  '-N -u list-panes -a -F '*)
    pane=4
    while read -r name; do
      pane=$((pane + 1))
      command=zsh
      [ "$name" = alpha ] && command=claude
      printf '%%%s\t%s\t1\t%s\t\n' "$pane" "$name" "$command"
    done < "$directory/sessions" ;;
  'send-keys '*) printf '%s\n' "$*" >> "$directory/calls" ;;
  *) exec "$directory/tmux-sessions" "$@" ;;
esac
"#,
    );
}

fn panel(shell: &WindowShell) -> AgentsPanelView {
    shell.agents_panel(agents::current_agent_time(), "tower")
}

async fn report(fixture: &Fixture, event: AgentEvent) {
    let request = AgentReportRequest {
        tmux_socket_path: fixture.server.tmux_socket(),
        report: AgentReport {
            conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
            pane: TerminalPaneId::new(5),
            observed_at: agents::current_agent_time(),
            tasks: AgentTaskIds::default(),
            event,
        },
    };
    fixture
        .client
        .agents()
        .report_agent_event(pb::ReportAgentEventRequest::from(&request))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_agent_shows_as_a_card_takes_its_answer_and_opens_its_tab() {
    let mut fixture = Fixture::start_with(agent_panes, "").await;
    fixture.restored().await;
    report(&fixture, AgentEvent::PromptSubmitted).await;
    report(
        &fixture,
        AgentEvent::PermissionRequested(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        }),
    )
    .await;

    fixture
        .window
        .until("showed the waiting agent's card", |shell| {
            panel(shell).cards.len() == 1
        })
        .await;
    let view = panel(&fixture.window.shell);
    let card = &view.cards[0];
    let alpha = HostSession::local(SessionName::try_new("alpha".to_owned()).unwrap());
    assert_eq!(card.row.session, alpha);
    assert_eq!(card.detail, "$ just test");
    assert_eq!(fixture.window.shell.agents_needing_owner(), 1);
    assert_eq!(view.places, "on tower");

    let key = card.row.key.clone();
    fixture
        .window
        .shell
        .answer_agent(&key, card.row.revision, AgentAnswer::AllowOnce);
    fixture
        .window
        .until("showed the answered agent working", |shell| {
            let view = panel(shell);
            view.cards.is_empty()
                && view
                    .working
                    .first()
                    .is_some_and(|row| row.state == AgentState::Working)
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("send-keys -t %5 1"),
        "{}",
        fixture.tmux_calls()
    );

    let shell = &mut fixture.window.shell;
    let beta = tab(shell, "beta").unwrap();
    shell.select(beta);
    shell.open_agent_session(alpha);
    assert_eq!(selected(shell), tab(shell, "alpha"));
}
