#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's Agents panel and its tabs' marks through the desktop task against
//! a real server, to which a stub agent in `alpha`'s pane reports as Claude Code's hooks would,
//! and status lines report Claude usage.

use std::path::Path;

use mimux_gui::window_shell::{
    WindowShell,
    agents::{
        self, AgentState, AgentsPanelView,
        usage::{UsageAccountState, UsageWindowView},
    },
    row::TabRowKey,
    side_panel::SidePanel,
};
use mimux_models::{
    HostSession, SessionName,
    agents::{
        AgentAnswer, AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentStep,
        AgentTaskIds, AgentText, AgentThreadKey, AgentToolName, SessionMark,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::AgentReportRequest, pb, usage_display::UsageDisplayChoices};
use support::{
    desktop::{Fixture, keys, selected, tab},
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
    shell.agents_panel(
        agents::current_agent_time(),
        &UsageDisplayChoices::default(),
    )
}

fn alpha() -> HostSession {
    HostSession::local(SessionName::try_new("alpha".to_owned()).unwrap())
}

/// The mark on the tab of `session`.
fn mark(shell: &WindowShell, session: &HostSession) -> Option<SessionMark> {
    shell
        .tab_row()
        .into_iter()
        .find(|entry| entry.key == TabRowKey::Session(session.clone()))
        .and_then(|entry| entry.mark)
}

async fn report(fixture: &Fixture, event: AgentEvent) {
    let request = AgentReportRequest {
        tmux_socket_path: fixture.server.tmux_socket(),
        report: AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
            },
            pane: TerminalPaneId::new(5),
            observed_at: agents::current_agent_time(),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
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
        .until("showed the waiting agent's row", |shell| {
            panel(shell).rows().any(|row| row.ask.is_some())
        })
        .await;
    let view = panel(&fixture.window.shell);
    let row = view.needing_owner[0].agent().unwrap();
    let ask = row.ask.as_ref().unwrap();
    let alpha = alpha();
    assert_eq!(row.session, alpha);
    assert_eq!(
        mark(&fixture.window.shell, &alpha),
        Some(SessionMark::NeedsOwner)
    );
    let shown = tab(&fixture.window.shell, "alpha").unwrap();
    fixture.window.shell.select(shown);
    assert_eq!(
        mark(&fixture.window.shell, &alpha),
        Some(SessionMark::NeedsOwner),
        "viewing the session leaves the request standing"
    );
    assert_eq!(ask.detail, "just test");
    assert_eq!(fixture.window.shell.agents_needing_owner(), 1);

    let key = row.key.clone();
    fixture
        .window
        .shell
        .answer_agent(&key, row.revision, AgentAnswer::AllowOnce);
    fixture
        .window
        .until("showed the answered agent working", |shell| {
            let view = panel(shell);
            view.working
                .first()
                .is_some_and(|row| row.ask.is_none() && row.state == AgentState::Working)
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("send-keys -t %5 1"),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(mark(&fixture.window.shell, &alpha), None);

    let shell = &mut fixture.window.shell;
    let beta = tab(shell, "beta").unwrap();
    shell.select(beta);
    shell.open_agent_session(alpha);
    assert_eq!(selected(shell), tab(shell, "alpha"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_opens_its_session_once_the_desktop_restored_its_tabs() {
    let mut fixture = Fixture::start().await;
    let gamma = HostSession::local(SessionName::try_new("gamma".to_owned()).unwrap());

    fixture.window.shell.open_session_when_connected(gamma);
    fixture
        .window
        .until("showed gamma, which the launch asked for", |shell| {
            tab(shell, "gamma").is_some() && selected(shell) == tab(shell, "gamma")
        })
        .await;
    assert_eq!(
        keys(&fixture.window.shell),
        ["1:beta", "1:alpha", "1:gamma"]
    );
    let work = fixture.work;
    assert_eq!(fixture.profile_projects(work).await, ["BET", "ALP", "GAM"]);

    let shell = &mut fixture.window.shell;
    shell.open_session_when_connected(alpha());
    assert_eq!(selected(shell), tab(shell, "alpha"));
    assert!(!shell.shows_side_panel(SidePanel::Agents));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_for_a_session_outside_every_project_says_why_in_the_agents_panel() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let shown = selected(&fixture.window.shell);

    let delta = HostSession::local(SessionName::try_new("delta".to_owned()).unwrap());
    fixture.window.shell.open_session_when_connected(delta);
    fixture
        .window
        .until("said why delta did not open", |shell| {
            panel(shell).notice.is_some()
        })
        .await;
    let shell = &fixture.window.shell;
    assert_eq!(
        panel(shell).notice.as_deref(),
        Some("session belongs to no active project")
    );
    assert!(shell.shows_side_panel(SidePanel::Agents));
    assert_eq!(selected(shell), shown);
    assert_eq!(keys(shell), ["1:beta", "1:alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn status_line_usage_shows_as_a_chip_per_account_that_unfolds() {
    let mut fixture = Fixture::start_with(agent_panes, "").await;
    fixture.restored().await;
    let sampled_at = agents::current_agent_time().unix_micros();
    let in_hours = |hours: i64| Some(sampled_at + hours * 3_600_000_000);
    let window = |used_percent: f32, resets_at_unix_micros| {
        Some(pb::ClaudeUsageWindow {
            used_percent: Some(used_percent),
            resets_at_unix_micros,
        })
    };
    for (claude_home, five_hour, seven_day) in [
        (None, window(64.0, in_hours(2)), window(38.0, in_hours(80))),
        (
            Some("/home/ana/.claude-lab".to_owned()),
            window(41.0, in_hours(1)),
            window(91.0, in_hours(30)),
        ),
    ] {
        fixture
            .client
            .usage()
            .report_claude_usage(pb::ReportClaudeUsageRequest {
                claude_home,
                sampled_at_unix_micros: sampled_at,
                five_hour,
                seven_day,
            })
            .await
            .unwrap();
    }

    fixture
        .window
        .until("showed both accounts' usage", |shell| {
            panel(shell).usage.accounts.len() == 2
        })
        .await;
    let usage = panel(&fixture.window.shell).usage;
    let fuller = |index: usize| {
        match &usage.accounts[index].usage {
            UsageAccountState::Sampled { lead, .. } => lead.clone(),
            UsageAccountState::Pending | UsageAccountState::Unavailable(_) => None,
        }
        .unwrap()
    };
    let summary = |window: UsageWindowView| (window.kind, window.percent, window.high);
    assert_eq!(usage.accounts[0].name.as_deref(), Some("main"));
    assert_eq!(summary(fuller(0)), ("5h", 64, false));
    assert_eq!(usage.accounts[1].name.as_deref(), Some("claude-lab"));
    assert_eq!(summary(fuller(1)), ("wk", 91, true));
}
