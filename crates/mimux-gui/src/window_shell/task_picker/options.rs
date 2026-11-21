//! The `pwf session` options the picker holds and remembers: how its agent and effort chips cycle
//! through what pwf offers, and the recent values its model and prompt fields walk.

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
        options.retain_offered(&mut self.snippets, &mut self.agent, &mut self.effort);
    }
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
