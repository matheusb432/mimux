//! The task picker, without a toolkit: it lists the owner's active pwf tasks, previews the
//! highlighted one, holds `pwf session`'s options, and dispatches the command into a new tab in
//! the task's project or into the session of the tab behind it. While the search has text, a New
//! task row ends the list, which adds that text to the shown tab's project as a pwf task before
//! dispatching it.
//!
//! The picker is the session window's state over its stage rather than a tab. The window shell
//! opens and closes it, describes the window behind it with a [`TaskPickerContext`], and sends the
//! desktop each [`TaskPickerRequest`] it returns: every opening reads tasks and options afresh
//! while the previous ones show, the New task row drafts and adds its task, a dispatch runs the
//! command, and a started dispatch saves what the picker remembers. [`TaskPickerReply`]s answer.
//! One add or dispatch runs at a time; searching, marking, and choosing options stay available
//! meanwhile.

mod dispatch;
mod listing;
mod new_task;
mod options;
mod related;
mod view;

use std::collections::HashSet;

use mimux_models::{
    HostSession, ProjectId, ProjectName,
    agents::AgentTaskId,
    task_session::{
        AgentChoice, AgentModelName, AgentPrompt, SESSION_TASKS_MAX, TaskSessionEffort,
        TaskSessionOptions, TaskSessionSnippetId, task_project_code,
    },
    task_tracker::{TrackedTask, TrackedTaskDraft, TrackedTaskListing},
};

use self::{
    dispatch::Dispatching,
    listing::Entries,
    new_task::{Adding, NewTaskState},
};
pub use self::{
    dispatch::{
        TaskPickerDispatch, TaskPickerDispatchId, TaskPickerDispatchOutcome, TaskPickerTab,
        TaskPickerTarget,
    },
    new_task::{
        TaskPickerAdd, TaskPickerAddFailure, TaskPickerAddId, TaskPickerDraftId,
        TaskPickerDraftRequest,
    },
    options::{TaskPickerChoices, TaskPickerRecents, TaskPickerState},
    related::TaskPickerRelation,
    view::{
        TaskPickerChip, TaskPickerCommandLine, TaskPickerDraftedTask, TaskPickerFetchState,
        TaskPickerInput, TaskPickerMarkedTask, TaskPickerMarks, TaskPickerNewTaskPreview,
        TaskPickerNewTaskRow, TaskPickerPreview, TaskPickerRow, TaskPickerSnippetChip,
        TaskPickerTaskPreview, TaskPickerTaskRow, TaskPickerView,
    },
};
use super::{ShellEvent, WindowShell, palette::Notice};

/// Bounds what the search field holds: room for a new task's title with a body many times the
/// usual one in pwf's shorthand. At four bytes a character at most, it stays within the bytes
/// pwf's shorthand takes.
pub const TASK_PICKER_QUERY_CHARS_MAX: usize = 4096;
/// Bounds what the model field holds.
pub const TASK_PICKER_MODEL_CHARS_MAX: usize = 128;
/// Bounds what the prompt field holds.
pub const TASK_PICKER_PROMPT_CHARS_MAX: usize = 1024;
/// How many model field values the picker remembers.
pub const TASK_PICKER_MODEL_RECENTS_MAX: usize = 10;
/// How many prompt field values the picker remembers.
pub const TASK_PICKER_PROMPT_RECENTS_MAX: usize = 20;

/// Identifies one reading of tasks and options, so only the latest one's answer applies.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TaskPickerFetchId(u64);

/// What the picker asks of the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerRequest {
    /// Read the active tasks and pwf's session options; a [`TaskPickerReply::Fetched`] answers.
    Fetch(TaskPickerFetchId),
    /// Run a command; a [`TaskPickerReply::Dispatched`] answers.
    Dispatch(TaskPickerDispatch),
    /// Add a task from the search text; a [`TaskPickerReply::Added`] answers.
    Add(TaskPickerAdd),
    /// Read the task the search text would add, once the text has stayed the same for a moment;
    /// a later draft replaces one still waiting, and a [`TaskPickerReply::Drafted`] answers the
    /// one read.
    Draft(TaskPickerDraftRequest),
    /// Keep what the picker remembers for later launches; nothing answers.
    Save(TaskPickerState),
}

