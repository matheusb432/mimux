//! The choices `pwf session` accepts, and what a session that leaves them out uses, as
//! `pwf session-options` reports them.

use std::iter;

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

impl TaskSessionOptions {
    /// The agent choices in order: pwf's default, then each agent alone and through each of its
    /// accounts, in pwf's order.
    #[must_use]
    pub fn agent_entries(&self) -> Vec<Option<AgentChoice>> {
        iter::once(None)
            .chain(self.agents.iter().flat_map(|agent| {
                iter::once(None)
                    .chain(agent.accounts.iter().cloned().map(Some))
                    .map(|account| {
                        Some(AgentChoice {
                            harness: agent.harness,
                            account,
                        })
                    })
            }))
            .collect()
    }

    /// The effort choices in order: pwf's default, then each effort pwf offers.
    #[must_use]
    pub fn effort_entries(&self) -> Vec<Option<TaskSessionEffort>> {
        iter::once(None)
            .chain(self.efforts.iter().copied().map(Some))
            .collect()
    }

    /// Drops from a choice the snippets, agent, and effort that pwf no longer offers, such as a
    /// removed snippet or account.
    pub fn retain_offered(
        &self,
        snippets: &mut Vec<TaskSessionSnippetId>,
        agent: &mut Option<AgentChoice>,
        effort: &mut Option<TaskSessionEffort>,
    ) {
        snippets.retain(|snippet| self.snippets.iter().any(|offered| offered.id == *snippet));
        if !self.agent_entries().contains(agent) {
            *agent = None;
        }
        if effort.is_some_and(|effort| !self.efforts.contains(&effort)) {
            *effort = None;
        }
    }
}

impl TaskSessionDefaults {
    /// The model a session running `agent`, or pwf's default agent for `None`, uses given no
    /// `--model`: [`Self::model`] for the default agent with any account, and `None`, the
    /// agent's own, for another agent.
    #[must_use]
    pub fn model_for(&self, agent: Option<&AgentChoice>) -> Option<&AgentModelName> {
        let harness = agent.map_or(self.agent.harness, |agent| agent.harness);
        (harness == self.agent.harness)
            .then_some(self.model.as_ref())
            .flatten()
    }

    /// The effort a session running `model`, or the agent's own model for `None`, uses given
    /// no `--effort`.
    #[must_use]
    pub fn effort_for(&self, model: Option<&AgentModelName>) -> TaskSessionEffort {
        if model.is_some() && model == self.model.as_ref() {
            return self.effort;
        }
        model
            .and_then(|model| {
                self.model_efforts
                    .iter()
                    .find(|entry| entry.model == *model)
            })
            .map_or(self.effort_fallback, |entry| entry.effort)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task_session::AgentAccountName;

    fn model(name: &str) -> AgentModelName {
        AgentModelName::try_new(name.to_owned()).unwrap()
    }

    fn snippet(id: &str) -> TaskSessionSnippetId {
        TaskSessionSnippetId::try_new(id.to_owned()).unwrap()
    }

    fn agent(harness: AgentHarness, account: Option<&str>) -> AgentChoice {
        AgentChoice {
            harness,
            account: account.map(|account| AgentAccountName::try_new(account.to_owned()).unwrap()),
        }
    }

    /// Claude with the account `alt` and Codex without accounts; Claude on `opus` by default.
    fn options() -> TaskSessionOptions {
        TaskSessionOptions {
            snippets: vec![
                TaskSessionSnippet {
                    id: TaskSessionSnippetId::worktree(),
                    text: None,
                },
                TaskSessionSnippet {
                    id: snippet("tdd"),
                    text: Some("Use TDD.".to_owned()),
                },
            ],
            agents: vec![
                TaskSessionAgent {
                    harness: AgentHarness::ClaudeCode,
                    accounts: vec![AgentAccountName::try_new("alt".to_owned()).unwrap()],
                },
                TaskSessionAgent {
                    harness: AgentHarness::Codex,
                    accounts: Vec::new(),
                },
            ],
            efforts: vec![TaskSessionEffort::Low, TaskSessionEffort::High],
            defaults: TaskSessionDefaults {
                agent: agent(AgentHarness::ClaudeCode, None),
                model: Some(model("opus")),
                effort: TaskSessionEffort::Xhigh,
                model_efforts: vec![TaskSessionModelEffort {
                    model: model("sonnet"),
                    effort: TaskSessionEffort::Medium,
                }],
                effort_fallback: TaskSessionEffort::High,
            },
        }
    }

    #[test]
    fn entries_start_at_pwfs_default_then_follow_pwfs_order() {
        let options = options();

        assert_eq!(
            options.agent_entries(),
            [
                None,
                Some(agent(AgentHarness::ClaudeCode, None)),
                Some(agent(AgentHarness::ClaudeCode, Some("alt"))),
                Some(agent(AgentHarness::Codex, None)),
            ]
        );
        assert_eq!(
            options.effort_entries(),
            [
                None,
                Some(TaskSessionEffort::Low),
                Some(TaskSessionEffort::High)
            ]
        );
    }

    #[test]
    fn choices_pwf_no_longer_offers_fall_back_to_its_defaults() {
        let options = options();
        let mut snippets = vec![snippet("gone"), TaskSessionSnippetId::worktree()];
        let mut agent_choice = Some(agent(AgentHarness::Codex, Some("work")));
        let mut effort = Some(TaskSessionEffort::Max);

        options.retain_offered(&mut snippets, &mut agent_choice, &mut effort);

        assert_eq!(snippets, [TaskSessionSnippetId::worktree()]);
        assert_eq!(agent_choice, None);
        assert_eq!(effort, None);

        let mut offered_agent = Some(agent(AgentHarness::ClaudeCode, Some("alt")));
        let mut offered_effort = Some(TaskSessionEffort::Low);
        options.retain_offered(&mut snippets, &mut offered_agent, &mut offered_effort);
        assert_eq!(
            offered_agent,
            Some(agent(AgentHarness::ClaudeCode, Some("alt")))
        );
        assert_eq!(offered_effort, Some(TaskSessionEffort::Low));
    }

    #[test]
    fn the_default_model_follows_the_default_agent_through_any_of_its_accounts() {
        let defaults = options().defaults;

        assert_eq!(defaults.model_for(None), Some(&model("opus")));
        assert_eq!(
            defaults.model_for(Some(&agent(AgentHarness::ClaudeCode, Some("alt")))),
            Some(&model("opus"))
        );
        assert_eq!(
            defaults.model_for(Some(&agent(AgentHarness::Codex, None))),
            None
        );
    }

    #[test]
    fn the_default_effort_follows_the_model() {
        let defaults = options().defaults;

        assert_eq!(
            defaults.effort_for(Some(&model("opus"))),
            TaskSessionEffort::Xhigh
        );
        assert_eq!(
            defaults.effort_for(Some(&model("sonnet"))),
            TaskSessionEffort::Medium
        );
        assert_eq!(
            defaults.effort_for(Some(&model("haiku"))),
            TaskSessionEffort::High
        );
        assert_eq!(defaults.effort_for(None), TaskSessionEffort::High);
    }
}
