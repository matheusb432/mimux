//! The `pwf session` choices a Start offers: a draft that begins as this browser's last started
//! session left them, and what the browser remembers of started sessions.

use std::{fmt, str::FromStr};

use mimux_models::task_session::{
    AgentChoice, AgentModelName, AgentModelNameError, AgentPrompt, TaskSessionChoices,
    TaskSessionEffort, TaskSessionOptions, TaskSessionSnippetId,
};

use crate::shared::browser_storage::BrowserStorageKey;

pub(super) const SESSION_CHOICES_STORAGE_KEY: BrowserStorageKey<RememberedSessionChoices> =
    BrowserStorageKey::new("mimux.tasks.sessionChoices.v1");

/// The model field's recent values this browser keeps for its suggestions.
const MODEL_RECENTS_MAX: usize = 8;
/// The prompt field's recent values this browser keeps for its suggestions.
const PROMPT_RECENTS_MAX: usize = 8;

/// What this browser remembers of started sessions, stored as `key=value` lines; a line it does
/// not know or cannot read is left out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct RememberedSessionChoices {
    /// The last started session's choices but its prompt, which each Start begins from.
    last: TaskSessionChoices,
    /// Most recent first, each once.
    model_recents: Vec<AgentModelName>,
    /// Most recent first, each once.
    prompt_recents: Vec<AgentPrompt>,
}

impl RememberedSessionChoices {
    /// Remembers a started session's choices: its prompt only among the recent prompts.
    pub(super) fn remember(&mut self, choices: &TaskSessionChoices) {
        if let Some(model) = &choices.model {
            remember_recent(&mut self.model_recents, model.clone(), MODEL_RECENTS_MAX);
        }
        if let Some(prompt) = &choices.prompt {
            remember_recent(&mut self.prompt_recents, prompt.clone(), PROMPT_RECENTS_MAX);
        }
        self.last = TaskSessionChoices {
            prompt: None,
            ..choices.clone()
        };
    }

    pub(super) fn model_recents(&self) -> &[AgentModelName] {
        &self.model_recents
    }

    pub(super) fn prompt_recents(&self) -> &[AgentPrompt] {
        &self.prompt_recents
    }
}

/// The first of repeated values, and the first `max` values.
fn kept_recents<T: PartialEq>(values: Vec<T>, max: usize) -> Vec<T> {
    let mut kept = Vec::new();
    for value in values {
        if kept.len() == max {
            break;
        }
        if !kept.contains(&value) {
            kept.push(value);
        }
    }
    kept
}

/// Puts `value` first, dropping its earlier place and the oldest values past `max`.
fn remember_recent<T: PartialEq>(recents: &mut Vec<T>, value: T, max: usize) {
    recents.retain(|kept| *kept != value);
    recents.insert(0, value);
    recents.truncate(max);
}

const SNIPPETS_KEY: &str = "snippets";
const AGENT_KEY: &str = "agent";
const EFFORT_KEY: &str = "effort";
const MODEL_KEY: &str = "model";
const MODEL_RECENT_KEY: &str = "model_recent";
const PROMPT_RECENT_KEY: &str = "prompt_recent";

impl FromStr for RememberedSessionChoices {
    type Err = !;

    fn from_str(stored: &str) -> Result<Self, Self::Err> {
        let mut remembered = Self::default();
        let mut model_recents = Vec::new();
        let mut prompt_recents = Vec::new();
        for (key, value) in stored.lines().filter_map(|line| line.split_once('=')) {
            match key {
                SNIPPETS_KEY => {
                    remembered.last.snippets = value
                        .split(',')
                        .filter_map(|id| TaskSessionSnippetId::try_new(id.to_owned()).ok())
                        .collect();
                }
                AGENT_KEY => remembered.last.agent = value.parse().ok(),
                EFFORT_KEY => remembered.last.effort = value.parse().ok(),
                MODEL_KEY => remembered.last.model = AgentModelName::try_new(value.to_owned()).ok(),
                MODEL_RECENT_KEY => model_recents.extend(AgentModelName::try_new(value.to_owned())),
                PROMPT_RECENT_KEY => prompt_recents.extend(AgentPrompt::try_new(value.to_owned())),
                _ => {}
            }
        }
        remembered.model_recents = kept_recents(model_recents, MODEL_RECENTS_MAX);
        remembered.prompt_recents = kept_recents(prompt_recents, PROMPT_RECENTS_MAX);
        Ok(remembered)
    }
}