#[derive(Debug)]
pub enum TaskPickerReply {
    Fetched(TaskPickerFetched),
    Dispatched {
        id: TaskPickerDispatchId,
        outcome: TaskPickerDispatchOutcome,
    },
    /// The task an add added, or why it may not have.
    Added {
        id: TaskPickerAddId,
        outcome: Result<TrackedTask, TaskPickerAddFailure>,
    },
    /// The task a draft would add, or why pwf could not tell.
    Drafted {
        id: TaskPickerDraftId,
        draft: Result<TrackedTaskDraft, String>,
    },
}

/// The tasks and options one fetch read, each or why it could not.
#[derive(Debug)]
pub struct TaskPickerFetched {
    pub id: TaskPickerFetchId,
    pub tasks: Result<TrackedTaskListing, String>,
    pub options: Result<TaskSessionOptions, String>,
}

/// What the user does in the picker; the toolkit maps keys and clicks to these.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskPickerCommand {
    /// Replaces a field's text.
    SetText {
        field: TaskPickerField,
        text: String,
    },
    /// Moves the highlight one row up.
    Up,
    Down,
    First,
    Last,
    /// Highlights the row at this index of [`TaskPickerView::rows`].
    Highlight(usize),
    /// Marks the highlighted task for a dispatch of several tasks, or unmarks it, then highlights
    /// the next task.
    ToggleMark,
    /// Marks a listed task or unmarks it, wherever the list shows it or whether the search hides
    /// it, leaving the highlight.
    ToggleMarkOf(AgentTaskId),
    /// Marks the highlighted task with the tasks `relation` relates to it, up to a session's
    /// limit, leaving out tasks an agent runs and other projects' tasks; while the highlighted
    /// task is marked, or nothing more can be marked, unmarks them all instead.
    MarkRelated(TaskPickerRelation),
    /// Turns on or off the snippet at this index of [`TaskPickerView::snippets`].
    ToggleSnippet(usize),
    CycleAgent {
        forward: bool,
    },
    CycleEffort {
        forward: bool,
    },
    Focus(TaskPickerField),
    /// Shows the focused field's next earlier recent value, or the next later one, ending at the
    /// text typed before.
    WalkRecents {
        earlier: bool,
    },
    /// Turns every snippet off and returns the agent, effort, and model to pwf's defaults.
    ResetOptions,
    /// Runs the command for the marked tasks, or else the highlighted one; on the New task row,
    /// adds its task first, which joins the marked ones.
    Dispatch(TaskPickerTab),
    /// Adds the search text as a task without starting it.
    AddNewTask,
    Close,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TaskPickerField {
    #[default]
    Search,
    Model,
    Prompt,
}

/// What the window shows behind the picker.
pub(super) struct TaskPickerContext<'a> {
    /// The projects a new session can start in: those the catalog lists.
    pub projects: HashSet<&'a ProjectId>,
    /// The session tab behind the picker; `None` behind the Settings tab or no tab.
    pub tab: Option<TaskPickerCurrentTab<'a>>,
}

pub(super) struct TaskPickerCurrentTab<'a> {
    pub session: &'a HostSession,
    /// Whose tasks the picker lists first, and which a new task joins.
    pub project: Option<TaskPickerProject>,
}

/// A mimux project, which shares its ID with its pwf project's code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskPickerProject {
    pub id: ProjectId,
    pub name: ProjectName,
}

impl TaskPickerContext<'_> {
    fn current_project(&self) -> Option<&TaskPickerProject> {
        self.tab.as_ref()?.project.as_ref()
    }
}

/// A row the picker highlights.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Highlight {
    Task(AgentTaskId),
    NewTask,
}

/// What the picker waits on: one add or dispatch at a time.
enum Running {
    Adding(Adding),
    Dispatching(Box<Dispatching>),
}

/// The recent value a field shows while the user walks its recents.
struct RecentsWalk {
    field: TaskPickerField,
    index: usize,
    /// The field's text before the walk, which walking past the latest value restores.
    draft: String,
}

