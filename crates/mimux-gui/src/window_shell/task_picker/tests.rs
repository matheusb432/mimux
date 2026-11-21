use mimux_models::{
    ProjectName,
    agents::AgentHarness,
    task_session::{AgentAccountName, TaskSessionAgent, TaskSessionDefaults, TaskSessionSnippet},
    task_tracker::{
        TrackedTask, TrackedTaskBody, TrackedTaskBoxName, TrackedTaskClaim, TrackedTaskClaimAgent,
        TrackedTaskGroup, TrackedTaskShorthand, TrackedTaskTier, TrackedTaskTitle,
    },
};

use super::*;
use crate::test_fixtures::{local, project_id, remote, session_name};

mod dispatch;
mod listing;
mod new_task;
mod options;
mod related;

fn id(raw: &str) -> AgentTaskId {
    AgentTaskId::try_new(raw.to_owned()).unwrap()
}

fn snippet(raw: &str) -> TaskSessionSnippetId {
    TaskSessionSnippetId::try_new(raw.to_owned()).unwrap()
}

fn account(name: &str) -> AgentAccountName {
    AgentAccountName::try_new(name.to_owned()).unwrap()
}

fn model(name: &str) -> AgentModelName {
    AgentModelName::try_new(name.to_owned()).unwrap()
}

fn task(raw_id: &str, title: &str, created_on: &str) -> TrackedTask {
    TrackedTask {
        id: id(raw_id),
        title: TrackedTaskTitle::try_new(title.to_owned()).unwrap(),
        effort: None,
        priority: None,
        created_on: created_on.parse().unwrap(),
        blocked_by: Vec::new(),
        claim: None,
        group: None,
        body: TrackedTaskBody::from_text(format!("# {title}")),
    }
}

/// `ALP`, `BET`, and `GAM` are mimux projects; `ZED` is not. `GAM-0001` waits on `BET-0003` and
/// on the done `GAM-0000`, which pwf no longer lists. Both `ALP` tasks and `BET-0003` are in
/// their projects' `export` groups.
fn listing() -> TrackedTaskListing {
    TrackedTaskListing {
        tasks: vec![
            grouped(
                task("ALP-0010", "draft the export format", "2026-10-01"),
                "export",
            ),
            TrackedTask {
                group: Some(group("export")),
                effort: Some(TrackedTaskTier::Medium),
                priority: Some(TrackedTaskTier::High),
                claim: Some(TrackedTaskClaim {
                    agent: TrackedTaskClaimAgent::try_new("claude".to_owned()).unwrap(),
                    box_name: Some(TrackedTaskBoxName::try_new("desk".to_owned()).unwrap()),
                }),
                ..task("ALP-0012", "merge duplicate rows", "2026-11-02")
            },
            grouped(task("BET-0003", "archive totals", "2026-11-05"), "export"),
            task("BET-0004", "archive export", "2026-11-05"),
            TrackedTask {
                blocked_by: vec![id("BET-0003"), id("GAM-0000")],
                ..task("GAM-0001", "notes cleanup", "2026-10-20")
            },
            task("ZED-0002", "orphan task", "2026-09-01"),
        ],
        skipped_task_count: 0,
    }
}

fn group(path: &str) -> TrackedTaskGroup {
    TrackedTaskGroup::try_new(path.to_owned()).unwrap()
}

fn grouped(task: TrackedTask, path: &str) -> TrackedTask {
    TrackedTask {
        group: Some(group(path)),
        ..task
    }
}

fn options() -> TaskSessionOptions {
    let text = |text: &str| Some(text.to_owned());
    TaskSessionOptions {
        snippets: vec![
            TaskSessionSnippet {
                id: snippet("w"),
                text: None,
            },
            TaskSessionSnippet {
                id: snippet("g"),
                text: text("Commit as you go."),
            },
            TaskSessionSnippet {
                id: snippet("s"),
                text: text("Summarize at the end."),
            },
            TaskSessionSnippet {
                id: snippet("sub"),
                text: text("Use subagents."),
            },
        ],
        agents: vec![
            TaskSessionAgent {
                harness: AgentHarness::ClaudeCode,
                accounts: vec![account("personal"), account("work")],
            },
            TaskSessionAgent {
                harness: AgentHarness::Codex,
                accounts: Vec::new(),
            },
        ],
        efforts: TaskSessionEffort::ALL.to_vec(),
        defaults: TaskSessionDefaults {
            agent: AgentChoice {
                harness: AgentHarness::ClaudeCode,
                account: Some(account("personal")),
            },
            model: Some(model("opus")),
            effort: TaskSessionEffort::Xhigh,
            model_efforts: Vec::new(),
            effort_fallback: TaskSessionEffort::High,
        },
    }
}

