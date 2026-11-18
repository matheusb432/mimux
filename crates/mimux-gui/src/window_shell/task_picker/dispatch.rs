//! Dispatching: the `pwf session` command for the marked or highlighted tasks, where it runs, and
//! what a started one leaves the picker remembering.

use std::fmt::Display;

use mimux_models::{
    HostSession, ProjectId, SessionName,
    agents::{AgentTaskId, AgentTaskIds},
    task_session::{
        AgentModelName, AgentPrompt, TaskSession, TaskSessionChoices, TaskSessionSnippetId,
        TaskSessionTasks,
    },
};

use super::{
    Highlight, Running, TaskPicker, TaskPickerChoices, TaskPickerContext, TaskPickerRequest,
    listing::Entries, options_pending,
};
use crate::window_shell::palette::Notice;

/// Identifies one dispatch, so a late answer cannot finish a newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TaskPickerDispatchId(u64);

/// A `pwf session` command and where it runs, on this machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerDispatch {
    pub id: TaskPickerDispatchId,
    pub session: TaskSession,
    pub target: TaskPickerTarget,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerTarget {
    /// `idle_session`, the project's session on this machine of the tab behind the picker, when
    /// nothing runs in it, or else a new session of the project, opened as a tab right after
    /// `insert_after`'s, a tab of the same project, or else after the project's other tabs, and
    /// shown when `show` holds.
    ProjectSession {
        project: ProjectId,
        show: bool,
        insert_after: Option<HostSession>,
        idle_session: Option<SessionName>,
    },
    /// The session on this machine of the tab behind the picker, whose shell must be idle.
    CurrentSession(HostSession),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerDispatchOutcome {
    /// The command was typed into its session, and a new session's tab opened.
    Started,
    /// The command was typed into a new session, `session`, whose tab did not open, for
    /// `reason`.
    StartedWithoutTab {
        session: SessionName,
        reason: String,
    },
    /// The session's shell runs a program, so nothing was typed.
    Busy,
    /// The command did not run, for this reason.
    Failed(String),
}

/// The tab a dispatch runs in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskPickerTab {
    /// A new session in the tasks' project, whose tab shows; the picker closes once it starts.
    New,
    /// A new session in the tasks' project, whose tab opens without showing; the picker stays with
    /// its options, and the tasks lose their marks once it starts.
    NewInBackground,
    /// The session of the tab behind the picker; the picker closes once it starts.
    Current,
}

pub(super) struct Dispatching {
    id: TaskPickerDispatchId,
    /// The opening that started it, which it closes once it starts.
    opening: u64,
    tab: TaskPickerTab,
    target: TaskPickerTarget,
    tasks: Vec<AgentTaskId>,
    /// What a started dispatch leaves as the last one.
    choices: TaskSessionChoices,
    /// The task the New task row added for it.
    added: Option<AgentTaskId>,
}

impl TaskPicker {
    /// The tasks a dispatch takes: the marked ones, or else the highlighted one.
    pub(super) fn dispatched_ids(
        &self,
        entries: &Entries<'_>,
        highlighted: Option<usize>,
    ) -> Vec<AgentTaskId> {
        if !self.marks.is_empty() {
            return self.marks.clone();
        }
        highlighted
            .and_then(|index| entries.tasks.get(index))
            .map(|entry| entry.task.id.clone())
            .into_iter()
            .collect()
    }

    /// The command for `ids` with the chosen options, or why there is none.
    pub(super) fn session(&self, ids: Vec<AgentTaskId>) -> Result<TaskSession, String> {
        if ids.is_empty() {
            return Err("No task to start.".to_owned());
        }
        Ok(TaskSession {
            tasks: session_tasks(ids)?,
            choices: self.choices()?,
        })
    }

    /// What the chosen options set, or why a field's text cannot run.
    pub(super) fn choices(&self) -> Result<TaskSessionChoices, String> {
        Ok(TaskSessionChoices {
            agent: self.agent.clone(),
            snippets: self.ordered_snippets(),
            prompt: field_value(&self.prompt, AgentPrompt::try_new)?,
            model: field_value(&self.model, AgentModelName::try_new)?,
            effort: self.effort,
        })
    }

    /// The snippets that are on, in pwf's order whatever order they were turned on in.
    fn ordered_snippets(&self) -> Vec<TaskSessionSnippetId> {
        match &self.options {
            Some(options) => options
                .snippets
                .iter()
                .filter(|snippet| self.snippets.contains(&snippet.id))
                .map(|snippet| snippet.id.clone())
                .collect(),
            None => self.snippets.clone(),
        }
    }