impl fmt::Display for RememberedSessionChoices {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let last = &self.last;
        if !last.snippets.is_empty() {
            let snippets = last
                .snippets
                .iter()
                .map(TaskSessionSnippetId::as_str)
                .collect::<Vec<_>>()
                .join(",");
            writeln!(formatter, "{SNIPPETS_KEY}={snippets}")?;
        }
        if let Some(agent) = &last.agent {
            writeln!(formatter, "{AGENT_KEY}={agent}")?;
        }
        if let Some(effort) = last.effort {
            writeln!(formatter, "{EFFORT_KEY}={effort}")?;
        }
        if let Some(model) = &last.model {
            writeln!(formatter, "{MODEL_KEY}={}", model.as_str())?;
        }
        for model in &self.model_recents {
            writeln!(formatter, "{MODEL_RECENT_KEY}={}", model.as_str())?;
        }
        for prompt in &self.prompt_recents {
            writeln!(formatter, "{PROMPT_RECENT_KEY}={}", prompt.as_str())?;
        }
        Ok(())
    }
}

/// The choices being made for one Start, with the model and prompt as typed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct SessionChoicesDraft {
    /// In pwf's order.
    snippets: Vec<TaskSessionSnippetId>,
    pub(super) agent: Option<AgentChoice>,
    pub(super) effort: Option<TaskSessionEffort>,
    pub(super) model: String,
    pub(super) prompt: String,
}

impl SessionChoicesDraft {
    /// Begins as the last started session left the choices, with an empty prompt.
    pub(super) fn from_remembered(remembered: &RememberedSessionChoices) -> Self {
        let last = &remembered.last;
        Self {
            snippets: last.snippets.clone(),
            agent: last.agent.clone(),
            effort: last.effort,
            model: last
                .model
                .as_ref()
                .map_or_else(String::new, |model| model.as_str().to_owned()),
            prompt: String::new(),
        }
    }

    /// Drops the snippets, agent, and effort that pwf no longer offers.
    pub(super) fn retain_offered(&mut self, options: &TaskSessionOptions) {
        options.retain_offered(&mut self.snippets, &mut self.agent, &mut self.effort);
    }

    pub(super) fn has_snippet(&self, id: &TaskSessionSnippetId) -> bool {
        self.snippets.contains(id)
    }

    /// Turns the snippet `id` on or off, keeping the snippets in the order pwf offers them.
    pub(super) fn toggle_snippet(
        &mut self,
        id: &TaskSessionSnippetId,
        options: &TaskSessionOptions,
    ) {
        let on = !self.has_snippet(id);
        let chosen = std::mem::take(&mut self.snippets);
        self.snippets = options
            .snippets
            .iter()
            .map(|offered| &offered.id)
            .filter(|offered| {
                if *offered == id {
                    on
                } else {
                    chosen.contains(offered)
                }
            })
            .cloned()
            .collect();
    }

    /// The typed model, when it names one; `None` for a blank or unreadable field.
    pub(super) fn model_name(&self) -> Option<AgentModelName> {
        AgentModelName::try_new(self.model.trim().to_owned()).ok()
    }

    /// The choices a command passes.
    ///
    /// # Errors
    ///
    /// Returns why a typed model or prompt cannot go on a command line, such as a model starting
    /// with `-`.
    pub(super) fn choices(&self) -> Result<TaskSessionChoices, SessionChoicesError> {
        let model = match self.model.trim() {
            "" => None,
            model => Some(
                AgentModelName::try_new(model.to_owned()).map_err(SessionChoicesError::Model)?,
            ),
        };
        let prompt = match self.prompt.trim() {
            "" => None,
            prompt => Some(
                AgentPrompt::try_new(prompt.to_owned())
                    .map_err(|_| SessionChoicesError::PromptNotOneLine)?,
            ),
        };
        Ok(TaskSessionChoices {
            agent: self.agent.clone(),
            snippets: self.snippets.clone(),
            prompt,
            model,
            effort: self.effort,
        })
    }
}