#[derive(Default)]
pub(super) struct TaskPicker {
    shown: bool,
    /// Counts openings.
    opening: u64,
    listing: Option<TrackedTaskListing>,
    options: Option<TaskSessionOptions>,
    fetching: Option<TaskPickerFetchId>,
    /// The tasks added while the fetch in flight ran, whose listing may lack them.
    added_unfetched: Vec<TrackedTask>,
    fetch_failure: Option<String>,
    query: String,
    /// The highlighted row; the first row while it is not listed.
    highlighted: Option<Highlight>,
    /// In the order they were marked, all with one pwf project code.
    marks: Vec<AgentTaskId>,
    snippets: Vec<TaskSessionSnippetId>,
    agent: Option<AgentChoice>,
    effort: Option<TaskSessionEffort>,
    model: String,
    prompt: String,
    focus: TaskPickerField,
    walk: Option<RecentsWalk>,
    remembered: TaskPickerState,
    notice: Option<Notice>,
    running: Option<Running>,
    new_task: NewTaskState,
    fetch_next: u64,
    dispatch_next: u64,
}

impl TaskPicker {
    pub(super) const fn is_shown(&self) -> bool {
        self.shown
    }

    /// Shows the picker with the last dispatch's options, an empty search and prompt, and no
    /// marks, and asks for fresh tasks and options. A dispatch failure that arrived while the
    /// picker was closed still shows.
    pub(super) fn open(&mut self) -> TaskPickerRequest {
        self.shown = true;
        self.opening = self.opening.wrapping_add(1);
        self.query.clear();
        self.highlighted = None;
        self.marks.clear();
        self.prompt.clear();
        self.focus = TaskPickerField::Search;
        self.walk = None;
        let last = self.remembered.last_dispatch.clone();
        self.snippets = last.snippets;
        self.agent = last.agent;
        self.effort = last.effort;
        self.model = last.model.map_or_default(|model| model.as_str().to_owned());
        self.retain_offered();
        self.new_task.forget_drafts();
        self.fetch()
    }

    /// Asks for fresh tasks and options while the previous ones show.
    fn fetch(&mut self) -> TaskPickerRequest {
        let id = TaskPickerFetchId(self.fetch_next);
        self.fetch_next = self.fetch_next.wrapping_add(1);
        self.fetching = Some(id);
        // pwf lists the tasks it added before this fetch.
        self.added_unfetched.clear();
        self.fetch_failure = None;
        TaskPickerRequest::Fetch(id)
    }

    /// Lists a task an add added, which the fetch in flight keeps listing should its listing lack
    /// it.
    fn list_added(&mut self, task: TrackedTask) {
        if self.fetching.is_some() {
            self.added_unfetched.push(task.clone());
        }
        let listing = self.listing.get_or_insert_with(TrackedTaskListing::default);
        listing.tasks.retain(|listed| listed.id != task.id);
        listing.tasks.push(task);
    }

    pub(super) fn close(&mut self) {
        self.shown = false;
        self.notice = None;
        self.walk = None;
    }

    /// Takes what a previous launch remembered.
    pub(super) fn restore(&mut self, mut state: TaskPickerState) {
        if let Some(options) = &self.options {
            state.last_dispatch.retain_offered(options);
        }
        self.remembered = state;
    }

    /// Runs `command`; returns what to ask the desktop, such as a draft of the New task row's task
    /// once it shows.
    pub(super) fn command(
        &mut self,
        command: TaskPickerCommand,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        self.run_command(command, context)
            .or_else(|| self.draft_request(context))
    }

