//! What the picker shows: its rows, the highlighted row's preview, the option chips and fields,
//! the command Enter runs, and the keys that act.

use std::fmt::Display;

use mimux_models::{
    agents::AgentTaskId,
    task_session::{AgentModelName, AgentPrompt, SESSION_TASKS_MAX, TaskSessionSnippetId},
    task_tracker::TrackedTaskTier,
};

use super::{
    Highlight, TaskPicker, TaskPickerContext, TaskPickerField, TaskPickerProject,
    dispatch::field_value,
    listing::{self, Entries},
};
use crate::window_shell::palette::{FooterHint, Highlighted, Notice};

/// Alt with a digit toggles one of the first nine snippets.
const SNIPPET_KEYS_MAX: usize = 9;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerView {
    pub query: String,
    pub focus: TaskPickerField,
    pub rows: Vec<TaskPickerRow>,
    pub highlighted: Option<usize>,
    /// Shown instead of rows when there are none.
    pub empty: Option<String>,
    /// The highlighted row's.
    pub preview: Option<TaskPickerPreview>,
    /// In pwf's order.
    pub snippets: Vec<TaskPickerSnippetChip>,
    pub agent: TaskPickerChip,
    pub effort: TaskPickerChip,
    pub model: TaskPickerInput,
    pub prompt: TaskPickerInput,
    pub command_line: TaskPickerCommandLine,
    pub marks: TaskPickerMarks,
    pub hints: Vec<FooterHint>,
    pub notice: Option<Notice>,
    pub fetch: TaskPickerFetchState,
    /// How many tasks pwf listed that the listing left out; `None` when it left none out.
    pub skipped_tasks: Option<u32>,
    /// Whether an add or a dispatch awaits its outcome.
    pub pending: bool,
}