/// Why the typed choices make no command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SessionChoicesError {
    Model(AgentModelNameError),
    PromptNotOneLine,
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::AgentHarness,
        task_session::{
            AgentAccountName, TaskSessionAgent, TaskSessionDefaults, TaskSessionSnippet,
        },
    };

    use super::*;

    fn snippet(id: &str) -> TaskSessionSnippetId {
        TaskSessionSnippetId::try_new(id.to_owned()).unwrap()
    }

    fn model(name: &str) -> AgentModelName {
        AgentModelName::try_new(name.to_owned()).unwrap()
    }

    fn prompt(text: &str) -> AgentPrompt {
        AgentPrompt::try_new(text.to_owned()).unwrap()
    }

    fn claude(account: Option<&str>) -> AgentChoice {
        AgentChoice {
            harness: AgentHarness::ClaudeCode,
            account: account.map(|account| AgentAccountName::try_new(account.to_owned()).unwrap()),
        }
    }

    /// The worktree snippet, then `tdd` and `review`; Claude with the account `alt`.
    fn options() -> TaskSessionOptions {
        let offered = |id: &str| TaskSessionSnippet {
            id: snippet(id),
            text: Some(format!("{id} text")),
        };
        TaskSessionOptions {
            snippets: vec![
                TaskSessionSnippet {
                    id: TaskSessionSnippetId::worktree(),
                    text: None,
                },
                offered("tdd"),
                offered("review"),
            ],
            agents: vec![TaskSessionAgent {
                harness: AgentHarness::ClaudeCode,
                accounts: vec![AgentAccountName::try_new("alt".to_owned()).unwrap()],
            }],
            efforts: TaskSessionEffort::ALL.to_vec(),
            defaults: TaskSessionDefaults {
                agent: claude(None),
                model: None,
                effort: TaskSessionEffort::High,
                model_efforts: Vec::new(),
                effort_fallback: TaskSessionEffort::High,
            },
        }
    }

    fn started(choices: &TaskSessionChoices) -> RememberedSessionChoices {
        let mut remembered = RememberedSessionChoices::default();
        remembered.remember(choices);
        remembered
    }

    #[test]
    fn a_device_with_a_passcode_forgets_the_remembered_prompts() {
        assert!(
            crate::views::connections::device_lock::passcode_marker::reveals_workspace(
                SESSION_CHOICES_STORAGE_KEY.name()
            )
        );
    }

    #[test]
    fn a_start_begins_as_the_last_started_session_left_its_choices_without_its_prompt() {
        let remembered = started(&TaskSessionChoices {
            agent: Some(claude(Some("alt"))),
            snippets: vec![TaskSessionSnippetId::worktree()],
            prompt: Some(prompt("Start with the tests")),
            model: Some(model("opus")),
            effort: Some(TaskSessionEffort::Max),
        });

        let draft = SessionChoicesDraft::from_remembered(&remembered);

        assert_eq!(
            draft.choices(),
            Ok(TaskSessionChoices {
                agent: Some(claude(Some("alt"))),
                snippets: vec![TaskSessionSnippetId::worktree()],
                prompt: None,
                model: Some(model("opus")),
                effort: Some(TaskSessionEffort::Max),
            })
        );
        assert_eq!(
            remembered.prompt_recents(),
            [prompt("Start with the tests")]
        );
    }

    #[test]
    fn remembered_choices_survive_storage_and_unreadable_lines_are_left_out() {
        let mut remembered = started(&TaskSessionChoices {
            agent: Some(claude(Some("alt"))),
            snippets: vec![TaskSessionSnippetId::worktree(), snippet("tdd")],
            prompt: Some(prompt("Review it")),
            model: Some(model("sonnet")),
            effort: Some(TaskSessionEffort::Xhigh),
        });
        remembered.remember(&TaskSessionChoices {
            model: Some(model("opus")),
            ..TaskSessionChoices::default()
        });

        assert_eq!(remembered.to_string().parse(), Ok(remembered.clone()));
        assert_eq!(remembered.model_recents(), [model("opus"), model("sonnet")]);

        let repaired: RememberedSessionChoices =
            "agent=gemini\neffort=huge\nmodel=-x\nsnippets=w,a b,tdd\ncolor=red\nno line\n"
                .parse()
                .unwrap();
        assert_eq!(
            SessionChoicesDraft::from_remembered(&repaired).choices(),
            Ok(TaskSessionChoices {
                snippets: vec![TaskSessionSnippetId::worktree(), snippet("tdd")],
                ..TaskSessionChoices::default()
            })
        );
    }

    #[test]
    fn recent_values_keep_each_once_most_recent_first_within_their_bound() {
        let mut remembered = RememberedSessionChoices::default();
        for number in 0..=MODEL_RECENTS_MAX {
            remembered.remember(&TaskSessionChoices {
                model: Some(model(&format!("model-{number}"))),
                ..TaskSessionChoices::default()
            });
        }
        remembered.remember(&TaskSessionChoices {
            model: Some(model("model-3")),
            ..TaskSessionChoices::default()
        });

        let recents = remembered.model_recents();
        assert_eq!(recents.len(), MODEL_RECENTS_MAX);
        assert_eq!(recents.first(), Some(&model("model-3")));
        assert_eq!(
            recents
                .iter()
                .filter(|recent| **recent == model("model-3"))
                .count(),
            1
        );
        assert!(!recents.contains(&model("model-0")));
    }

    #[test]
    fn snippets_turn_on_in_pwfs_order_and_choices_pwf_no_longer_offers_drop() {
        let options = options();
        let mut draft = SessionChoicesDraft::default();

        draft.toggle_snippet(&snippet("review"), &options);
        draft.toggle_snippet(&TaskSessionSnippetId::worktree(), &options);
        assert_eq!(
            draft.choices().unwrap().snippets,
            [TaskSessionSnippetId::worktree(), snippet("review")]
        );
        draft.toggle_snippet(&snippet("review"), &options);
        assert_eq!(
            draft.choices().unwrap().snippets,
            [TaskSessionSnippetId::worktree()]
        );

        let mut stale = SessionChoicesDraft::from_remembered(&started(&TaskSessionChoices {
            agent: Some(claude(Some("gone"))),
            snippets: vec![snippet("removed"), snippet("tdd")],
            ..TaskSessionChoices::default()
        }));
        stale.retain_offered(&options);
        assert_eq!(
            stale.choices(),
            Ok(TaskSessionChoices {
                snippets: vec![snippet("tdd")],
                ..TaskSessionChoices::default()
            })
        );
    }

    #[test]
    fn a_typed_model_or_prompt_the_command_line_cannot_carry_makes_no_command() {
        let draft = SessionChoicesDraft {
            model: "  opus ".to_owned(),
            prompt: "  ".to_owned(),
            ..SessionChoicesDraft::default()
        };
        assert_eq!(
            draft.choices(),
            Ok(TaskSessionChoices {
                model: Some(model("opus")),
                ..TaskSessionChoices::default()
            })
        );

        let dash = SessionChoicesDraft {
            model: "--dangerously-skip-permissions".to_owned(),
            ..SessionChoicesDraft::default()
        };
        assert_eq!(
            dash.choices(),
            Err(SessionChoicesError::Model(AgentModelNameError::LeadingDash))
        );
        assert_eq!(dash.model_name(), None);

        let tab = SessionChoicesDraft {
            prompt: "a\tb".to_owned(),
            ..SessionChoicesDraft::default()
        };
        assert_eq!(tab.choices(), Err(SessionChoicesError::PromptNotOneLine));
    }
}
