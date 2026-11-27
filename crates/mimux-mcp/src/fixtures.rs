//! Values several tools' tests build.

use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentStatus,
        AgentThreadKey, AgentTime,
    },
    terminal_activity::TerminalPaneId,
};

/// The doc that the parameter `field` of a tool's `Parameters` carries in its schema.
pub(crate) fn field_doc<Parameters: schemars::JsonSchema>(field: &str) -> String {
    let schema = schemars::schema_for!(Parameters);
    schema.as_value()["properties"][field]["description"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A Claude Code agent at revision 7 that reports nothing beyond its activity.
pub(crate) fn agent(
    conversation: &str,
    session: &str,
    pane: u32,
    activity: AgentActivity,
) -> AgentStatus {
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        },
        session: SessionName::try_new(session.to_owned()).unwrap(),
        pane: TerminalPaneId::new(pane),
        activity,
        activity_revision: AgentActivityRevision::new(7),
        step: None,
        turn_started_at: None,
        activity_changed_at: AgentTime::from_unix_micros(0),
        context: None,
        tasks: Vec::new(),
        running_tool: None,
        answering: false,
        live_subagents: 0,
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}
