//! The choices `pwf session` accepts and what a session uses for each one it leaves out, which
//! `pwf session-options`, the session dispatcher, and mimux's task picker offer alike.

use std::iter;

use crate::{
    session::{
        Agent, AgentAccountName, AgentModel, AgentSelection, PushedPrompt, SessionEffort,
        SessionSnippetId,
    },
    settings::SessionSettings,
};

/// What one session sets besides its tasks; an absent choice leaves the session settings'
/// default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionChoices {
    pub agent: Option<AgentSelection>,
    pub model: Option<AgentModel>,
    pub effort: Option<SessionEffort>,
    /// In the order the session appends them.
    pub snippets: Vec<SessionSnippetId>,
    pub pushed_prompt: Option<PushedPrompt>,
}

/// The choices a session offers under the user's session settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
    settings: SessionSettings,
}

/// A snippet a session can append.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSnippetOption<'a> {
    /// The built-in snippet that starts the session in its Git worktree.
    Worktree,
    Configured {
        id: &'a SessionSnippetId,
        text: &'a PushedPrompt,
    },
}

impl<'a> SessionSnippetOption<'a> {
    #[must_use]
    pub fn id(self) -> &'a str {
        match self {
            Self::Worktree => SessionSnippetId::WORKTREE,
            Self::Configured { id, .. } => id.as_ref(),
        }
    }
}

/// An agent and the accounts configured for it, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionAgentOption<'a> {
    pub agent: Agent,
    pub accounts: Vec<&'a AgentAccountName>,
}

/// What a session runs with once the settings fill in the choices it leaves out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSessionChoices {
    pub agent: Agent,
    pub account: Option<AgentAccountName>,
    /// Absent leaves the model to the agent's live configuration.
    pub model: Option<AgentModel>,
    pub effort: SessionEffort,
}

impl SessionOptions {
    #[must_use]
    pub const fn new(settings: SessionSettings) -> Self {
        Self { settings }
    }

    #[must_use]
    pub const fn settings(&self) -> &SessionSettings {
        &self.settings
    }

    /// The worktree snippet, then the configured ones by ID.
    pub fn snippets(&self) -> impl Iterator<Item = SessionSnippetOption<'_>> {
        iter::once(SessionSnippetOption::Worktree).chain(
            self.settings
                .snippets()
                .iter()
                .map(|(id, text)| SessionSnippetOption::Configured { id, text }),
        )
    }

    pub fn agents(&self) -> impl Iterator<Item = SessionAgentOption<'_>> {
        Agent::ALL.into_iter().map(|agent| SessionAgentOption {
            agent,
            accounts: self.settings.accounts().names(agent).collect(),
        })
    }

    /// Each agent alone, then through each of its accounts, agent by agent.
    pub fn agent_selections(&self) -> impl Iterator<Item = AgentSelection> + '_ {
        self.agents().flat_map(|option| {
            iter::once(AgentSelection::from(option.agent)).chain(option.accounts.into_iter().map(
                move |account| AgentSelection {
                    agent: option.agent,
                    account: Some(account.clone()),
                },
            ))
        })
    }

    /// Fills in what `choices` leave out as planning does: the agent and its account, then the
    /// model, whose default belongs to the configured agent, then the effort for that model.
    #[must_use]
    pub fn resolve(&self, choices: &SessionChoices) -> ResolvedSessionChoices {
        let (agent, account) = match &choices.agent {
            Some(selection) => (selection.agent, selection.account.clone()),
            None => (
                self.settings.agent(),
                self.settings.account().map(|account| account.name.clone()),
            ),
        };
        let model = choices
            .model
            .clone()
            .or_else(|| self.settings.model_for_agent(agent));
        let effort = choices
            .effort
            .unwrap_or_else(|| self.settings.effort_for_model(model.as_ref()));
        ResolvedSessionChoices {
            agent,
            account,
            model,
            effort,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{SessionChoices, SessionOptions, SessionSnippetOption};
    use crate::{
        session::{Agent, AgentSelection, SessionEffort},
        settings::{AgentAccounts, SessionSettings},
    };

    fn configured() -> SessionOptions {
        let accounts = AgentAccounts::new(
            BTreeMap::from([
                ("work".parse().unwrap(), "claude-work".parse().unwrap()),
                ("alt".parse().unwrap(), "claude-alt".parse().unwrap()),
            ]),
            BTreeMap::new(),
        );
        let account = accounts.get(Agent::Claude, &"alt".parse().unwrap());
        SessionOptions::new(
            SessionSettings::new(
                Agent::Claude,
                Some("opus".parse().unwrap()),
                SessionEffort::High,
            )
            .with_model_efforts(BTreeMap::from([
                ("opus".parse().unwrap(), SessionEffort::XHigh),
                ("fable".parse().unwrap(), SessionEffort::Medium),
            ]))
            .with_snippets(BTreeMap::from([
                ("sub".parse().unwrap(), "use subagents.".parse().unwrap()),
                ("g".parse().unwrap(), "grill me.".parse().unwrap()),
            ]))
            .with_accounts(accounts, account),
        )
    }

    #[test]
    fn the_worktree_snippet_comes_first_then_the_configured_ones_by_id() {
        let options = configured();

        let snippets = options.snippets().collect::<Vec<_>>();

        assert_eq!(snippets[0], SessionSnippetOption::Worktree);
        assert_eq!(
            snippets
                .iter()
                .map(|snippet| snippet.id())
                .collect::<Vec<_>>(),
            ["w", "g", "sub"]
        );
    }

    #[test]
    fn agent_selections_list_each_agent_alone_then_through_its_accounts() {
        let options = configured();

        assert_eq!(
            options
                .agent_selections()
                .map(|selection| selection.to_string())
                .collect::<Vec<_>>(),
            ["claude", "claude:alt", "claude:work", "codex"]
        );
    }

    #[test]
    fn resolving_fills_the_agent_then_its_model_then_that_models_effort() {
        let options = configured();
        let resolve = |choices: SessionChoices| {
            let resolved = options.resolve(&choices);
            (
                AgentSelection {
                    agent: resolved.agent,
                    account: resolved.account,
                }
                .to_string(),
                resolved.model.map(|model| model.to_string()),
                resolved.effort,
            )
        };

        assert_eq!(
            resolve(SessionChoices::default()),
            (
                "claude:alt".into(),
                Some("opus".into()),
                SessionEffort::XHigh
            )
        );
        assert_eq!(
            resolve(SessionChoices {
                model: Some("fable".parse().unwrap()),
                ..SessionChoices::default()
            }),
            (
                "claude:alt".into(),
                Some("fable".into()),
                SessionEffort::Medium
            )
        );
        assert_eq!(
            resolve(SessionChoices {
                agent: Some("codex".parse().unwrap()),
                ..SessionChoices::default()
            }),
            ("codex".into(), None, SessionEffort::High)
        );
        assert_eq!(
            resolve(SessionChoices {
                agent: Some("claude".parse().unwrap()),
                effort: Some(SessionEffort::Low),
                ..SessionChoices::default()
            }),
            ("claude".into(), Some("opus".into()), SessionEffort::Low)
        );
    }
}