    fn run_command(
        &mut self,
        command: TaskPickerCommand,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        // A failure stays until the search changes or another dispatch begins.
        let keeps_notice = matches!(self.notice, Some(Notice::Failure(_)))
            && !matches!(
                command,
                TaskPickerCommand::SetText {
                    field: TaskPickerField::Search,
                    ..
                } | TaskPickerCommand::Dispatch(_)
                    | TaskPickerCommand::AddNewTask
            );
        if !keeps_notice {
            self.notice = None;
        }
        match command {
            TaskPickerCommand::SetText { field, text } => self.set_text(field, text),
            TaskPickerCommand::Up => self.step(context, -1),
            TaskPickerCommand::Down => self.step(context, 1),
            TaskPickerCommand::First => self.highlight(context, 0),
            TaskPickerCommand::Last => self.highlight(context, usize::MAX),
            TaskPickerCommand::Highlight(index) => self.highlight(context, index),
            TaskPickerCommand::ToggleMark => self.toggle_mark(context),
            TaskPickerCommand::ToggleMarkOf(id) => {
                let listed = self
                    .listing
                    .as_ref()
                    .is_some_and(|listing| listing.tasks.iter().any(|task| task.id == id));
                if listed {
                    self.toggle_mark_of(id);
                }
            }
            TaskPickerCommand::MarkRelated(relation) => self.mark_related(relation, context),
            TaskPickerCommand::ToggleSnippet(index) => self.toggle_snippet(index),
            TaskPickerCommand::CycleAgent { forward } => self.cycle_agent(forward),
            TaskPickerCommand::CycleEffort { forward } => self.cycle_effort(forward),
            TaskPickerCommand::Focus(field) => {
                self.focus = field;
                self.walk = None;
            }
            TaskPickerCommand::WalkRecents { earlier } => self.walk_recents(earlier),
            TaskPickerCommand::ResetOptions => {
                self.snippets.clear();
                self.agent = None;
                self.effort = None;
                self.model.clear();
                self.walk = None;
            }
            TaskPickerCommand::Dispatch(tab) => return self.dispatch(tab, context),
            TaskPickerCommand::AddNewTask => return self.add_new_task(None, context),
            TaskPickerCommand::Close => self.close(),
        }
        None
    }

    /// Applies the desktop's answer; an answer to an abandoned fetch, add, dispatch, or draft does
    /// nothing.
    pub(super) fn reply(
        &mut self,
        reply: TaskPickerReply,
        context: &TaskPickerContext<'_>,
    ) -> Option<TaskPickerRequest> {
        let request = match reply {
            TaskPickerReply::Fetched(fetched) => {
                self.fetched(fetched);
                None
            }
            TaskPickerReply::Dispatched { id, outcome } => self.dispatched(id, outcome),
            TaskPickerReply::Added { id, outcome } => self.added(id, outcome),
            TaskPickerReply::Drafted { id, draft } => {
                self.new_task.drafted(id, draft);
                None
            }
        };
        request.or_else(|| self.draft_request(context))
    }