    pub(super) fn dispatch(
        &mut self,
        tab: TaskPickerTab,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        if self.highlighted_entry(context) == Some(Highlight::NewTask) {
            return self.add_new_task(Some(tab), context);
        }
        let (session, target) = match self.dispatchable(tab, context) {
            Ok(dispatchable) => dispatchable,
            Err(refusal) => {
                self.notice = Some(refusal);
                return None;
            }
        };
        Some(self.start(tab, session, target, None, self.opening))
    }

    /// Runs `session` in `target` for `opening`, the one its start may close; `added` names the
    /// task the New task row added for it.
    pub(super) fn start(
        &mut self,
        tab: TaskPickerTab,
        session: TaskSession,
        target: TaskPickerTarget,
        added: Option<AgentTaskId>,
        opening: u64,
    ) -> TaskPickerRequest {
        let id = TaskPickerDispatchId(self.dispatch_next);
        self.dispatch_next = self.dispatch_next.wrapping_add(1);
        let tasks = session.tasks.ids().to_vec();
        self.notice = Some(Notice::Hint(format!("Starting {}…", subject(&tasks))));
        self.running = Some(Running::Dispatching(Box::new(Dispatching {
            id,
            opening,
            tab,
            target: target.clone(),
            tasks,
            choices: session.choices.clone(),
            added,
        })));
        TaskPickerRequest::Dispatch(TaskPickerDispatch {
            id,
            session,
            target,
        })
    }

    /// Why nothing new can run yet, while an add or dispatch awaits its outcome or pwf's options
    /// have yet to arrive.
    pub(super) fn running_refusal(&self) -> Option<Notice> {
        match &self.running {
            Some(Running::Dispatching(dispatching)) => Some(Notice::Hint(format!(
                "Wait for {} to start.",
                subject(&dispatching.tasks)
            ))),
            Some(Running::Adding(_)) => Some(Notice::Hint(
                "Wait for the new task to be added.".to_owned(),
            )),
            None => None,
        }
    }

    /// The command and where it runs, or why it cannot run there.
    fn dispatchable(
        &self,
        tab: TaskPickerTab,
        context: &TaskPickerContext<'_>,
    ) -> Result<(TaskSession, TaskPickerTarget), Notice> {
        if let Some(refusal) = self.running_refusal() {
            return Err(refusal);
        }
        if self.options.is_none() {
            return Err(options_pending());
        }
        let ids = {
            let entries = self.entries(context);
            self.dispatched_ids(&entries, self.highlighted_index(&entries))
        };
        let session = self.session(ids).map_err(Notice::Failure)?;
        let target = target(
            tab,
            session.tasks.project_code(),
            &subject(session.tasks.ids()),
            context,
        )?;
        Ok((session, target))
    }

    pub(super) fn dispatched(
        &mut self,
        id: TaskPickerDispatchId,
        outcome: TaskPickerDispatchOutcome,
    ) -> Option<TaskPickerRequest> {
        let Some(Running::Dispatching(dispatching)) = self.running.take_if(
            |running| matches!(running, Running::Dispatching(dispatching) if dispatching.id == id),
        ) else {
            return None;
        };
        let dispatching = *dispatching;
        let subject = subject(&dispatching.tasks);
        // A task the New task row added exists whatever happens next, so the notice names it.
        let added = dispatching
            .added
            .as_ref()
            .map_or_else(String::new, |added| format!("Added {added}, but "));
        match outcome {
            TaskPickerDispatchOutcome::Started => return Some(self.started(dispatching, true)),
            TaskPickerDispatchOutcome::StartedWithoutTab { session, reason } => {
                let request = self.started(dispatching, false);
                self.notice = Some(Notice::Failure(format!(
                    "{subject} started in {session}, but its tab did not open: {reason}"
                )));
                return Some(request);
            }
            TaskPickerDispatchOutcome::Busy => {
                let session = match &dispatching.target {
                    TaskPickerTarget::CurrentSession(session) => session.to_string(),
                    TaskPickerTarget::ProjectSession { project, .. } if added.is_empty() => {
                        format!("The new {project} session")
                    }
                    TaskPickerTarget::ProjectSession { project, .. } => {
                        format!("the new {project} session")
                    }
                };
                self.notice = Some(Notice::Failure(format!(
                    "{added}{session} is running a program, so {subject} did not start; try \
                     again once its shell is idle."
                )));
            }
            TaskPickerDispatchOutcome::Failed(reason) => {
                self.notice = Some(Notice::Failure(format!(
                    "{added}{subject} did not start: {reason}"
                )));
            }
        }
        None
    }

