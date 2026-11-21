//! The New task row: the search text, verbatim, as pwf shorthand for a task in the shown tab's
//! project, which the row's Enter adds and then starts as a listed task starts, and Alt+Enter
//! only adds. While the row is highlighted, pwf drafts the task the text would add for its
//! preview.
//!
//! Each attempt to add one text to one project keeps its request ID until pwf adds the task, so a
//! retry after an answer that never came returns the task the first try added instead of adding
//! another.

use std::{
    hash::{BuildHasher as _, RandomState},
    time::SystemTime,
};

use mimux_models::{
    ProjectId,
    agents::AgentTaskId,
    task_session::{
        SESSION_TASKS_MAX, TASK_SESSION_COMMAND_WORDS, TaskSession, TaskSessionChoices,
        task_project_code,
    },
    task_tracker::{
        TrackedTask, TrackedTaskDraft, TrackedTaskRequestId, TrackedTaskRequestIdError,
        TrackedTaskShorthand,
    },
    terminal::shell_words,
};

use super::{
    Highlight, Running, TaskPicker, TaskPickerCommandLine, TaskPickerContext, TaskPickerProject,
    TaskPickerRequest, TaskPickerTab, TaskPickerTarget,
    dispatch::{session_tasks, target},
    options_pending,
    view::{TaskPickerDraftedTask, TaskPickerNewTaskPreview, TaskPickerNewTaskRow},
};
use crate::window_shell::palette::Notice;

/// Identifies one add, so a late answer cannot finish a newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TaskPickerAddId(u64);

/// Adding the search text to a project as a pwf task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerAdd {
    pub id: TaskPickerAddId,
    pub project: ProjectId,
    pub shorthand: TrackedTaskShorthand,
    /// The same for every try of one attempt, so pwf adds its task at most once.
    pub request_id: TrackedTaskRequestId,
}

/// Why an add did not answer with its task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerAddFailure {
    /// pwf added no task, for this reason, such as shorthand without a title.
    NotAdded(String),
    /// No readable answer came, for this reason, so pwf may have added the task, which trying
    /// again returns.
    Unconfirmed(String),
}

/// Identifies one draft, so only the latest one's answer shows.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TaskPickerDraftId(u64);

/// Reading the task adding the search text to a project would add, adding nothing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerDraftRequest {
    pub id: TaskPickerDraftId,
    pub project: ProjectId,
    pub shorthand: TrackedTaskShorthand,
}

/// What adds the New task row's task: the search text as shorthand, into the shown tab's
/// project.
#[derive(Clone, Debug, Eq, PartialEq)]
struct NewTaskKey {
    project: ProjectId,
    shorthand: TrackedTaskShorthand,
}

/// One attempt to add a text to a project, whose tries share a request ID.
struct NewTaskAttempt {
    key: NewTaskKey,
    request_id: TrackedTaskRequestId,
}

/// Makes each add attempt's request ID: a prefix drawn at random once, so no other window or
/// launch shares it, then a count.
struct RequestIds {
    prefix: u64,
    next: u64,
}

impl Default for RequestIds {
    fn default() -> Self {
        Self {
            // std draws hasher keys from the operating system's randomness.
            prefix: RandomState::new().hash_one(SystemTime::now()),
            next: 0,
        }
    }
}

impl RequestIds {
    /// Such as `mimux-gui-0a1b2c3d4e5f6071-1`, within pwf's request ID rules.
    fn next(&mut self) -> Result<TrackedTaskRequestId, TrackedTaskRequestIdError> {
        self.next = self.next.wrapping_add(1);
        TrackedTaskRequestId::try_new(format!("mimux-gui-{:016x}-{}", self.prefix, self.next))
    }
}

/// What the New task row keeps between commands.
#[derive(Default)]
pub(super) struct NewTaskState {
    request_ids: RequestIds,
    /// The attempt a retry of the same text into the same project continues, until its task is
    /// added.
    attempt: Option<NewTaskAttempt>,
    /// The draft asked for last, until its answer arrives.
    drafting: Option<(TaskPickerDraftId, NewTaskKey)>,
    /// The latest draft's answer, which the preview shows while pwf reads a later text.
    drafted: Option<(NewTaskKey, Result<TrackedTaskDraft, String>)>,
    draft_next: u64,
    add_next: u64,
}

impl NewTaskState {
    /// Lets go of the drafts read so far, such as once the search empties.
    pub(super) fn forget_drafts(&mut self) {
        self.drafting = None;
        self.drafted = None;
    }

