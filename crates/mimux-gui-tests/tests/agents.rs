#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's Agents panel and its tabs' marks through the desktop task against
//! a real server, to which a stub agent in `alpha`'s pane reports as Claude Code's hooks would,
//! and status lines report Claude usage.

use mimux_gui::window_shell::{
    ScratchFolder, WindowEffect, WindowShell,
    agents::{
        self, AgentState,
        usage::{UsageAccountState, UsageWindowView},
    },
    row::TabRowKey,
    side_panel::SidePanel,
    tab_menu::{KillStep, TabMenuCommand},
};
use mimux_models::{
    HostSession,
    agents::{
        AgentAnswer, AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentStep,
        AgentTaskIds, AgentText, AgentThreadKey, AgentToolName, SessionMark,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::session_environment::AgentReportPanes, pb};
use support::{
    desktop::{Fixture, agent_panes, agents_panel, keys, selected, tab},
    local, within,
};

use crate::support;

/// The mark on the tab of `session`.
fn mark(shell: &WindowShell, session: &HostSession) -> Option<SessionMark> {
    shell
        .tab_row()
        .into_iter()
        .find(|entry| entry.key == TabRowKey::Session(session.clone()))
        .and_then(|entry| entry.mark)
}

async fn report(fixture: &Fixture, event: AgentEvent) {
    let request = AgentReport {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
        },
        pane: AgentReportPanes::tmux(fixture.server.tmux_socket(), TerminalPaneId::new(5)),
        observed_at: agents::current_agent_time(),
        tasks: AgentTaskIds::default(),
        claude_home: None,
        working_directory: None,
        event,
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
            agents_panel(shell).rows().any(|row| row.ask.is_some())
        })
        .await;
    let view = agents_panel(&fixture.window.shell);
    let row = view.needing_owner[0].agent().unwrap();
    let ask = row.ask.as_ref().unwrap();
    let alpha = local("alpha");
    assert_eq!(row.session, alpha);
    assert_eq!(
        mimux_gui::desktop::pending_session(&fixture.access, None)
            .await
            .unwrap(),
        Some(alpha.clone())
    );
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
            let view = agents_panel(shell);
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
    assert_eq!(
        mimux_gui::desktop::pending_session(&fixture.access, Some(&alpha))
            .await
            .unwrap(),
        None
    );

    let shell = &mut fixture.window.shell;
    let beta = tab(shell, "beta").unwrap();
    shell.select(beta);
    shell.open_agent_session(alpha);
    assert_eq!(selected(shell), tab(shell, "alpha"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_agent_waits_for_review_until_closed_and_returns_when_reopened() {
    let mut fixture = Fixture::start_with(agent_panes, "").await;
    fixture.restored().await;
    report(&fixture, AgentEvent::PromptSubmitted).await;
    report(
        &fixture,
        AgentEvent::TurnStopped {
            background_subagents: None,
            message: None,
        },
    )
    .await;

    fixture
        .window
        .until("listed the finished agent to review", |shell| {
            agents_panel(shell)
                .to_review
                .first()
                .is_some_and(|row| row.session == local("alpha"))
        })
        .await;
    let row = agents_panel(&fixture.window.shell).to_review[0].clone();
    assert_eq!(row.activity, "Finished its turn");
    assert_eq!(fixture.window.shell.agents_to_review(), 1);
    assert_eq!(fixture.window.shell.agents_needing_owner(), 0);

    fixture
        .window
        .shell
        .close_agent_thread(&row.key, row.revision);
    assert!(
        agents_panel(&fixture.window.shell)
            .closed
            .iter()
            .any(|closed| closed.key == row.key && closed.reviewing)
    );
    assert_eq!(fixture.window.shell.agents_to_review(), 0);
    fixture
        .window
        .until("saved the closed thread", |shell| {
            let view = agents_panel(shell);
            view.to_review.is_empty()
                && view
                    .closed
                    .iter()
                    .any(|closed| closed.key == row.key && !closed.reviewing)
        })
        .await;

    fixture.window.shell.reopen_agent_thread(&row.key);
    assert!(
        agents_panel(&fixture.window.shell)
            .to_review
            .iter()
            .any(|again| again.key == row.key && again.reviewing)
    );
    fixture
        .window
        .until("saved the reopened thread", |shell| {
            let view = agents_panel(shell);
            view.closed.is_empty()
                && view
                    .to_review
                    .iter()
                    .any(|again| again.key == row.key && !again.reviewing)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tabs_menu_pins_its_agents_session_and_shows_its_closed_row_in_the_panel() {
    let mut fixture = Fixture::start_with(agent_panes, "").await;
    fixture.restored().await;
    report(&fixture, AgentEvent::PromptSubmitted).await;
    report(
        &fixture,
        AgentEvent::TurnStopped {
            background_subagents: None,
            message: None,
        },
    )
    .await;
    let alpha_tab = tab(&fixture.window.shell, "alpha").unwrap();
    let section = |shell: &WindowShell| {
        shell
            .tab_menu(alpha_tab, KillStep::Offered)
            .and_then(|view| view.agents.into_iter().next())
    };
    fixture
        .window
        .until("listed the agent in alpha's tab menu", |shell| {
            section(shell).is_some() && !agents_panel(shell).to_review.is_empty()
        })
        .await;
    let row = agents_panel(&fixture.window.shell).to_review[0].clone();
    let agent = section(&fixture.window.shell).unwrap();
    assert_eq!(
        (agent.key.clone(), agent.harness),
        (row.key.clone(), AgentHarness::ClaudeCode)
    );
    let labels: Vec<&str> = agent.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, ["Show in Agents panel", "Pin to top"]);

    let shell = &mut fixture.window.shell;
    shell.run_tab_menu_command(alpha_tab, TabMenuCommand::TogglePin(local("alpha")));
    assert_eq!(shell.pinned_agent_sessions(), [local("alpha")]);
    assert_eq!(section(shell).unwrap().items[1].label, "Unpin");

    shell.close_agent_thread(&row.key, row.revision);
    fixture
        .window
        .until("closed the thread", |shell| {
            agents_panel(shell)
                .closed
                .iter()
                .any(|closed| closed.key == row.key)
        })
        .await;
    let shell = &mut fixture.window.shell;
    assert!(!shell.agent_closed_list_open());
    shell.run_tab_menu_command(alpha_tab, TabMenuCommand::ShowAgent(row.key.clone()));
    assert!(shell.shows_side_panel(SidePanel::Agents));
    assert!(
        shell.agent_closed_list_open(),
        "the Closed list unfolds to show the row"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_opens_its_session_once_the_desktop_restored_its_tabs() {
    let mut fixture = Fixture::start().await;
    let gamma = local("gamma");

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
    shell.open_session_when_connected(local("alpha"));
    assert_eq!(selected(shell), tab(shell, "alpha"));
    assert!(!shell.shows_side_panel(SidePanel::Agents));
}

/// The sessions the window asked the quake window to show since the last call.
fn opened_in_quake(shell: &mut WindowShell) -> Vec<HostSession> {
    shell
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            WindowEffect::OpenInQuake(session) => Some(session),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_outside_every_project_opens_in_the_quake_from_a_launch_or_a_row() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let shown = selected(&fixture.window.shell);
    fixture.set_running("delta", true);

    let delta = local("delta");
    fixture
        .window
        .shell
        .open_session_when_connected(delta.clone());
    fixture.window.quiet().await;
    assert_eq!(
        opened_in_quake(&mut fixture.window.shell),
        std::slice::from_ref(&delta)
    );
    fixture.window.shell.open_agent_session(delta.clone());
    fixture.window.quiet().await;
    assert_eq!(opened_in_quake(&mut fixture.window.shell), [delta]);
    let shell = &fixture.window.shell;
    assert_eq!(agents_panel(shell).notice, None);
    assert!(!shell.shows_side_panel(SidePanel::Agents));
    assert_eq!(selected(shell), shown);
    assert_eq!(keys(shell), ["1:beta", "1:alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_launch_for_a_session_that_runs_nowhere_says_why_in_the_agents_panel() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;

    fixture
        .window
        .shell
        .open_session_when_connected(local("delta"));
    fixture
        .window
        .until("said why delta did not open", |shell| {
            agents_panel(shell).notice.is_some()
        })
        .await;
    let shell = &mut fixture.window.shell;
    assert_eq!(
        agents_panel(shell).notice.as_deref(),
        Some("delta isn't running")
    );
    assert!(shell.shows_side_panel(SidePanel::Agents));
    assert_eq!(opened_in_quake(shell), Vec::<HostSession>::new());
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
        let mut usage = fixture.client.usage();
        within(
            "the usage report",
            usage.report_claude_usage(pb::ReportClaudeUsageRequest {
                claude_home,
                sampled_at_unix_micros: sampled_at,
                five_hour,
                seven_day,
            }),
        )
        .await
        .unwrap();
    }

    fixture
        .window
        .until("showed both accounts' usage", |shell| {
            agents_panel(shell).usage.accounts.len() == 2
        })
        .await;
    let usage = agents_panel(&fixture.window.shell).usage;
    let fuller = |index: usize| {
        match &usage.accounts[index].usage {
            UsageAccountState::Sampled { lead, .. } => lead.clone(),
            UsageAccountState::Pending | UsageAccountState::Unavailable(_) => None,
        }
        .unwrap()
    };
    let summary = |window: UsageWindowView| (window.kind, window.percent);
    assert_eq!(usage.accounts[0].name.as_deref(), Some("main"));
    assert_eq!(summary(fuller(0)), ("5h", 64));
    assert_eq!(usage.accounts[1].name.as_deref(), Some("claude-lab"));
    assert_eq!(summary(fuller(1)), ("wk", 91));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_the_session_window_starts_in_a_folder_shows_in_the_quake() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let folder = tempfile::tempdir().unwrap();
    let directory = mimux_models::ProjectPath::try_new(folder.path().to_path_buf()).unwrap();
    fixture.window.shell.take_effects();

    fixture.window.shell.start_scratch(
        None,
        Some(local("alpha")),
        ScratchFolder::Chosen(directory),
    );
    fixture.window.quiet().await;
    assert!(
        fixture
            .started_sessions()
            .contains(&("quake".to_owned(), folder.path().to_path_buf())),
        "{}",
        fixture.tmux_calls()
    );
    assert!(
        fixture.window.shell.take_effects().contains(
            &mimux_gui::window_shell::WindowEffect::OpenInQuake(local("quake"))
        ),
        "the quake window shows the session, as it keeps those outside every project"
    );
}