    /// Closes the opening that started a dispatch into a shown or the current tab, unless the new
    /// tab did not open, or unmarks the tasks a background tab took, and remembers the dispatch's
    /// options.
    fn started(&mut self, dispatching: Dispatching, tab_opened: bool) -> TaskPickerRequest {
        let in_opening = self.shown && dispatching.opening == self.opening;
        match dispatching.tab {
            TaskPickerTab::NewInBackground => {
                self.marks
                    .retain(|marked| !dispatching.tasks.contains(marked));
            }
            TaskPickerTab::New | TaskPickerTab::Current if in_opening && tab_opened => {
                self.close();
            }
            TaskPickerTab::New | TaskPickerTab::Current => {}
        }
        if dispatching.tab == TaskPickerTab::NewInBackground && self.shown {
            let started = subject(&dispatching.tasks);
            self.notice = Some(Notice::Success(match &dispatching.added {
                Some(added) if dispatching.tasks == [added.clone()] => {
                    format!("Added and started {added} in a new tab.")
                }
                Some(added) => format!("Added {added} and started {started} in a new tab."),
                None => format!("Started {started} in a new tab."),
            }));
        }
        self.remember(dispatching.choices);
        TaskPickerRequest::Save(self.remembered.clone())
    }

    /// Makes a started dispatch's options the last ones, and its model and prompt the latest
    /// recent values.
    fn remember(&mut self, choices: TaskSessionChoices) {
        let TaskSessionChoices {
            agent,
            snippets,
            prompt,
            model,
            effort,
        } = choices;
        if let Some(model) = &model {
            self.remembered.model_recents.remember(model.clone());
        }
        if let Some(prompt) = prompt {
            self.remembered.prompt_recents.remember(prompt);
        }
        self.remembered.last_dispatch = TaskPickerChoices {
            snippets,
            agent,
            effort,
            model,
        };
    }
}

/// The tasks one session takes, or why `ids` cannot share one.
pub(super) fn session_tasks(ids: Vec<AgentTaskId>) -> Result<TaskSessionTasks, String> {
    let ids = AgentTaskIds::try_new(ids).map_err(|error| error.to_string())?;
    TaskSessionTasks::try_new(ids).map_err(|error| error.to_string())
}

/// Where `tab` runs a command for `subject`, tasks of `project`, or why it cannot run there.
pub(super) fn target(
    tab: TaskPickerTab,
    project: &ProjectId,
    subject: &str,
    context: &TaskPickerContext<'_>,
) -> Result<TaskPickerTarget, Notice> {
    match tab {
        TaskPickerTab::New | TaskPickerTab::NewInBackground => {
            if !context.projects.contains(project) {
                return Err(Notice::Hint(format!(
                    "No mimux project is {project}, so {subject} can run only in this tab, with \
                     Ctrl+Enter."
                )));
            }
            // Tabs keep together by project, so another project's tab names no place.
            let insert_after = context
                .tab
                .as_ref()
                .filter(|current| {
                    current
                        .project
                        .as_ref()
                        .is_some_and(|current| current.id == *project)
                })
                .map(|current| current.session.clone());
            // A background dispatch keeps the shown tab for the person, so it always starts a
            // session of its own.
            let idle_session = insert_after
                .as_ref()
                .filter(|_| tab == TaskPickerTab::New)
                .filter(|session| session.host().is_none())
                .map(|session| session.name().clone());
            Ok(TaskPickerTarget::ProjectSession {
                project: project.clone(),
                show: tab == TaskPickerTab::New,
                insert_after,
                idle_session,
            })
        }
        TaskPickerTab::Current => match &context.tab {
            None => Err(Notice::Hint(
                "No session tab is behind the picker; Enter starts a new one.".to_owned(),
            )),
            Some(current) => match current.session.host() {
                Some(host) => Err(Notice::Hint(format!(
                    "This tab shows a session on {host}, and the picker runs pwf on this machine \
                     only."
                ))),
                None => Ok(TaskPickerTarget::CurrentSession(current.session.clone())),
            },
        },
    }
}

/// The field's value, or `None` while it holds only whitespace.
pub(super) fn field_value<T, E: Display>(
    text: &str,
    parse: impl FnOnce(String) -> Result<T, E>,
) -> Result<Option<T>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    parse(text.to_owned())
        .map(Some)
        .map_err(|error| format!("The {error}."))
}

/// Names tasks in notices, such as `ABC-0012` or `ABC-0012, ABC-0013`.
pub(super) fn subject(tasks: &[AgentTaskId]) -> String {
    tasks
        .iter()
        .map(AgentTaskId::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}
