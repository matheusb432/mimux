//! The choices `pwf session` accepts, and what a session that leaves them out uses, as
//! `pwf session-options` reports them.

use crate::{
    agents::AgentHarness,
    task_session::{
        AgentAccountName, AgentChoice, AgentModelName, TaskSessionEffort, TaskSessionSnippetId,
    },
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionOptions {
    /// In pwf's order: `w` first, then the configured snippets by ID.
    pub snippets: Vec<TaskSessionSnippet>,
    /// In pwf's order, each with its accounts by name.
    pub agents: Vec<TaskSessionAgent>,
    /// From least to most effort.
    pub efforts: Vec<TaskSessionEffort>,
    pub defaults: TaskSessionDefaults,
}

/// A context snippet `pwf session --with` adds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionSnippet {
    pub id: TaskSessionSnippetId,
    /// What the snippet adds to the prompt; `None` for a built-in snippet such as `w`.
    pub text: Option<String>,
}

/// An agent `pwf session --agent` runs, and the accounts it runs it through.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionAgent {
    pub harness: AgentHarness,
    pub accounts: Vec<AgentAccountName>,
}

/// What a session given no agent, model, or effort uses.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionDefaults {
    /// Given no `--agent`. Naming the agent alone runs it without this account.
    pub agent: AgentChoice,
    /// `agent`'s model given no `--model`; `None` leaves the model to the agent. Another agent
    /// given no `--model` uses its own.
    pub model: Option<AgentModelName>,
    /// `model`'s effort given no `--effort`.
    pub effort: TaskSessionEffort,
    /// The effort of another model given no `--effort`, by model name; a model without an entry
    /// uses `effort_fallback`.
    pub model_efforts: Vec<TaskSessionModelEffort>,
    pub effort_fallback: TaskSessionEffort,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskSessionModelEffort {
    pub model: AgentModelName,
    pub effort: TaskSessionEffort,
}