    /// Keeps the answer to the latest draft; an earlier one's does nothing.
    pub(super) fn drafted(
        &mut self,
        id: TaskPickerDraftId,
        draft: Result<TrackedTaskDraft, String>,
    ) {
        if let Some((_, key)) = self.drafting.take_if(|(drafting, _)| *drafting == id) {
            self.drafted = Some((key, draft));
        }
    }

    /// The latest draft's title when it drafted `key`.
    fn title_for(&self, key: &NewTaskKey) -> Option<&str> {
        match &self.drafted {
            Some((drafted, Ok(draft))) if drafted == key => Some(draft.title.as_ref()),
            _ => None,
        }
    }
}

/// An add in flight, and what follows once it adds its task.
pub(super) struct Adding {
    id: TaskPickerAddId,
    /// The opening that started it, which alone starts the added task or shows it in the search.
    opening: u64,
    /// The search text it adds, which the added task replaces unless the search changed since.
    shorthand: TrackedTaskShorthand,
    then: AfterAdd,
}

enum AfterAdd {
    /// Alt+Enter: the picker stays and reads its tasks again.
    Nothing,
    Start(Box<StartAfterAdd>),
}

/// Starts the added task after the ones marked when the add began, in `target`, as `tab` asks.
struct StartAfterAdd {
    tab: TaskPickerTab,
    target: TaskPickerTarget,
    marked: Vec<AgentTaskId>,
    choices: TaskSessionChoices,
}

impl TaskPicker {
    /// The project and shorthand the New task row adds, or why it adds none.
    fn new_task_key(&self, context: &TaskPickerContext<'_>) -> Result<NewTaskKey, String> {
        let project = new_task_project(context)?;
        let shorthand = TrackedTaskShorthand::try_new(self.query.clone())
            .map_err(|error| format!("The {error}."))?;
        Ok(NewTaskKey {
            project: project.id.clone(),
            shorthand,
        })
    }

    /// What starting the new task with the marked ones sets, or why it cannot start.
    fn new_task_choices(&self, project: &ProjectId) -> Result<TaskSessionChoices, String> {
        let choices = self.choices()?;
        if let Some(marked) = self.marks.first().and_then(task_project_code)
            && marked != *project
        {
            return Err(format!(
                "Marks stay within one project: the marked tasks are {marked}'s, and the new task \
                 is {project}'s."
            ));
        }
        if self.marks.len() >= SESSION_TASKS_MAX {
            return Err(format!(
                "A session takes at most {SESSION_TASKS_MAX} tasks, so the new task cannot join the \
                 {} marked ones.",
                self.marks.len()
            ));
        }
        Ok(choices)
    }

    /// What the New task row's Enter runs once pwf adds the task, or why it runs nothing.
    pub(super) fn new_task_command_line(
        &self,
        context: &TaskPickerContext<'_>,
    ) -> TaskPickerCommandLine {
        let line = self.new_task_key(context).and_then(|key| {
            let choices = self.new_task_choices(&key.project)?;
            let marked: String = self
                .marks
                .iter()
                .flat_map(|id| [id.as_ref(), ","])
                .collect();
            Ok(TaskPickerCommandLine::ReadyOnceAdded {
                before: format!("{} {marked}", TASK_SESSION_COMMAND_WORDS.join(" ")),
                placeholder: format!("‹new {} task›", key.project),
                after: format!(" {}", shell_words(&choices.words_after_tasks())),
            })
        });
        line.unwrap_or_else(TaskPickerCommandLine::Blocked)
    }

    /// Whether Alt+Enter adds the search text.
    pub(super) fn can_add_new_task(&self, context: &TaskPickerContext<'_>) -> bool {
        self.shows_new_task() && self.new_task_key(context).is_ok()
    }

    pub(super) fn new_task_row(
        &self,
        context: &TaskPickerContext<'_>,
        highlighted: bool,
    ) -> TaskPickerNewTaskRow {
        let title = self
            .new_task_key(context)
            .ok()
            .and_then(|key| self.new_task.title_for(&key).map(str::to_owned))
            .unwrap_or_else(|| self.query.trim().to_owned());
        TaskPickerNewTaskRow {
            title,
            project: context.current_project().cloned(),
            highlighted,
        }
    }