/// The picker over `alpha`, a session of `ALP` on this machine.
struct Fixture {
    picker: TaskPicker,
    projects: Vec<ProjectId>,
    tab: Option<(HostSession, Option<ProjectId>)>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            picker: TaskPicker::default(),
            projects: vec![project_id("ALP"), project_id("BET"), project_id("GAM")],
            tab: Some((local("alpha"), Some(project_id("ALP")))),
        }
    }

    fn run(&mut self, command: TaskPickerCommand) -> Option<TaskPickerRequest> {
        self.picker
            .command(command, &context(&self.projects, self.tab.as_ref()))
    }

    fn view(&self) -> TaskPickerView {
        self.picker
            .view(&context(&self.projects, self.tab.as_ref()))
    }

    /// Opens the picker; returns its fetch.
    fn open(&mut self) -> TaskPickerFetchId {
        match self.picker.open() {
            TaskPickerRequest::Fetch(id) => Some(id),
            _ => None,
        }
        .unwrap()
    }

    /// Opens the picker and answers its fetch with [`listing`] and [`options`].
    fn open_loaded(&mut self) {
        let id = self.open();
        self.fetched(id, Ok(listing()), Ok(options()));
    }

    fn fetched(
        &mut self,
        id: TaskPickerFetchId,
        tasks: Result<TrackedTaskListing, String>,
        options: Result<TaskSessionOptions, String>,
    ) {
        let request = self.reply(TaskPickerReply::Fetched(TaskPickerFetched {
            id,
            tasks,
            options,
        }));
        assert_eq!(request, None);
    }

    fn reply(&mut self, reply: TaskPickerReply) -> Option<TaskPickerRequest> {
        self.picker
            .reply(reply, &context(&self.projects, self.tab.as_ref()))
    }

    /// The rows' task IDs, and `+ <title>` for the New task row.
    fn rows(&self) -> Vec<String> {
        self.view().rows.iter().map(row_text).collect()
    }

    fn task_rows(&self) -> Vec<TaskPickerTaskRow> {
        self.view()
            .rows
            .into_iter()
            .filter_map(|row| match row {
                TaskPickerRow::Task(row) => Some(row),
                TaskPickerRow::NewTask(_) => None,
            })
            .collect()
    }

    fn new_task_preview(&self) -> TaskPickerNewTaskPreview {
        match self.view().preview {
            Some(TaskPickerPreview::NewTask(preview)) => Some(preview),
            _ => None,
        }
        .unwrap()
    }

    fn highlighted(&self) -> String {
        row_text(self.view().highlighted_row().unwrap())
    }

    fn command_line(&self) -> TaskPickerCommandLine {
        self.view().command_line
    }

    fn notice(&self) -> Option<Notice> {
        self.view().notice
    }

    fn type_text(&mut self, field: TaskPickerField, text: &str) {
        assert_eq!(
            self.run(TaskPickerCommand::SetText {
                field,
                text: text.to_owned(),
            }),
            None
        );
    }

    /// Types `text` into the search; returns the draft it asks for.
    fn search(&mut self, text: &str) -> Option<TaskPickerDraftRequest> {
        match self.run(TaskPickerCommand::SetText {
            field: TaskPickerField::Search,
            text: text.to_owned(),
        })? {
            TaskPickerRequest::Draft(draft) => Some(draft),
            _ => None,
        }
    }

    /// Runs `command`, which adds the New task row's task; returns the add.
    fn add(&mut self, command: TaskPickerCommand) -> TaskPickerAdd {
        match self.run(command) {
            Some(TaskPickerRequest::Add(add)) => Some(add),
            _ => None,
        }
        .unwrap()
    }

    fn added(
        &mut self,
        add: &TaskPickerAdd,
        outcome: Result<TrackedTask, TaskPickerAddFailure>,
    ) -> Option<TaskPickerRequest> {
        self.reply(TaskPickerReply::Added {
            id: add.id,
            outcome,
        })
    }

    fn dispatch(&mut self, tab: TaskPickerTab) -> Option<TaskPickerDispatch> {
        match self.run(TaskPickerCommand::Dispatch(tab))? {
            TaskPickerRequest::Dispatch(dispatch) => Some(dispatch),
            _ => None,
        }
    }

    fn answer(
        &mut self,
        id: TaskPickerDispatchId,
        outcome: TaskPickerDispatchOutcome,
    ) -> Option<TaskPickerRequest> {
        self.reply(TaskPickerReply::Dispatched { id, outcome })
    }
}

fn row_text(row: &TaskPickerRow) -> String {
    match row {
        TaskPickerRow::Task(row) => row.id.text.clone(),
        TaskPickerRow::NewTask(row) => format!("+ {}", row.title),
    }
}

/// A project named after its ID in lowercase, such as `alp` for `ALP`.
fn named(project: &ProjectId) -> TaskPickerProject {
    TaskPickerProject {
        id: project.clone(),
        name: ProjectName::try_new(project.as_ref().to_lowercase()).unwrap(),
    }
}

fn context<'a>(
    projects: &'a [ProjectId],
    tab: Option<&'a (HostSession, Option<ProjectId>)>,
) -> TaskPickerContext<'a> {
    TaskPickerContext {
        projects: projects.iter().collect(),
        tab: tab.map(|(session, project)| TaskPickerCurrentTab {
            session,
            project: project.as_ref().map(named),
        }),
    }
}

fn ready(line: &str) -> TaskPickerCommandLine {
    TaskPickerCommandLine::Ready(line.to_owned())
}
