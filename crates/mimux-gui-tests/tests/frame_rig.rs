#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Holds a generated server for a real `mimux-gui` on a private display to attach to, with one
//! idle tab program per session and one agent at work in `alpha`'s pane, so a run can count what
//! the window's frame loop does while nothing changes.
//!
//! The ignored test writes the server's port and root into `rig.json` in the directory
//! `MIMUX_FRAME_RIG` names, then holds until `stop` appears there. `MIMUX_FRAME_RIG_ACTIVITY`,
//! `same` or `changing`, has the agent report a tool four times a second meanwhile, with the same
//! summary or a new one each time.

use std::{fs, path::PathBuf, time::Duration};

use mimux_gui::window_shell::agents;
use mimux_models::{
    agents::{
        AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentStep, AgentTaskIds,
        AgentText, AgentThreadKey, AgentToolName,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::AgentReportRequest, pb};
use support::{desktop::Fixture, write_executable};

mod support;

const HOLD_MAX: Duration = Duration::from_mins(30);

/// Lists one pane per running session, `alpha`'s running the agent.
fn agent_panes(directory: &std::path::Path) {
    fs::rename(directory.join("tmux"), directory.join("tmux-sessions")).unwrap();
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
  *) exec "$directory/tmux-sessions" "$@" ;;
esac
"#,
    );
}

/// The tool report of `step`: with a new summary each time when `activity` is `changing`.
fn tool_started(activity: &str, step: u32) -> AgentEvent {
    let summary = if activity == "changing" {
        format!("generated step {step}")
    } else {
        "generated step".to_owned()
    };
    AgentEvent::ToolStarted {
        step: AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text(&summary),
        },
        tool_use: None,
        subagent: None,
    }
}

async fn report(fixture: &Fixture, event: AgentEvent) {
    let request = AgentReportRequest {
        tmux_socket_path: fixture.server.tmux_socket(),
        report: AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("generated-1".to_owned()).unwrap(),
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
#[ignore = "holds a server for a window on a private display"]
async fn hold_generated_server() {
    let rig = PathBuf::from(std::env::var_os("MIMUX_FRAME_RIG").unwrap());
    let mut fixture = Fixture::start_with(agent_panes, "").await;
    fixture.restored().await;
    report(&fixture, AgentEvent::PromptSubmitted).await;
    fs::write(
        rig.join("rig.json"),
        serde_json::to_vec(&serde_json::json!({
            "port": fixture.server.port(),
            "root": fixture.server.root(),
        }))
        .unwrap(),
    )
    .unwrap();
    let activity = std::env::var("MIMUX_FRAME_RIG_ACTIVITY").ok();
    let waiting = tokio::time::Instant::now();
    let mut step = 0_u32;
    while !rig.join("stop").exists() && waiting.elapsed() < HOLD_MAX {
        step += 1;
        if let Some(event) = activity
            .as_deref()
            .map(|activity| tool_started(activity, step))
        {
            report(&fixture, event).await;
        }
        fixture
            .window
            .during(tokio::time::sleep(Duration::from_millis(250)))
            .await;
    }
}