    /// The rows: the listed tasks, then the New task row while the search has text.
    fn entries(&self, context: &TaskPickerContext<'_>) -> Entries<'_> {
        Entries {
            tasks: self.listing.as_ref().map_or_default(|listing| {
                listing::listed(
                    listing,
                    context.current_project().map(|project| &project.id),
                    &self.query,
                )
            }),
            new_task: self.shows_new_task(),
        }
    }

    /// Whether the New task row shows: once pwf's tasks were read, so a search typed before they
    /// arrive does not offer to add a task that exists, and while the search has text.
    fn shows_new_task(&self) -> bool {
        self.listing.is_some() && !self.query.trim().is_empty()
    }

    /// The highlighted row: the remembered one, else the first.
    fn highlighted_index(&self, entries: &Entries<'_>) -> Option<usize> {
        if entries.is_empty() {
            return None;
        }
        self.highlighted
            .as_ref()
            .and_then(|highlight| entries.position(highlight))
            .or(Some(0))
    }

    /// What the highlighted row shows.
    fn highlighted_entry(&self, context: &TaskPickerContext<'_>) -> Option<Highlight> {
        let entries = self.entries(context);
        entries.at(self.highlighted_index(&entries)?)
    }

    fn highlight(&mut self, context: &TaskPickerContext<'_>, index: usize) {
        let entries = self.entries(context);
        let index = index.min(entries.len().saturating_sub(1));
        if let Some(highlight) = entries.at(index) {
            self.highlighted = Some(highlight);
        }
    }

    fn step(&mut self, context: &TaskPickerContext<'_>, delta: isize) {
        let current = self.highlighted_index(&self.entries(context));
        if let Some(current) = current {
            self.highlight(context, current.saturating_add_signed(delta));
        }
    }

    fn set_text(&mut self, field: TaskPickerField, mut text: String) {
        let (held, chars_max) = match field {
            TaskPickerField::Search => (&mut self.query, TASK_PICKER_QUERY_CHARS_MAX),
            TaskPickerField::Model => (&mut self.model, TASK_PICKER_MODEL_CHARS_MAX),
            TaskPickerField::Prompt => (&mut self.prompt, TASK_PICKER_PROMPT_CHARS_MAX),
        };
        if let Some((cut, _)) = text.char_indices().nth(chars_max) {
            text.truncate(cut);
        }
        // The toolkit reports the text the picker wrote into a field back as a change.
        if text == *held {
            return;
        }
        *held = text;
        match field {
            // A new search highlights its closest match, unless the New task row holds the
            // highlight, as it does while its task is typed.
            TaskPickerField::Search => {
                if self.query.trim().is_empty() {
                    self.highlighted = None;
                    self.new_task.forget_drafts();
                } else if self.highlighted != Some(Highlight::NewTask) {
                    self.highlighted = None;
                }
            }
            TaskPickerField::Model | TaskPickerField::Prompt => self.walk = None,
        }
    }

    fn toggle_mark(&mut self, context: &TaskPickerContext<'_>) {
        let (id, next) = {
            let entries = self.entries(context);
            let Some(index) = self.highlighted_index(&entries) else {
                return;
            };
            // Marking moves on to the next task, never onto the New task row, whose Enter adds.
            let next = entries
                .tasks
                .get(index + 1)
                .map(|entry| Highlight::Task(entry.task.id.clone()));
            match entries.at(index) {
                Some(Highlight::Task(id)) => (id, next),
                Some(Highlight::NewTask) => {
                    self.notice = Some(new_task_unmarkable());
                    return;
                }
                None => return,
            }
        };
        if self.toggle_mark_of(id) && next.is_some() {
            self.highlighted = next;
        }
    }

    /// Marks `id` or unmarks it; returns false when a refusal leaves it as it was.
    fn toggle_mark_of(&mut self, id: AgentTaskId) -> bool {
        if let Some(position) = self.marks.iter().position(|marked| *marked == id) {
            self.marks.remove(position);
        } else if let Some(refusal) = self.mark_refusal(&id) {
            self.notice = Some(Notice::Hint(refusal));
            return false;
        } else {
            self.marks.push(id);
        }
        true
    }

    /// Why `id` cannot join the marks: a session takes a bounded number of one project's tasks.
    fn mark_refusal(&self, id: &AgentTaskId) -> Option<String> {
        let Some(code) = task_project_code(id) else {
            return Some(format!("{id} names no pwf project, which a session needs."));
        };
        if let Some(marked) = self.marks.first()
            && let Some(marked_code) = task_project_code(marked)
            && marked_code != code
        {
            return Some(format!(
                "Marks stay within one project: the marked tasks are {marked_code}'s, and {id} is \
                 {code}'s."
            ));
        }
        (self.marks.len() >= SESSION_TASKS_MAX)
            .then(|| format!("A session takes at most {SESSION_TASKS_MAX} tasks."))
    }

    fn mark_related(&mut self, relation: TaskPickerRelation, context: &TaskPickerContext<'_>) {
        let anchor = match self.highlighted_entry(context) {
            Some(Highlight::Task(id)) => id,
            Some(Highlight::NewTask) => {
                self.notice = Some(new_task_unmarkable());
                return;
            }
            None => return,
        };
        let Some(listing) = &self.listing else {
            return;
        };
        let Some(anchor_task) = listing.tasks.iter().find(|task| task.id == anchor) else {
            return;
        };
        let related = match RelatedMarks::new(listing, anchor_task, relation) {
            Ok(related) => related,
            Err(unrelated) => {
                self.notice = Some(Notice::Hint(match unrelated {
                    related::Unrelated::NoGroup => format!("{anchor} is in no pwf group."),
                    related::Unrelated::NoChain => {
                        format!("{anchor} waits on no listed task, and no listed task waits on it.")
                    }
                }));
                return;
            }
        };
        let unmarked: Vec<AgentTaskId> = related
            .markable
            .iter()
            .filter(|id| !self.marks.contains(id))
            .cloned()
            .collect();
        if self.marks.contains(&anchor) || unmarked.is_empty() {
            self.marks.retain(|marked| !related.tasks.contains(marked));
            return;
        }
        if let Some(refusal) = self.mark_refusal(&anchor) {
            self.notice = Some(Notice::Hint(refusal));
            return;
        }
        let room = SESSION_TASKS_MAX.saturating_sub(self.marks.len());
        self.marks.extend(within_room(unmarked, room, &anchor));
        self.notice = related.left_out_notice(&self.marks);
    }

    fn toggle_snippet(&mut self, index: usize) {
        let Some(options) = &self.options else {
            self.notice = Some(options_pending());
            return;
        };
        let Some(snippet) = options.snippets.get(index) else {
            self.notice = Some(Notice::Hint(format!(
                "pwf offers no snippet {}.",
                index + 1
            )));
            return;
        };
        match self.snippets.iter().position(|on| *on == snippet.id) {
            Some(position) => {
                self.snippets.remove(position);
            }
            None => self.snippets.push(snippet.id.clone()),
        }
    }

    fn cycle_agent(&mut self, forward: bool) {
        let Some(options) = &self.options else {
            self.notice = Some(options_pending());
            return;
        };
        let entries = options::agent_entries(options);
        self.agent = options::cycle(&entries, &self.agent, forward).flatten();
    }

    fn cycle_effort(&mut self, forward: bool) {
        let Some(options) = &self.options else {
            self.notice = Some(options_pending());
            return;
        };
        let entries = options::effort_entries(options);
        self.effort = options::cycle(&entries, &self.effort, forward).flatten();
    }

    fn walk_recents(&mut self, earlier: bool) {
        let field = self.focus;
        let (text, recents): (&mut String, Vec<&str>) = match field {
            TaskPickerField::Search => return,
            TaskPickerField::Model => (
                &mut self.model,
                self.remembered
                    .model_recents
                    .as_slice()
                    .iter()
                    .map(AgentModelName::as_str)
                    .collect(),
            ),
            TaskPickerField::Prompt => (
                &mut self.prompt,
                self.remembered
                    .prompt_recents
                    .as_slice()
                    .iter()
                    .map(AgentPrompt::as_str)
                    .collect(),
            ),
        };
        let walk = self.walk.take().filter(|walk| walk.field == field);
        self.walk = match (walk, earlier) {
            (None, true) => recents.first().map(|recent| RecentsWalk {
                field,
                index: 0,
                draft: std::mem::replace(text, (*recent).to_owned()),
            }),
            (None, false) => None,
            (Some(walk), true) => {
                let index = (walk.index + 1).min(recents.len().saturating_sub(1));
                if let Some(recent) = recents.get(index) {
                    (*recent).clone_into(text);
                }
                Some(RecentsWalk { index, ..walk })
            }
            (Some(walk), false) => match walk.index.checked_sub(1) {
                None => {
                    *text = walk.draft;
                    None
                }
                Some(index) => {
                    if let Some(recent) = recents.get(index) {
                        (*recent).clone_into(text);
                    }
                    Some(RecentsWalk { index, ..walk })
                }
            },
        };
    }

    /// Drops the chosen snippets, agent, and effort that pwf no longer offers.
    fn retain_offered(&mut self) {
        if let Some(options) = &self.options {
            options::retain_offered(
                options,
                &mut self.snippets,
                &mut self.agent,
                &mut self.effort,
            );
        }
    }

    fn fetched(&mut self, fetched: TaskPickerFetched) {
        if self.fetching != Some(fetched.id) {
            return;
        }
        self.fetching = None;
        let added = std::mem::take(&mut self.added_unfetched);
        let tasks_failure = match fetched.tasks {
            Ok(mut listing) => {
                let unlisted: Vec<TrackedTask> = added
                    .into_iter()
                    .filter(|task| !listing.tasks.iter().any(|listed| listed.id == task.id))
                    .collect();
                listing.tasks.extend(unlisted);
                self.marks
                    .retain(|marked| listing.tasks.iter().any(|task| task.id == *marked));
                self.listing = Some(listing);
                None
            }
            Err(reason) => Some(reason),
        };
        let options_failure = match fetched.options {
            Ok(options) => {
                self.remembered.last_dispatch.retain_offered(&options);
                self.options = Some(options);
                self.retain_offered();
                None
            }
            Err(reason) => Some(reason),
        };
        self.fetch_failure = match (tasks_failure, options_failure) {
            (None, None) => None,
            (Some(tasks), Some(options)) if tasks == options => Some(format!(
                "pwf's tasks and session options could not be read: {tasks}"
            )),
            (Some(tasks), Some(options)) => Some(format!(
                "pwf's tasks could not be read: {tasks}\npwf's session options could not be read: \
                 {options}"
            )),
            (Some(tasks), None) => Some(format!("pwf's tasks could not be read: {tasks}")),
            (None, Some(options)) => Some(format!(
                "pwf's session options could not be read: {options}"
            )),
        };
    }
}

/// A task's related tasks, as marking them sees them.
struct RelatedMarks {
    /// Such as `group docs`.
    subject: String,
    /// Those of the task's project, blockers first.
    tasks: Vec<AgentTaskId>,
    /// Those of `tasks` no agent runs.
    markable: Vec<AgentTaskId>,
    running: Vec<AgentTaskId>,
    other_projects: Vec<AgentTaskId>,
}

impl RelatedMarks {
    /// The tasks `relation` relates to `anchor` among `listing`'s.
    fn new(
        listing: &TrackedTaskListing,
        anchor: &TrackedTask,
        relation: TaskPickerRelation,
    ) -> Result<Self, related::Unrelated> {
        let related = related::related(listing, anchor, relation)?;
        let ids = |tasks: &[&TrackedTask]| -> Vec<AgentTaskId> {
            tasks.iter().map(|task| task.id.clone()).collect()
        };
        let (running, markable): (Vec<&TrackedTask>, Vec<&TrackedTask>) =
            related.tasks.iter().partition(|task| task.claim.is_some());
        Ok(Self {
            subject: match (relation, &anchor.group) {
                (TaskPickerRelation::Group, Some(group)) => format!("group {group}"),
                (TaskPickerRelation::Group, None) | (TaskPickerRelation::BlockerChain, _) => {
                    format!("{}'s blocker chain", anchor.id)
                }
            },
            tasks: ids(&related.tasks),
            markable: ids(&markable),
            running: ids(&running),
            other_projects: ids(&related.other_projects),
        })
    }

