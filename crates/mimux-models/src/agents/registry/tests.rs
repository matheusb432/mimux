//! Fixtures shared by the registry's tests: reports, events, observations, and stored threads.

use super::*;
use crate::agents::{
    AgentAnswer, AgentCacheTtl, AgentContextTokens, AgentContextUse, AgentConversationId,
    AgentFailure, AgentHarness, AgentPromptCache, AgentQuestion, AgentQuestions, AgentSubagent,
    AgentSubagentId, AgentSubagentIds, AgentSubagentStop, AgentSubagentType, AgentText,
    AgentTurnQuestion,
};

fn thread(raw: &str) -> AgentThreadKey {
    AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new(raw.to_owned()).unwrap(),
    }
}

fn host() -> AgentHostName {
    AgentHostName::try_new("tower".to_owned()).unwrap()
}

fn at(micros: i64) -> AgentTime {
    AgentTime::from_unix_micros(micros)
}

fn started() -> AgentEvent {
    AgentEvent::SessionStarted(AgentSessionStartSource::Other)
}

fn ended() -> AgentEvent {
    AgentEvent::SessionEnded(AgentSessionEndReason::Other)
}

fn text(raw: &str) -> AgentText {
    AgentText::from_text(raw).unwrap()
}

fn step(tool: &str, summary: &str) -> AgentStep {
    AgentStep {
        tool: AgentToolName::from_text(tool).unwrap(),
        summary: AgentText::from_text(summary),
    }
}

fn tool_use(raw: &str) -> Option<AgentToolUseId> {
    AgentToolUseId::try_new(raw.to_owned()).ok()
}

fn report_in(raw: &str, pane: u32, at: i64, event: AgentEvent) -> AgentReport {
    AgentReport {
        thread: thread(raw),
        pane: TerminalPaneId::new(pane),
        observed_at: AgentTime::from_unix_micros(at),
        tasks: AgentTaskIds::default(),
        claude_home: None,
        working_directory: None,
        event,
    }
}

fn stopped() -> AgentEvent {
    AgentEvent::TurnStopped {
        background_subagents: None,
        message: None,
    }
}

fn measured(context: AgentContextUse) -> AgentEvent {
    AgentEvent::StatusMeasured(AgentStatusLine {
        context: Some(context),
        ..AgentStatusLine::default()
    })
}

fn report(at: i64, event: AgentEvent) -> AgentReport {
    report_in("main", 1, at, event)
}

fn codex(mut report: AgentReport) -> AgentReport {
    report.thread.harness = AgentHarness::Codex;
    report
}

/// The ended threads a drain returns, by conversation, with their end.
fn drained_ends(registry: &mut AgentRegistry) -> Vec<(String, AgentThreadEnd)> {
    let mut ends: Vec<_> = registry
        .take_dirty(&host())
        .into_iter()
        .filter_map(|thread| Some((thread.key.conversation.to_string(), thread.ended?)))
        .collect();
    ends.sort_by(|left, right| left.0.cmp(&right.0));
    ends
}

fn observe(registry: &mut AgentRegistry, panes: &[(u32, &str, &str)]) -> bool {
    let panes: Vec<_> = panes
        .iter()
        .map(|(pane, session, process)| AgentPaneObservation {
            pane: TerminalPaneId::new(*pane),
            session: SessionName::try_new((*session).to_owned()).unwrap(),
            foreground: TerminalForeground::from_process_name(process),
            codex_action_required: false,
        })
        .collect();
    registry.observe_panes(&panes, at(1000))
}

fn activity(registry: &AgentRegistry) -> AgentActivity {
    registry.agents[&thread("main")].activity.clone()
}

fn questions() -> AgentQuestions {
    AgentQuestions::try_new(vec![
        AgentQuestion::try_new(None, text("Which?"), false, vec![text("Red"), text("Blue")])
            .unwrap(),
    ])
    .unwrap()
}

fn tool_started(id: &str, tool: &str, by: Option<&str>) -> AgentEvent {
    AgentEvent::ToolStarted {
        step: step(tool, id),
        tool_use: tool_use(id),
        subagent: by.map(untyped),
    }
}

fn tool_finished(id: &str, by: Option<&str>) -> AgentEvent {
    AgentEvent::ToolFinished {
        tool_use: tool_use(id),
        interrupted: false,
        subagent: by.map(untyped),
    }
}

fn subagent(raw: &str) -> AgentSubagentId {
    AgentSubagentId::try_new(raw.to_owned()).unwrap()
}

/// A subagent whose hooks name no type.
fn untyped(raw: &str) -> AgentSubagent {
    AgentSubagent {
        id: subagent(raw),
        agent_type: None,
    }
}

fn typed(raw: &str, agent_type: &str) -> AgentSubagent {
    AgentSubagent {
        id: subagent(raw),
        agent_type: AgentSubagentType::from_text(agent_type),
    }
}

/// The agent as clients see it, once a pane inspection named its session.
fn status(registry: &mut AgentRegistry) -> AgentStatus {
    observe(registry, &[(1, "alpha", "claude")]);
    registry.statuses().into_vec().remove(0)
}

/// A thread of `owner`'s with every durable field set, as a store holds it.
fn stored_thread(owner: &str) -> AgentThread {
    let id = |raw: &str| subagent(raw);
    AgentThread {
        key: thread("main"),
        owner: AgentHostName::try_new(owner.to_owned()).unwrap(),
        version: AgentThreadVersion {
            owner_epoch: AgentOwnerEpoch::new(2),
            activity_revision: AgentActivityRevision::new(9),
        },
        session: SessionName::try_new("orchard".to_owned()).ok(),
        pane: TerminalPaneId::new(4),
        working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
        claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
        title: Some(text("Plan the raised bed")),
        tasks: AgentTaskIds::try_new(vec![AgentTaskId::try_new("MUX-1".to_owned()).unwrap()])
            .unwrap(),
        activity: AgentActivity::Errored(AgentFailure {
            kind: text("overloaded"),
            message: Some(text("API Error: 529")),
        }),
        typed_answer: None,
        turn_started_at: Some(at(3)),
        activity_changed_at: at(5),
        reported_at: at(6),
        context: AgentContextUse::try_new(40).ok(),
        context_tokens: Some(AgentContextTokens::new(150_000)),
        subagents: AgentSubagents::new(
            [typed("survey", "Explore")],
            [AgentSubagentStop {
                id: id("lint"),
                at: at(5),
            }],
            Some(at(4)),
        ),
        first_seen_at: at(1),
        ended: None,
    }
}

mod deadlines;
mod panes;
mod questions;
mod restore;
mod status;
mod sync;
mod turns;