    pub(super) fn new_task_preview(
        &self,
        context: &TaskPickerContext<'_>,
    ) -> TaskPickerNewTaskPreview {
        let key = self.new_task_key(context).ok();
        let drafted = self.new_task.drafted.as_ref().filter(|_| key.is_some());
        TaskPickerNewTaskPreview {
            shorthand: self.query.clone(),
            project: context.current_project().cloned(),
            draft: drafted.map(|(_, draft)| {
                draft
                    .as_ref()
                    .map(|draft| TaskPickerDraftedTask {
                        title: draft.title.to_string(),
                        body: draft.body.as_str().to_owned(),
                        body_cut: draft.body.is_cut(),
                    })
                    .map_err(Clone::clone)
            }),
            reading: key.is_some_and(|key| drafted.is_none_or(|(drafted, _)| *drafted != key)),
        }
    }

    /// Asks pwf to draft the New task row's task while the row is highlighted and its text has no
    /// draft yet.
    pub(in crate::window_shell) fn draft_request(
        &mut self,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        if !self.shown || self.highlighted_entry(context) != Some(Highlight::NewTask) {
            return None;
        }
        let key = self.new_task_key(context).ok()?;
        let asked = self.new_task.drafting.as_ref().map(|(_, key)| key);
        let answered = self.new_task.drafted.as_ref().map(|(key, _)| key);
        if asked == Some(&key) || (asked.is_none() && answered == Some(&key)) {
            return None;
        }
        let id = TaskPickerDraftId(self.new_task.draft_next);
        self.new_task.draft_next = self.new_task.draft_next.wrapping_add(1);
        self.new_task.drafting = Some((id, key.clone()));
        Some(TaskPickerRequest::Draft(TaskPickerDraftRequest {
            id,
            project: key.project,
            shorthand: key.shorthand,
        }))
    }

    /// Adds the search text as a task, then starts it as `start` asks, or only adds it for
    /// `None`; a retry of an attempt that did not add its task keeps its request ID.
    pub(super) fn add_new_task(
        &mut self,
        start: Option<TaskPickerTab>,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        let (key, then) = match self.addable(start, context) {
            Ok(addable) => addable,
            Err(refusal) => {
                self.notice = Some(refusal);
                return None;
            }
        };
        let project_name = context.current_project().map_or_else(
            || key.project.to_string(),
            |project| project.name.to_string(),
        );
        let request_id = match self.new_task.attempt.take() {
            Some(attempt) if attempt.key == key => attempt.request_id,
            Some(_) | None => match self.new_task.request_ids.next() {
                Ok(request_id) => request_id,
                Err(error) => {
                    self.notice = Some(Notice::Failure(format!(
                        "The new task was not added: its request ID broke pwf's rules: {error}."
                    )));
                    return None;
                }
            },
        };
        self.new_task.attempt = Some(NewTaskAttempt {
            key: key.clone(),
            request_id: request_id.clone(),
        });
        let id = TaskPickerAddId(self.new_task.add_next);
        self.new_task.add_next = self.new_task.add_next.wrapping_add(1);
        self.notice = Some(Notice::Hint(format!(
            "Adding the new task to {project_name}…"
        )));
        self.running = Some(Running::Adding(Adding {
            id,
            opening: self.opening,
            shorthand: key.shorthand.clone(),
            then,
        }));
        Some(TaskPickerRequest::Add(TaskPickerAdd {
            id,
            project: key.project,
            shorthand: key.shorthand,
            request_id,
        }))
    }

    /// What the add takes and what follows it, or why it cannot begin.
    fn addable(
        &self,
        start: Option<TaskPickerTab>,
        context: &TaskPickerContext<'_>,
    ) -> Result<(NewTaskKey, AfterAdd), Notice> {
        if let Some(refusal) = self.running_refusal() {
            return Err(refusal);
        }
        if !self.shows_new_task() {
            return Err(Notice::Hint(if self.query.trim().is_empty() {
                "Type the new task's title in the search first.".to_owned()
            } else {
                "Wait for pwf's tasks to load before adding one.".to_owned()
            }));
        }
        let key = self.new_task_key(context).map_err(Notice::Failure)?;
        let Some(tab) = start else {
            return Ok((key, AfterAdd::Nothing));
        };
        if self.options.is_none() {
            return Err(options_pending());
        }
        let choices = self
            .new_task_choices(&key.project)
            .map_err(Notice::Failure)?;
        let target = target(tab, &key.project, "the new task", context)?;
        let then = AfterAdd::Start(Box::new(StartAfterAdd {
            tab,
            target,
            marked: self.marks.clone(),
            choices,
        }));
        Ok((key, then))
    }