    /// Says which related tasks `marks` leaves out and why; `None` when it holds them all.
    fn left_out_notice(&self, marks: &[AgentTaskId]) -> Option<Notice> {
        let unmarked = |ids: &[AgentTaskId]| -> Vec<AgentTaskId> {
            ids.iter()
                .filter(|id| !marks.contains(id))
                .cloned()
                .collect()
        };
        let running = unmarked(&self.running);
        let over_limit = !unmarked(&self.markable).is_empty();
        let mut reasons = Vec::new();
        if !running.is_empty() {
            reasons.push(format!("an agent runs {}", ids_list(&running)));
        }
        if !self.other_projects.is_empty() {
            let verb = if self.other_projects.len() == 1 {
                "is"
            } else {
                "are"
            };
            reasons.push(format!(
                "{} {verb} another project's",
                ids_list(&self.other_projects)
            ));
        }
        if over_limit {
            reasons.push(format!("a session takes at most {SESSION_TASKS_MAX} tasks"));
        }
        let total = self.tasks.len() + self.other_projects.len();
        let marked = self.tasks.iter().filter(|id| marks.contains(id)).count();
        (!reasons.is_empty()).then(|| {
            Notice::Hint(format!(
                "Marked {marked} of the {total} tasks in {}: {}.",
                self.subject,
                clauses_list(&reasons)
            ))
        })
    }
}

/// The first `room` of `unmarked` in their order, keeping `anchor` among them in place of the
/// last when it would not fit.
fn within_room(
    mut unmarked: Vec<AgentTaskId>,
    room: usize,
    anchor: &AgentTaskId,
) -> Vec<AgentTaskId> {
    if unmarked.len() <= room {
        return unmarked;
    }
    let anchor_left_out = unmarked.iter().skip(room).any(|id| id == anchor);
    unmarked.truncate(room);
    if anchor_left_out && unmarked.pop().is_some() {
        unmarked.push(anchor.clone());
    }
    unmarked
}

/// Such as `a, and b`, which keeps clauses apart where `a and b` would run them together.
fn clauses_list(clauses: &[String]) -> String {
    match clauses {
        [rest @ .., last] if !rest.is_empty() => format!("{}, and {last}", rest.join(", ")),
        _ => clauses.concat(),
    }
}

fn ids_list(ids: &[AgentTaskId]) -> String {
    words_list(&ids.iter().map(ToString::to_string).collect::<Vec<_>>())
}

/// Such as `a, b, and c`.
fn words_list(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

fn new_task_unmarkable() -> Notice {
    Notice::Hint(
        "The new task is not in pwf yet; Enter adds it and starts it with the marked tasks."
            .to_owned(),
    )
}

fn options_pending() -> Notice {
    Notice::Hint("pwf's session options have not loaded yet.".to_owned())
}

impl WindowShell {
    /// Shows the task picker over the stage and asks the desktop for fresh tasks and options,
    /// hiding the palette when a tab can take its place. Only the session window, which shows
    /// profile tabs, has a task picker: returns false for other windows and a closing one.
    pub fn open_task_picker(&mut self) -> bool {
        if self.closing || !self.capabilities.task_picker {
            return false;
        }
        if !self.task_picker.is_shown() {
            if self.palette_shown() && self.picker_closable() {
                self.dismiss_picker();
            }
            let request = self.task_picker.open();
            self.send_task_picker_request(Some(request));
        }
        true
    }

    pub fn close_task_picker(&mut self) {
        self.task_picker.close();
    }

    /// Hides the task picker while it shows, and otherwise opens it as
    /// [`Self::open_task_picker`] does; returns false for a window without one.
    pub fn toggle_task_picker(&mut self) -> bool {
        if self.task_picker_shown() {
            self.close_task_picker();
            true
        } else {
            self.open_task_picker()
        }
    }

    #[must_use]
    pub const fn task_picker_shown(&self) -> bool {
        !self.closing && self.task_picker.is_shown()
    }

    /// What the task picker shows; `None` while it is hidden.
    #[must_use]
    pub fn task_picker_view(&self) -> Option<TaskPickerView> {
        self.task_picker_shown()
            .then(|| self.task_picker.view(&self.task_picker_context()))
    }

    pub fn task_picker_command(&mut self, command: TaskPickerCommand) {
        if !self.task_picker_shown() {
            return;
        }
        let request = self.with_task_picker(|picker, context| picker.command(command, context));
        self.send_task_picker_request(request);
    }

    pub(super) fn task_picker_reply(&mut self, reply: TaskPickerReply) {
        let request = self.with_task_picker(|picker, context| picker.reply(reply, context));
        self.send_task_picker_request(request);
    }

    /// Lets the shown picker follow the tab behind it, such as by drafting its New task row's task
    /// in that tab's project.
    pub(super) fn follow_task_picker_context(&mut self) {
        if self.task_picker_shown() {
            let request = self.with_task_picker(TaskPicker::draft_request);
            self.send_task_picker_request(request);
        }
    }

    /// Runs `act` on the picker with what the window shows behind it.
    pub(super) fn with_task_picker<T>(
        &mut self,
        act: impl FnOnce(&mut TaskPicker, &TaskPickerContext<'_>) -> T,
    ) -> T {
        self.with_lifted(
            |shell| &mut shell.task_picker,
            |picker, shell| act(picker, &shell.task_picker_context()),
        )
    }

    /// Takes what the task picker remembered at a previous launch.
    pub fn restore_task_picker(&mut self, state: TaskPickerState) {
        self.task_picker.restore(state);
    }

    pub(super) fn task_picker_context(&self) -> TaskPickerContext<'_> {
        TaskPickerContext {
            projects: self
                .catalog
                .iter()
                .flat_map(|catalog| &catalog.sessions)
                .map(|entry| &entry.project)
                .collect(),
            tab: self
                .tabs
                .shown_in_row()
                .and_then(|id| self.tabs.session(id))
                .map(|tab| TaskPickerCurrentTab {
                    session: tab.session(),
                    project: self.current_project(tab).map(|project| TaskPickerProject {
                        id: project.id,
                        name: project.name,
                    }),
                }),
        }
    }

    pub(super) fn send_task_picker_request(&self, request: Option<TaskPickerRequest>) {
        if let Some(request) = request {
            self.send(ShellEvent::TaskPicker(request));
        }
    }
}

#[cfg(test)]
mod tests;
