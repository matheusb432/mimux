//! The `pwf session` options the picker holds and remembers: how its agent and effort chips cycle
//! through what pwf offers, and the recent values its model and prompt fields walk.

use std::iter;

use mimux_models::task_session::{
    AgentChoice, AgentModelName, AgentPrompt, TaskSessionEffort, TaskSessionOptions,
    TaskSessionSnippetId,
};

use super::{TASK_PICKER_MODEL_RECENTS_MAX, TASK_PICKER_PROMPT_RECENTS_MAX};

/// What the picker remembers between openings and launches.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskPickerState {
    /// The options of the last started dispatch, whatever its project, which every opening
    /// starts from.
    pub last_dispatch: TaskPickerChoices,
    pub model_recents: TaskPickerRecents<AgentModelName, TASK_PICKER_MODEL_RECENTS_MAX>,
    pub prompt_recents: TaskPickerRecents<AgentPrompt, TASK_PICKER_PROMPT_RECENTS_MAX>,
}

/// The options one dispatch passed; an absent one left pwf's default.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TaskPickerChoices {
    /// In pwf's order.
    pub snippets: Vec<TaskSessionSnippetId>,
    pub agent: Option<AgentChoice>,
    pub effort: Option<TaskSessionEffort>,
    pub model: Option<AgentModelName>,
}

impl TaskPickerChoices {
    /// Drops the snippets, agent, and effort that pwf no longer offers.
    pub(super) fn retain_offered(&mut self, options: &TaskSessionOptions) {
        retain_offered(
            options,
            &mut self.snippets,
            &mut self.agent,
            &mut self.effort,
        );
    }
}

/// Drops from a choice the snippets, agent, and effort that pwf no longer offers, such as a
/// removed snippet or account.
pub(super) fn retain_offered(
    options: &TaskSessionOptions,
    snippets: &mut Vec<TaskSessionSnippetId>,
    agent: &mut Option<AgentChoice>,
    effort: &mut Option<TaskSessionEffort>,
) {
    snippets.retain(|snippet| {
        options
            .snippets
            .iter()
            .any(|offered| offered.id == *snippet)
    });
    if !agent_entries(options).contains(agent) {
        *agent = None;
    }
    if effort.is_some_and(|effort| !options.efforts.contains(&effort)) {
        *effort = None;
    }
}

/// The agent chip's entries in order: pwf's default, then each agent alone and through each of
/// its accounts, in pwf's order.
pub(super) fn agent_entries(options: &TaskSessionOptions) -> Vec<Option<AgentChoice>> {
    iter::once(None)
        .chain(options.agents.iter().flat_map(|agent| {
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

/// The effort chip's entries in order: pwf's default, then each effort pwf offers.
pub(super) fn effort_entries(options: &TaskSessionOptions) -> Vec<Option<TaskSessionEffort>> {
    iter::once(None)
        .chain(options.efforts.iter().copied().map(Some))
        .collect()
}

/// The entry after `current`, or before it, wrapping around; an unlisted `current` counts as the
/// first entry.
pub(super) fn cycle<T: Clone + PartialEq>(entries: &[T], current: &T, forward: bool) -> Option<T> {
    let count = entries.len();
    if count == 0 {
        return None;
    }
    let position = entries
        .iter()
        .position(|entry| entry == current)
        .unwrap_or(0);
    let next = if forward {
        (position + 1) % count
    } else {
        (position + count - 1) % count
    };
    entries.get(next).cloned()
}

/// A field's values at started dispatches, most recent first: each once, at most `MAX`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerRecents<T, const MAX: usize>(Vec<T>);

impl<T, const MAX: usize> Default for TaskPickerRecents<T, MAX> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: PartialEq, const MAX: usize> TaskPickerRecents<T, MAX> {
    /// Keeps the first of repeated values, and the first `MAX` values.
    pub fn new(values: impl IntoIterator<Item = T>) -> Self {
        let mut kept: Vec<T> = Vec::new();
        for value in values {
            if kept.len() == MAX {
                break;
            }
            if !kept.contains(&value) {
                kept.push(value);
            }
        }
        Self(kept)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }

    /// Puts `value` first, dropping its earlier place and the oldest value past `MAX`.
    pub(super) fn remember(&mut self, value: T) {
        self.0.retain(|kept| *kept != value);
        self.0.insert(0, value);
        self.0.truncate(MAX);
    }
}