    /// Lists the task an add added and starts it while the add's opening shows, or says why the
    /// add failed and keeps its attempt for a retry.
    pub(super) fn added(
        &mut self,
        id: TaskPickerAddId,
        outcome: Result<TrackedTask, TaskPickerAddFailure>,
    ) -> Option<TaskPickerRequest> {
        let Some(Running::Adding(adding)) = self
            .running
            .take_if(|running| matches!(running, Running::Adding(adding) if adding.id == id))
        else {
            return None;
        };
        let task = match outcome {
            Ok(task) => task,
            Err(failure) => {
                self.notice = Some(Notice::Failure(match failure {
                    TaskPickerAddFailure::NotAdded(reason) => {
                        format!("The new task was not added: {reason}")
                    }
                    TaskPickerAddFailure::Unconfirmed(reason) => format!(
                        "The new task may have been added: {reason}; trying again adds it at most \
                         once."
                    ),
                }));
                return None;
            }
        };
        self.new_task.attempt = None;
        let added = task.id.clone();
        self.list_added(task);
        let in_opening = self.shown && adding.opening == self.opening;
        let start = match adding.then {
            // A closed picker's start would type into a tab the user has gone back to.
            AfterAdd::Start(_) if !in_opening => {
                self.notice = Some(Notice::Failure(format!(
                    "Added {added}, but it did not start: the picker closed while pwf was adding \
                     it."
                )));
                return Some(self.fetch());
            }
            AfterAdd::Start(start) => *start,
            AfterAdd::Nothing => {
                if in_opening {
                    self.search_added(&adding.shorthand, &added, String::new());
                }
                if self.shown {
                    self.notice = Some(Notice::Success(format!("Added {added}.")));
                }
                return Some(self.fetch());
            }
        };
        let StartAfterAdd {
            tab,
            target,
            mut marked,
            choices,
        } = start;
        self.keep_added_at_hand(&adding.shorthand, &added, tab);
        if !marked.contains(&added) {
            marked.push(added.clone());
        }
        match added_session(marked, choices, &target) {
            Ok(session) => Some(self.start(tab, session, target, Some(added), adding.opening)),
            Err(reason) => {
                self.notice = Some(Notice::Failure(format!(
                    "Added {added}, but it did not start: {reason}"
                )));
                None
            }
        }
    }
}

impl TaskPicker {
    /// Should the added task not start, the search shows it, or Shift+Enter's empty search lists
    /// it, and a mark keeps it with the marked ones, so dispatching again starts it rather than
    /// adding another.
    fn keep_added_at_hand(
        &mut self,
        shorthand: &TrackedTaskShorthand,
        added: &AgentTaskId,
        tab: TaskPickerTab,
    ) {
        let search = match tab {
            TaskPickerTab::NewInBackground => String::new(),
            TaskPickerTab::New | TaskPickerTab::Current => added.to_string(),
        };
        self.search_added(shorthand, added, search);
        if !self.marks.is_empty() && !self.marks.contains(added) {
            self.marks.push(added.clone());
        }
    }

    /// Puts `search` in place of the text an add took and highlights the added task, unless the
    /// search changed since the add began, so text typed meanwhile stays.
    fn search_added(
        &mut self,
        shorthand: &TrackedTaskShorthand,
        added: &AgentTaskId,
        search: String,
    ) {
        if self.query != shorthand.as_str() {
            return;
        }
        self.query = search;
        self.highlighted = Some(Highlight::Task(added.clone()));
        self.new_task.forget_drafts();
    }
}

/// The shown tab's project, which the new task joins, or why there is none.
fn new_task_project<'a>(
    context: &'a TaskPickerContext<'_>,
) -> Result<&'a TaskPickerProject, String> {
    let elsewhere = "so the new task has none to join; show a project's tab to add it there.";
    match &context.tab {
        None => Err(format!("No project's tab shows, {elsewhere}")),
        Some(tab) => tab.project.as_ref().ok_or_else(|| {
            format!(
                "The shown tab, {}, is in no project, {elsewhere}",
                tab.session
            )
        }),
    }
}

/// The session starting `ids`, the added task last, in `target`, or why it cannot start there.
fn added_session(
    ids: Vec<AgentTaskId>,
    choices: TaskSessionChoices,
    target: &TaskPickerTarget,
) -> Result<TaskSession, String> {
    let tasks = session_tasks(ids)?;
    if let TaskPickerTarget::ProjectSession { project, .. } = target
        && tasks.project_code() != project
    {
        return Err(format!(
            "pwf numbered it in {}, not in {project}, whose new session was to start it",
            tasks.project_code()
        ));
    }
    Ok(TaskSession { tasks, choices })
}