impl TaskPickerView {
    #[must_use]
    pub fn highlighted_row(&self) -> Option<&TaskPickerRow> {
        self.rows.get(self.highlighted?)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerRow {
    Task(TaskPickerTaskRow),
    /// Ends the rows while the search has text, which it adds as a task.
    NewTask(TaskPickerNewTaskRow),
}

impl TaskPickerRow {
    #[must_use]
    pub const fn is_highlighted(&self) -> bool {
        match self {
            Self::Task(row) => row.highlighted,
            Self::NewTask(row) => row.highlighted,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerTaskRow {
    pub task: AgentTaskId,
    /// The task's ID, its characters that matched the search marked.
    pub id: Highlighted,
    pub title: Highlighted,
    pub effort: Option<TrackedTaskTier>,
    pub priority: Option<TrackedTaskTier>,
    /// The agent running the task, such as `claude on desk`; `None` while no agent claims it.
    pub running: Option<String>,
    /// The listed tasks among its blockers.
    pub waiting_on: Vec<AgentTaskId>,
    pub marked: bool,
    pub highlighted: bool,
}

/// The tasks marked for one session, and how many a session takes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerMarks {
    /// In marking order, which the command keeps.
    pub tasks: Vec<TaskPickerMarkedTask>,
    pub tasks_max: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerMarkedTask {
    pub task: AgentTaskId,
    pub title: String,
    /// Whether the search shows its row.
    pub listed: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerNewTaskRow {
    /// The title pwf drafted from the search text once it has, or else the search text.
    pub title: String,
    /// The shown tab's project, which the task joins; `None` blocks adding it.
    pub project: Option<TaskPickerProject>,
    pub highlighted: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerPreview {
    Task(TaskPickerTaskPreview),
    NewTask(TaskPickerNewTaskPreview),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerTaskPreview {
    pub task: AgentTaskId,
    pub title: String,
    pub effort: Option<TrackedTaskTier>,
    pub priority: Option<TrackedTaskTier>,
    /// Such as `2026-11-11`.
    pub created_on: String,
    /// The pwf group's path, such as `docs/api`; `None` for an ungrouped task.
    pub group: Option<String>,
    pub running: Option<String>,
    pub waiting_on: Vec<AgentTaskId>,
    /// Markdown.
    pub body: String,
    /// Whether the task's body goes on past `body`.
    pub body_cut: bool,
}

/// The task the New task row adds, as pwf drafts it from the search text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerNewTaskPreview {
    /// The search text, verbatim, which pwf reads as shorthand.
    pub shorthand: String,
    /// The shown tab's project, which the task joins; `None` blocks adding it.
    pub project: Option<TaskPickerProject>,
    /// pwf's latest draft, or why it could not draft one; while `reading`, an earlier text's.
    pub draft: Option<Result<TaskPickerDraftedTask, String>>,
    /// Whether pwf has yet to draft the search text as it reads now.
    pub reading: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerDraftedTask {
    pub title: String,
    /// Markdown.
    pub body: String,
    /// Whether the drafted body goes on past `body`.
    pub body_cut: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerSnippetChip {
    /// The digit that toggles it with Alt; `None` past the ninth snippet.
    pub number: Option<u8>,
    pub id: TaskSessionSnippetId,
    pub on: bool,
    /// What the snippet adds to the prompt; `None` for a built-in snippet such as `w`.
    pub tooltip: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerChip {
    /// Such as `default` or `claude:work`.
    pub label: String,
    pub tooltip: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerInput {
    pub text: String,
    /// Why the text cannot run, such as a model starting with `-`.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerCommandLine {
    /// No task is marked or highlighted for Enter to run.
    Taskless,
    /// What Enter runs, as typed into the shell.
    Ready(String),
    /// What the New task row's Enter runs once pwf adds its task, as typed into the shell, with
    /// `placeholder` standing for the ID pwf gives the task.
    ReadyOnceAdded {
        before: String,
        placeholder: String,
        after: String,
    },
    /// Why Enter runs nothing, such as an invalid model.
    Blocked(String),
}

/// Whether the picker reads tasks and options, while the previous ones show.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerFetchState {
    Loading,
    Loaded,
    /// The latest reading failed for this reason; what an earlier one read still shows.
    Failed(String),
}

impl TaskPicker {
    pub(in crate::window_shell) fn view(&self, context: &TaskPickerContext<'_>) -> TaskPickerView {
        let entries = self.entries(context);
        let highlighted = self.highlighted_index(&entries);
        let new_task_highlighted =
            highlighted.and_then(|index| entries.at(index)) == Some(Highlight::NewTask);
        let active = listing::active_ids(self.listing.as_ref());
        let mut rows: Vec<TaskPickerRow> = entries
            .tasks
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                TaskPickerRow::Task(listing::row(
                    entry,
                    &active,
                    self.marks.contains(&entry.task.id),
                    Some(index) == highlighted,
                ))
            })
            .collect();
        if entries.new_task {
            rows.push(TaskPickerRow::NewTask(
                self.new_task_row(context, new_task_highlighted),
            ));
        }
        let preview = if new_task_highlighted {
            Some(TaskPickerPreview::NewTask(self.new_task_preview(context)))
        } else {
            highlighted
                .and_then(|index| entries.tasks.get(index))
                .map(|entry| TaskPickerPreview::Task(listing::preview(entry.task, &active)))
        };
        let command_line = if new_task_highlighted {
            self.new_task_command_line(context)
        } else {
            match self.dispatched_ids(&entries, highlighted) {
                ids if ids.is_empty() => TaskPickerCommandLine::Taskless,
                ids => self
                    .session(ids)
                    .map_or_else(TaskPickerCommandLine::Blocked, |session| {
                        TaskPickerCommandLine::Ready(session.shell_line())
                    }),
            }
        };
        TaskPickerView {
            query: self.query.clone(),
            focus: self.focus,
            empty: rows.is_empty().then(|| self.empty_text()),
            rows,
            highlighted,
            preview,
            snippets: self.snippet_chips(),
            agent: self.agent_chip(),
            effort: self.effort_chip(),
            model: input(&self.model, AgentModelName::try_new),
            prompt: input(&self.prompt, AgentPrompt::try_new),
            command_line,
            marks: self.marks_view(&entries),
            hints: hints(
                self.focus,
                self.can_add_new_task(context),
                new_task_highlighted,
            ),
            notice: self.notice.clone(),
            fetch: match (&self.fetching, &self.fetch_failure) {
                (Some(_), _) => TaskPickerFetchState::Loading,
                (None, Some(failure)) => TaskPickerFetchState::Failed(failure.clone()),
                (None, None) => TaskPickerFetchState::Loaded,
            },
            skipped_tasks: self
                .listing
                .as_ref()
                .map(|listing| listing.skipped_task_count)
                .filter(|count| *count > 0),
            pending: self.running.is_some(),
        }
    }

    fn marks_view(&self, entries: &Entries<'_>) -> TaskPickerMarks {
        let title = |id: &AgentTaskId| {
            self.listing
                .iter()
                .flat_map(|listing| &listing.tasks)
                .find(|task| task.id == *id)
                .map_or_else(String::new, |task| task.title.to_string())
        };
        TaskPickerMarks {
            tasks: self
                .marks
                .iter()
                .map(|id| TaskPickerMarkedTask {
                    task: id.clone(),
                    title: title(id),
                    listed: entries.tasks.iter().any(|entry| entry.task.id == *id),
                })
                .collect(),
            tasks_max: SESSION_TASKS_MAX,
        }
    }

    /// Why no row shows: a search with text always shows the New task row once tasks are read.
    fn empty_text(&self) -> String {
        match &self.listing {
            None if self.fetching.is_some() => "Reading pwf's tasks…".to_owned(),
            None => "No tasks to show.".to_owned(),
            Some(_) => {
                "No tasks yet. Type a title to add one to pwf, Mimux's task list.".to_owned()
            }
        }
    }

    fn snippet_chips(&self) -> Vec<TaskPickerSnippetChip> {
        let Some(options) = &self.options else {
            return Vec::new();
        };
        options
            .snippets
            .iter()
            .enumerate()
            .map(|(index, snippet)| TaskPickerSnippetChip {
                number: (index < SNIPPET_KEYS_MAX)
                    .then(|| u8::try_from(index + 1).ok())
                    .flatten(),
                id: snippet.id.clone(),
                on: self.snippets.contains(&snippet.id),
                tooltip: snippet.text.clone(),
            })
            .collect()
    }

    fn agent_chip(&self) -> TaskPickerChip {
        match &self.agent {
            Some(agent) => TaskPickerChip {
                label: agent.to_string(),
                tooltip: None,
            },
            None => TaskPickerChip {
                label: "default".to_owned(),
                tooltip: self
                    .options
                    .as_ref()
                    .map(|options| format!("pwf's default agent, {}", options.defaults.agent)),
            },
        }
    }

    fn effort_chip(&self) -> TaskPickerChip {
        match self.effort {
            Some(effort) => TaskPickerChip {
                label: effort.to_string(),
                tooltip: None,
            },
            None => TaskPickerChip {
                label: "default".to_owned(),
                tooltip: Some("The effort pwf sets for the agent and model".to_owned()),
            },
        }
    }
}

fn input<T, E: Display>(text: &str, parse: impl FnOnce(String) -> Result<T, E>) -> TaskPickerInput {
    TaskPickerInput {
        text: text.to_owned(),
        error: field_value(text, parse).err(),
    }
}

/// The keys that act in the focused field: Alt+Enter while the search can be added as a task,
/// and Tab while a task is highlighted.
fn hints(focus: TaskPickerField, can_add: bool, new_task_highlighted: bool) -> Vec<FooterHint> {
    let hint = |keys, label: &str| FooterHint {
        keys,
        label: label.to_owned(),
    };
    let mut hints = vec![
        hint("⏎", "new tab"),
        hint("⇧⏎", "new tab, stay"),
        hint("^⏎", "this tab"),
    ];
    if can_add {
        hints.push(hint("Alt+⏎", "add only"));
    }
    if !new_task_highlighted {
        hints.push(hint("Tab", "mark"));
    }
    match focus {
        TaskPickerField::Search => {
            hints.extend([hint("Alt+R", "reset"), hint("Esc", "close")]);
        }
        TaskPickerField::Model | TaskPickerField::Prompt => {
            hints.extend([hint("↑ ↓", "earlier values"), hint("Esc", "search")]);
        }
    }
    hints
}
