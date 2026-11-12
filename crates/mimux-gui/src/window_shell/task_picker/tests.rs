use mimux_models::{
    ProjectName,
    agents::AgentHarness,
    task_session::{AgentAccountName, TaskSessionAgent, TaskSessionDefaults, TaskSessionSnippet},
    task_tracker::{
        TrackedTask, TrackedTaskBody, TrackedTaskBoxName, TrackedTaskClaim, TrackedTaskClaimAgent,
        TrackedTaskShorthand, TrackedTaskTier, TrackedTaskTitle,
    },
};

use super::*;
use crate::test_fixtures::{local, project_id, remote, session_name};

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
        body: TrackedTaskBody::from_text(format!("# {title}")),
    }
}

/// `ALP`, `BET`, and `GAM` are mimux projects; `ZED` is not. `GAM-0001` waits on `BET-0003` and
/// on the done `GAM-0000`, which pwf no longer lists.
fn listing() -> TrackedTaskListing {
    TrackedTaskListing {
        tasks: vec![
            task("ALP-0010", "draft the export format", "2026-10-01"),
            TrackedTask {
                effort: Some(TrackedTaskTier::Medium),
                priority: Some(TrackedTaskTier::High),
                claim: Some(TrackedTaskClaim {
                    agent: TrackedTaskClaimAgent::try_new("claude".to_owned()).unwrap(),
                    box_name: Some(TrackedTaskBoxName::try_new("desk".to_owned()).unwrap()),
                }),
                ..task("ALP-0012", "merge duplicate rows", "2026-11-02")
            },
            task("BET-0003", "archive totals", "2026-11-05"),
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

/// What the New task row's Enter runs once pwf adds an `ALP` task.
fn ready_once_added(before: &str, after: &str) -> TaskPickerCommandLine {
    TaskPickerCommandLine::ReadyOnceAdded {
        before: before.to_owned(),
        placeholder: "‹new ALP task›".to_owned(),
        after: after.to_owned(),
    }
}

fn draft(title: &str, body: &str) -> TrackedTaskDraft {
    TrackedTaskDraft {
        title: TrackedTaskTitle::try_new(title.to_owned()).unwrap(),
        body: TrackedTaskBody::from_text(body.to_owned()),
    }
}

fn dispatch_of(request: Option<TaskPickerRequest>) -> TaskPickerDispatch {
    match request {
        Some(TaskPickerRequest::Dispatch(dispatch)) => Some(dispatch),
        _ => None,
    }
    .unwrap()
}

fn hint_labels(view: &TaskPickerView) -> Vec<&str> {
    view.hints.iter().map(|hint| hint.label.as_str()).collect()
}

#[test]
fn the_shown_tabs_project_leads_then_tasks_go_newest_first_and_by_id_from_the_highest() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    assert_eq!(
        fixture.rows(),
        [
            "ALP-0012", "ALP-0010", "BET-0004", "BET-0003", "GAM-0001", "ZED-0002"
        ]
    );

    fixture.tab = None;
    assert_eq!(
        fixture.rows(),
        [
            "BET-0004", "BET-0003", "ALP-0012", "GAM-0001", "ALP-0010", "ZED-0002"
        ]
    );
    let view = fixture.view();
    assert_eq!(view.highlighted, Some(0));
    assert!(view.rows[0].is_highlighted());
    assert_eq!(view.empty, None);
    assert_eq!(view.fetch, TaskPickerFetchState::Loaded);
}

#[test]
fn rows_and_the_preview_show_claims_listed_blockers_and_the_body() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let rows = fixture.task_rows();
    let claimed = &rows[0];
    assert_eq!(
        (claimed.effort, claimed.priority, claimed.running.as_deref()),
        (
            Some(TrackedTaskTier::Medium),
            Some(TrackedTaskTier::High),
            Some("claude on desk")
        )
    );
    assert_eq!(rows[4].waiting_on, [id("BET-0003")]);
    assert_eq!(
        fixture.view().preview,
        Some(TaskPickerPreview::Task(TaskPickerTaskPreview {
            task: id("ALP-0012"),
            title: "merge duplicate rows".to_owned(),
            effort: Some(TrackedTaskTier::Medium),
            priority: Some(TrackedTaskTier::High),
            created_on: "2026-11-02".to_owned(),
            running: Some("claude on desk".to_owned()),
            waiting_on: Vec::new(),
            body: "# merge duplicate rows".to_owned(),
            body_cut: false,
        }))
    );
}

#[test]
fn a_search_ranks_by_match_before_project_and_age_and_highlights_the_closest() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Down);
    for query in ["bet3", "BET-0003", "bet-3", "bet 3"] {
        fixture.type_text(TaskPickerField::Search, query);
        assert_eq!(fixture.highlighted(), "BET-0003", "{query:?}");
    }
    fixture.type_text(TaskPickerField::Search, "archive");
    assert_eq!(fixture.rows(), ["BET-0004", "BET-0003", "+ archive"]);
    assert_eq!(
        fixture.task_rows()[0].title.positions,
        [0, 1, 2, 3, 4, 5, 6]
    );
}

#[test]
fn the_highlight_moves_within_the_rows() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Up);
    assert_eq!(fixture.highlighted(), "ALP-0012");
    fixture.run(TaskPickerCommand::Last);
    assert_eq!(fixture.highlighted(), "ZED-0002");
    fixture.run(TaskPickerCommand::Down);
    assert_eq!(fixture.highlighted(), "ZED-0002");
    fixture.run(TaskPickerCommand::Highlight(2));
    assert_eq!(fixture.highlighted(), "BET-0004");
    fixture.run(TaskPickerCommand::First);
    assert_eq!(fixture.highlighted(), "ALP-0012");
}

#[test]
fn marks_stay_within_one_project_and_dispatch_together_in_marking_order() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Highlight(1));
    fixture.run(TaskPickerCommand::ToggleMark);
    assert_eq!(fixture.highlighted(), "BET-0004", "marking moves down");
    fixture.run(TaskPickerCommand::ToggleMark);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "Marks stay within one project: the marked tasks are ALP's, and BET-0004 is BET's."
                .to_owned()
        ))
    );
    assert_eq!(
        fixture.highlighted(),
        "BET-0004",
        "a refused mark stays put"
    );
    fixture.run(TaskPickerCommand::First);
    fixture.run(TaskPickerCommand::ToggleMark);

    assert_eq!(
        fixture
            .task_rows()
            .iter()
            .filter(|row| row.marked)
            .map(|row| row.id.text.as_str())
            .collect::<Vec<_>>(),
        ["ALP-0012", "ALP-0010"]
    );
    let view = fixture.view();
    assert_eq!(view.notice, None);
    assert_eq!(view.command_line, ready("pwf session ALP-0010,ALP-0012 -y"));

    fixture.run(TaskPickerCommand::First);
    fixture.run(TaskPickerCommand::ToggleMark);
    assert_eq!(fixture.command_line(), ready("pwf session ALP-0010 -y"));
}

#[test]
fn snippets_toggle_by_position_and_pass_in_pwfs_order() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    for position in [3, 0, 1, 2, 2] {
        fixture.run(TaskPickerCommand::ToggleSnippet(position));
    }
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        ready("pwf session ALP-0012 -y -w:w,g,sub")
    );
    assert_eq!(
        view.snippets[1],
        TaskPickerSnippetChip {
            number: Some(2),
            id: snippet("g"),
            on: true,
            tooltip: Some("Commit as you go.".to_owned()),
        }
    );
    assert_eq!(
        view.snippets.iter().map(|chip| chip.on).collect::<Vec<_>>(),
        [true, true, false, true]
    );

    fixture.run(TaskPickerCommand::ToggleSnippet(4));
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint("pwf offers no snippet 5.".to_owned()))
    );
}

#[test]
fn agent_and_effort_cycle_from_pwfs_default_both_ways_and_wrap() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let agent = |fixture: &Fixture| fixture.view().agent.label;
    assert_eq!(
        fixture.view().agent,
        TaskPickerChip {
            label: "default".to_owned(),
            tooltip: Some("pwf's default agent, claude:personal".to_owned()),
        }
    );
    let mut forward = Vec::new();
    for _ in 0..5 {
        fixture.run(TaskPickerCommand::CycleAgent { forward: true });
        forward.push(agent(&fixture));
    }
    assert_eq!(
        forward,
        [
            "claude",
            "claude:personal",
            "claude:work",
            "codex",
            "default"
        ]
    );
    fixture.run(TaskPickerCommand::CycleAgent { forward: false });
    assert_eq!(agent(&fixture), "codex");
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a codex")
    );

    fixture.run(TaskPickerCommand::CycleEffort { forward: false });
    assert_eq!(fixture.view().effort.label, "max");
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    assert_eq!(fixture.view().effort.label, "default");
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a codex -e low")
    );
}

#[test]
fn reset_returns_every_option_to_pwfs_defaults_and_keeps_the_prompt() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(0));
    fixture.run(TaskPickerCommand::CycleAgent { forward: true });
    fixture.run(TaskPickerCommand::CycleEffort { forward: true });
    fixture.type_text(TaskPickerField::Model, "sonnet");
    fixture.type_text(TaskPickerField::Prompt, "Start with the tests");
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -a claude -w:w -p 'Start with the tests' -m sonnet -e low")
    );

    fixture.run(TaskPickerCommand::ResetOptions);
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        ready("pwf session ALP-0012 -y -p 'Start with the tests'")
    );
    assert_eq!(
        (
            view.agent.label.as_str(),
            view.effort.label.as_str(),
            view.model.text.as_str()
        ),
        ("default", "default", "")
    );
    assert!(view.snippets.iter().all(|chip| !chip.on));
}

#[test]
fn an_invalid_model_or_prompt_blocks_the_dispatch_and_says_why() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.type_text(TaskPickerField::Model, "--dangerously-skip-permissions");
    let reason = "The model is a model name, which does not start with '-'.";
    let view = fixture.view();
    assert_eq!(view.model.error.as_deref(), Some(reason));
    assert_eq!(
        view.command_line,
        TaskPickerCommandLine::Blocked(reason.to_owned())
    );
    assert_eq!(fixture.dispatch(TaskPickerTab::New), None);
    assert_eq!(fixture.notice(), Some(Notice::Failure(reason.to_owned())));

    fixture.type_text(TaskPickerField::Model, "  ");
    fixture.type_text(TaskPickerField::Prompt, "two\nlines");
    assert_eq!(fixture.dispatch(TaskPickerTab::Current), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "The prompt is text on one line, without tabs or other control characters.".to_owned()
        ))
    );
    assert_eq!(fixture.view().model.error, None, "blank leaves pwf's model");
}

#[test]
fn each_enter_names_where_its_command_runs() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let new_tab = fixture.dispatch(TaskPickerTab::New).unwrap();
    assert_eq!(new_tab.session.shell_line(), "pwf session ALP-0012 -y");
    assert_eq!(
        new_tab.target,
        TaskPickerTarget::NewSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(local("alpha")),
        }
    );
    assert!(fixture.view().pending);
    fixture.answer(
        new_tab.id,
        TaskPickerDispatchOutcome::Failed("invented".to_owned()),
    );

    let background = fixture.dispatch(TaskPickerTab::NewInBackground).unwrap();
    assert_eq!(
        background.target,
        TaskPickerTarget::NewSession {
            project: project_id("ALP"),
            show: false,
            insert_after: Some(local("alpha")),
        }
    );
    fixture.answer(
        background.id,
        TaskPickerDispatchOutcome::Failed("invented".to_owned()),
    );

    let current = fixture.dispatch(TaskPickerTab::Current).unwrap();
    assert_eq!(
        current.target,
        TaskPickerTarget::CurrentSession(local("alpha"))
    );
}

#[test]
fn a_task_without_a_mimux_project_runs_only_in_the_tab_behind() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Last);
    for tab in [TaskPickerTab::New, TaskPickerTab::NewInBackground] {
        assert_eq!(fixture.dispatch(tab), None);
        assert_eq!(
            fixture.notice(),
            Some(Notice::Hint(
                "No mimux project is ZED, so ZED-0002 can run only in this tab, with Ctrl+Enter."
                    .to_owned()
            ))
        );
    }
    let current = fixture.dispatch(TaskPickerTab::Current).unwrap();
    assert_eq!(current.session.shell_line(), "pwf session ZED-0002 -y");
}

#[test]
fn the_tab_behind_runs_the_command_only_when_it_shows_a_session_on_this_machine() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.tab = Some((remote("notebook", "alpha"), Some(project_id("ALP"))));
    assert_eq!(fixture.dispatch(TaskPickerTab::Current), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "This tab shows a session on notebook, and the picker runs pwf on this machine only."
                .to_owned()
        ))
    );
    assert_eq!(
        fixture
            .dispatch(TaskPickerTab::New)
            .map(|dispatch| dispatch.target),
        Some(TaskPickerTarget::NewSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(fixture.tab.clone().unwrap().0),
        }),
        "a new tab still runs on this machine"
    );

    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.tab = None;
    assert_eq!(fixture.dispatch(TaskPickerTab::Current), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "No session tab is behind the picker; Enter starts a new one.".to_owned()
        ))
    );
}

#[test]
fn a_started_dispatch_closes_the_picker_and_the_next_opening_starts_from_its_options() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(1));
    fixture.run(TaskPickerCommand::CycleAgent { forward: true });
    fixture.type_text(TaskPickerField::Model, "sonnet");
    fixture.type_text(TaskPickerField::Prompt, "Start with the tests");
    fixture.run(TaskPickerCommand::ToggleMark);
    let dispatch = fixture.dispatch(TaskPickerTab::Current).unwrap();

    let saved = fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Started);
    let last_dispatch = TaskPickerChoices {
        snippets: vec![snippet("g")],
        agent: Some(AgentChoice {
            harness: AgentHarness::ClaudeCode,
            account: None,
        }),
        effort: None,
        model: Some(model("sonnet")),
    };
    assert_eq!(
        saved,
        Some(TaskPickerRequest::Save(TaskPickerState {
            last_dispatch,
            model_recents: TaskPickerRecents::new([model("sonnet")]),
            prompt_recents: TaskPickerRecents::new([AgentPrompt::try_new(
                "Start with the tests".to_owned()
            )
            .unwrap()]),
        }))
    );
    assert!(!fixture.picker.is_shown());

    fixture.open();
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        ready("pwf session ALP-0012 -y -a claude -w:g -m sonnet"),
        "the prompt and marks start empty"
    );
    assert_eq!(view.fetch, TaskPickerFetchState::Loading);
}

#[test]
fn a_background_dispatch_keeps_the_picker_and_its_options_and_unmarks_its_tasks() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(0));
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.run(TaskPickerCommand::ToggleMark);
    let dispatch = fixture.dispatch(TaskPickerTab::NewInBackground).unwrap();
    assert_eq!(
        dispatch.session.shell_line(),
        "pwf session ALP-0012,ALP-0010 -y -w:w"
    );

    fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Started);
    let view = fixture.view();
    assert!(fixture.picker.is_shown());
    assert!(fixture.task_rows().iter().all(|row| !row.marked));
    assert_eq!(
        view.notice,
        Some(Notice::Success(
            "Started ALP-0012, ALP-0010 in a new tab.".to_owned()
        ))
    );
    assert_eq!(view.command_line, ready("pwf session BET-0004 -y -w:w"));
}

#[test]
fn a_new_tab_follows_the_tab_behind_only_within_its_project() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.type_text(TaskPickerField::Search, "BET-0003");
    let dispatch = fixture.dispatch(TaskPickerTab::New).unwrap();
    assert_eq!(
        dispatch.target,
        TaskPickerTarget::NewSession {
            project: project_id("BET"),
            show: true,
            insert_after: None,
        },
        "alpha's tab is ALP's, and tabs keep together by project"
    );
}

#[test]
fn a_new_session_whose_tab_did_not_open_keeps_the_picker_and_remembers_its_options() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(1));
    let dispatch = fixture.dispatch(TaskPickerTab::New).unwrap();

    let saved = fixture.answer(
        dispatch.id,
        TaskPickerDispatchOutcome::StartedWithoutTab {
            session: session_name("alpha-2"),
            reason: "invented".to_owned(),
        },
    );
    assert!(matches!(saved, Some(TaskPickerRequest::Save(_))));
    assert!(fixture.picker.is_shown());
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "ALP-0012 started in alpha-2, but its tab did not open: invented".to_owned()
        ))
    );
}

#[test]
fn a_busy_session_keeps_the_picker_open_and_one_dispatch_runs_at_a_time() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let earlier = fixture.dispatch(TaskPickerTab::Current).unwrap();
    fixture.answer(
        earlier.id,
        TaskPickerDispatchOutcome::Failed("invented".to_owned()),
    );
    let dispatch = fixture.dispatch(TaskPickerTab::Current).unwrap();
    assert_eq!(fixture.dispatch(TaskPickerTab::New), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint("Wait for ALP-0012 to start.".to_owned()))
    );

    assert_eq!(
        fixture.answer(earlier.id, TaskPickerDispatchOutcome::Started),
        None
    );
    assert!(
        fixture.view().pending,
        "an earlier dispatch's answer does nothing"
    );

    assert_eq!(
        fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Busy),
        None
    );
    let view = fixture.view();
    assert!(fixture.picker.is_shown());
    assert!(!view.pending);
    assert_eq!(
        view.notice,
        Some(Notice::Failure(
            "alpha is running a program, so ALP-0012 did not start; try again once its shell is \
             idle."
                .to_owned()
        ))
    );
    fixture.run(TaskPickerCommand::Down);
    assert!(
        matches!(fixture.notice(), Some(Notice::Failure(_))),
        "a failure outlasts moving"
    );
    assert!(fixture.dispatch(TaskPickerTab::Current).is_some());
}

#[test]
fn fields_walk_their_recent_values_and_esc_returns_to_the_search() {
    let mut fixture = Fixture::new();
    fixture.picker.restore(TaskPickerState {
        model_recents: TaskPickerRecents::new([model("sonnet"), model("opus")]),
        ..TaskPickerState::default()
    });
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Model));
    fixture.type_text(TaskPickerField::Model, "hai");
    let model_text = |fixture: &Fixture| fixture.view().model.text;
    let mut walked = Vec::new();
    for earlier in [true, true, true, false, false, false] {
        fixture.run(TaskPickerCommand::WalkRecents { earlier });
        walked.push(model_text(&fixture));
    }
    assert_eq!(walked, ["sonnet", "opus", "opus", "sonnet", "hai", "hai"]);

    let view = fixture.view();
    assert_eq!(view.focus, TaskPickerField::Model);
    assert_eq!(
        view.hints.last().map(|hint| hint.label.as_str()),
        Some("search")
    );
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Prompt));
    fixture.run(TaskPickerCommand::WalkRecents { earlier: true });
    assert_eq!(fixture.view().prompt.text, "", "the prompt has no recents");
    fixture.run(TaskPickerCommand::Focus(TaskPickerField::Search));
    assert_eq!(fixture.view().focus, TaskPickerField::Search);
    fixture.run(TaskPickerCommand::Close);
    assert!(!fixture.picker.is_shown());
}

#[test]
fn recents_keep_each_value_once_most_recent_first_up_to_their_bound() {
    let mut recents: TaskPickerRecents<u8, 3> = TaskPickerRecents::new([1, 2, 1, 3, 4]);
    assert_eq!(recents.as_slice(), [1, 2, 3]);
    recents.remember(3);
    assert_eq!(recents.as_slice(), [3, 1, 2]);
    recents.remember(9);
    assert_eq!(recents.as_slice(), [9, 3, 1]);
}

#[test]
fn saved_choices_pwf_no_longer_offers_are_dropped_once_its_options_arrive() {
    let mut fixture = Fixture::new();
    fixture.picker.restore(TaskPickerState {
        last_dispatch: TaskPickerChoices {
            snippets: vec![snippet("gone"), snippet("g")],
            agent: Some(AgentChoice {
                harness: AgentHarness::ClaudeCode,
                account: Some(account("removed")),
            }),
            effort: Some(TaskSessionEffort::High),
            model: Some(model("opus")),
        },
        ..TaskPickerState::default()
    });
    let fetch = fixture.open();
    assert_eq!(
        fixture.dispatch(TaskPickerTab::New),
        None,
        "nothing runs before pwf's options arrive"
    );
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "pwf's session options have not loaded yet.".to_owned()
        ))
    );

    let mut offered = options();
    offered
        .efforts
        .retain(|effort| *effort != TaskSessionEffort::High);
    fixture.fetched(fetch, Ok(listing()), Ok(offered));
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y -w:g -m opus")
    );
    let dispatch = fixture.dispatch(TaskPickerTab::New).unwrap();
    let saved = fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Started);
    assert!(matches!(
        saved,
        Some(TaskPickerRequest::Save(state))
            if state.last_dispatch.agent.is_none() && state.last_dispatch.snippets == [snippet("g")]
    ));
}

#[test]
fn a_failed_fetch_says_why_and_keeps_the_previous_tasks() {
    let mut fixture = Fixture::new();
    let first = fixture.open();
    fixture.fetched(first, Err("pwf is not installed".to_owned()), Ok(options()));
    let view = fixture.view();
    assert_eq!(view.empty.as_deref(), Some("No tasks to show."));
    assert_eq!(
        view.fetch,
        TaskPickerFetchState::Failed(
            "pwf's tasks could not be read: pwf is not installed".to_owned()
        )
    );

    fixture.picker.close();
    let second = fixture.open();
    assert_eq!(
        fixture.view().empty.as_deref(),
        Some("Reading pwf's tasks…")
    );
    fixture.fetched(
        second,
        Ok(TrackedTaskListing {
            skipped_task_count: 2,
            ..listing()
        }),
        Ok(options()),
    );
    assert_eq!(fixture.view().skipped_tasks, Some(2));

    fixture.picker.close();
    let third = fixture.open();
    assert_eq!(fixture.view().fetch, TaskPickerFetchState::Loading);
    assert_eq!(fixture.rows().len(), 6, "the previous tasks show meanwhile");
    fixture.fetched(
        third,
        Err("the server is unreachable".to_owned()),
        Err("the server is unreachable".to_owned()),
    );
    let view = fixture.view();
    assert_eq!(view.rows.len(), 6);
    assert_eq!(
        view.fetch,
        TaskPickerFetchState::Failed(
            "pwf's tasks and session options could not be read: the server is unreachable"
                .to_owned()
        ),
        "one reason says it once"
    );
    fixture.picker.close();
    let fourth = fixture.open();
    fixture.fetched(
        fourth,
        Err("the listing timed out".to_owned()),
        Err("pwf is not installed".to_owned()),
    );
    assert_eq!(
        fixture.view().fetch,
        TaskPickerFetchState::Failed(
            "pwf's tasks could not be read: the listing timed out\npwf's session options could \
             not be read: pwf is not installed"
                .to_owned()
        )
    );
    fixture.fetched(second, Ok(TrackedTaskListing::default()), Ok(options()));
    assert_eq!(
        fixture.rows().len(),
        6,
        "an earlier fetch's late answer does nothing"
    );
}

#[test]
fn a_search_ends_with_the_new_task_row_which_alone_shows_when_nothing_matches() {
    let mut fixture = Fixture::new();
    fixture.open();
    assert_eq!(fixture.search("archive"), None);
    assert_eq!(
        fixture.rows(),
        Vec::<String>::new(),
        "no row offers to add a task before pwf's tasks arrive"
    );
    fixture.picker.close();
    fixture.open_loaded();

    fixture.type_text(TaskPickerField::Search, "archive");
    assert_eq!(fixture.rows(), ["BET-0004", "BET-0003", "+ archive"]);
    assert_eq!(fixture.highlighted(), "BET-0004", "the closest match leads");
    assert!(hint_labels(&fixture.view()).contains(&"add only"));
    assert!(hint_labels(&fixture.view()).contains(&"mark"));
    fixture.run(TaskPickerCommand::Last);
    assert_eq!(fixture.highlighted(), "+ archive");
    assert!(!hint_labels(&fixture.view()).contains(&"mark"));
    fixture.run(TaskPickerCommand::Up);
    assert_eq!(fixture.highlighted(), "BET-0003");
    fixture.run(TaskPickerCommand::ToggleMark);
    assert_eq!(
        fixture.highlighted(),
        "BET-0003",
        "marking stops short of the New task row"
    );

    fixture.search("nothing like it");
    let view = fixture.view();
    assert_eq!(fixture.rows(), ["+ nothing like it"]);
    assert_eq!(view.highlighted, Some(0));
    assert_eq!(view.empty, None);
    assert_eq!(
        fixture.run(TaskPickerCommand::ToggleMark),
        None,
        "the new task is not in pwf yet"
    );
    assert!(matches!(fixture.notice(), Some(Notice::Hint(_))));

    fixture.type_text(TaskPickerField::Search, "  ");
    assert_eq!(fixture.rows().len(), 6);
    assert!(!hint_labels(&fixture.view()).contains(&"add only"));
}

#[test]
fn the_highlighted_new_task_row_drafts_its_text_and_shows_the_latest_draft() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let typed = "fix tiles / evict by age";
    let first = fixture.search(typed).unwrap();
    assert_eq!(
        (first.project.as_ref(), first.shorthand.as_str()),
        ("ALP", typed)
    );
    assert_eq!(
        fixture.view().preview,
        Some(TaskPickerPreview::NewTask(TaskPickerNewTaskPreview {
            shorthand: typed.to_owned(),
            project: Some(named(&project_id("ALP"))),
            draft: None,
            reading: true,
        }))
    );
    assert_eq!(fixture.highlighted(), format!("+ {typed}"));

    let typed = "fix tiles warm / evict by age";
    let second = fixture.search(typed).unwrap();
    assert_ne!(first.id, second.id);
    fixture.reply(TaskPickerReply::Drafted {
        id: first.id,
        draft: Ok(draft("fix tiles", "- evict by age")),
    });
    assert_eq!(
        fixture.highlighted(),
        format!("+ {typed}"),
        "an earlier draft's answer does nothing"
    );

    fixture.reply(TaskPickerReply::Drafted {
        id: second.id,
        draft: Ok(draft("fix tiles warm", "- evict by age")),
    });
    assert_eq!(fixture.highlighted(), "+ fix tiles warm");
    let preview = fixture.new_task_preview();
    assert_eq!(
        (preview.draft, preview.reading),
        (
            Some(Ok(TaskPickerDraftedTask {
                title: "fix tiles warm".to_owned(),
                body: "- evict by age".to_owned(),
                body_cut: false,
            })),
            false
        )
    );
    assert_eq!(
        fixture.run(TaskPickerCommand::Down),
        None,
        "a drafted text is not drafted again"
    );

    fixture.search("fix tiles warm / evict by age / ");
    let preview = fixture.new_task_preview();
    assert!(preview.reading);
    assert!(
        matches!(preview.draft, Some(Ok(_))),
        "the previous draft shows while pwf reads the text"
    );

    assert!(fixture.search("archive").is_some());
    assert_eq!(
        fixture.highlighted(),
        "+ archive",
        "the New task row keeps the highlight while its text changes"
    );
}

#[test]
fn enter_adds_the_search_text_verbatim_then_starts_the_task_and_a_failed_start_shows_it() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleSnippet(1));
    let typed = "  -e high fix tiles / keep  spacing ";
    fixture.search(typed);
    assert_eq!(
        fixture.command_line(),
        ready_once_added("pwf session ", " -y -w:g")
    );

    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::New));
    assert_eq!(
        (add.project.as_ref(), add.shorthand.as_str()),
        ("ALP", typed)
    );
    assert!(fixture.view().pending);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint("Adding the new task to alp…".to_owned()))
    );
    assert_eq!(fixture.dispatch(TaskPickerTab::New), None);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "Wait for the new task to be added.".to_owned()
        ))
    );

    let dispatch =
        dispatch_of(fixture.added(&add, Ok(task("ALP-0013", "fix tiles", "2026-11-11"))));
    assert_eq!(
        dispatch.session.shell_line(),
        "pwf session ALP-0013 -y -w:g"
    );
    assert_eq!(
        dispatch.target,
        TaskPickerTarget::NewSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(local("alpha")),
        }
    );
    assert_eq!(fixture.view().query, "ALP-0013");

    fixture.answer(
        dispatch.id,
        TaskPickerDispatchOutcome::Failed("invented".to_owned()),
    );
    assert!(fixture.picker.is_shown());
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "Added ALP-0013, but ALP-0013 did not start: invented".to_owned()
        ))
    );
    assert_eq!(fixture.highlighted(), "ALP-0013");
    let again = fixture.dispatch(TaskPickerTab::New).unwrap();
    assert_eq!(
        again.session.shell_line(),
        "pwf session ALP-0013 -y -w:g",
        "dispatching again starts the added task rather than adding another"
    );
}

#[test]
fn marks_join_the_new_task_in_one_session_within_their_project() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.search("new one");
    assert_eq!(
        fixture.command_line(),
        ready_once_added("pwf session ALP-0012,", " -y")
    );

    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::NewInBackground));
    let dispatch = dispatch_of(fixture.added(&add, Ok(task("ALP-0013", "new one", "2026-11-11"))));
    assert_eq!(
        dispatch.session.shell_line(),
        "pwf session ALP-0012,ALP-0013 -y"
    );
    assert_eq!(fixture.view().query, "", "Shift+Enter clears the search");
    fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Started);
    assert!(fixture.picker.is_shown());
    assert!(fixture.task_rows().iter().all(|row| !row.marked));
    assert_eq!(
        fixture.notice(),
        Some(Notice::Success(
            "Added ALP-0013 and started ALP-0012, ALP-0013 in a new tab.".to_owned()
        ))
    );

    fixture.type_text(TaskPickerField::Search, "BET-0004");
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.search("another");
    let blocked = "Marks stay within one project: the marked tasks are BET's, and the new task is \
                   ALP's.";
    assert_eq!(
        fixture.command_line(),
        TaskPickerCommandLine::Blocked(blocked.to_owned())
    );
    assert_eq!(
        fixture.run(TaskPickerCommand::Dispatch(TaskPickerTab::New)),
        None
    );
    assert_eq!(fixture.notice(), Some(Notice::Failure(blocked.to_owned())));
}

#[test]
fn alt_enter_only_adds_then_clears_the_search_and_reads_the_tasks_again() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.type_text(TaskPickerField::Search, "archive");
    assert_eq!(fixture.highlighted(), "BET-0004");

    let add = fixture.add(TaskPickerCommand::AddNewTask);
    assert_eq!(add.shorthand.as_str(), "archive");
    let request = fixture.added(&add, Ok(task("ALP-0013", "archive", "2026-11-11")));
    assert!(matches!(request, Some(TaskPickerRequest::Fetch(_))));
    let view = fixture.view();
    assert!(fixture.picker.is_shown());
    assert_eq!(view.query, "");
    assert_eq!(
        view.notice,
        Some(Notice::Success("Added ALP-0013.".to_owned()))
    );
    assert_eq!(fixture.highlighted(), "ALP-0013");
    assert_eq!(
        fixture.command_line(),
        ready("pwf session ALP-0012 -y"),
        "the marks stay as they were"
    );
}

#[test]
fn a_retried_add_keeps_its_request_id_until_pwf_adds_the_task() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.search("flaky add");
    let first = fixture.add(TaskPickerCommand::AddNewTask);
    fixture.added(
        &first,
        Err(TaskPickerAddFailure::Unconfirmed(
            "Mimux's server did not answer in time".to_owned(),
        )),
    );
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "The new task may have been added: Mimux's server did not answer in time; trying \
             again adds it at most once."
                .to_owned()
        ))
    );
    assert!(!fixture.view().pending);

    let retry = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::New));
    assert_eq!(retry.request_id, first.request_id);
    assert_ne!(retry.id, first.id);
    assert_eq!(
        fixture.added(&first, Ok(task("ALP-0013", "flaky add", "2026-11-11"))),
        None,
        "an earlier try's late answer does nothing"
    );
    fixture.added(
        &retry,
        Err(TaskPickerAddFailure::NotAdded(
            "pwf failed: invented".to_owned(),
        )),
    );
    assert_eq!(
        fixture.notice(),
        Some(Notice::Failure(
            "The new task was not added: pwf failed: invented".to_owned()
        ))
    );

    fixture.search("flaky add, reworded");
    let reworded = fixture.add(TaskPickerCommand::AddNewTask);
    assert_ne!(reworded.request_id, first.request_id);
    fixture.added(
        &reworded,
        Ok(task("ALP-0013", "flaky add, reworded", "2026-11-11")),
    );
    fixture.search("flaky add, reworded");
    assert_ne!(
        fixture.add(TaskPickerCommand::AddNewTask).request_id,
        reworded.request_id,
        "an added task's attempt is over"
    );
}

#[test]
fn a_tab_outside_every_project_blocks_the_new_task_row_and_says_why() {
    let mut fixture = Fixture::new();
    fixture.tab = Some((local("scratch"), None));
    fixture.open_loaded();
    assert_eq!(fixture.search("orphan idea"), None, "nothing to draft");
    let blocked = "The shown tab, scratch, is in no project, so the new task has none to join; \
                   show a project's tab to add it there.";
    let view = fixture.view();
    assert_eq!(
        view.command_line,
        TaskPickerCommandLine::Blocked(blocked.to_owned())
    );
    assert!(!hint_labels(&view).contains(&"add only"));
    assert!(matches!(
        view.rows.last(),
        Some(TaskPickerRow::NewTask(TaskPickerNewTaskRow {
            project: None,
            ..
        }))
    ));
    for command in [
        TaskPickerCommand::Dispatch(TaskPickerTab::New),
        TaskPickerCommand::AddNewTask,
    ] {
        assert_eq!(fixture.run(command), None);
        assert_eq!(fixture.notice(), Some(Notice::Failure(blocked.to_owned())));
    }

    fixture.tab = None;
    assert_eq!(
        fixture.command_line(),
        TaskPickerCommandLine::Blocked(
            "No project's tab shows, so the new task has none to join; show a project's tab to \
             add it there."
                .to_owned()
        )
    );
}

#[test]
fn a_remote_tab_adds_to_its_project_but_ctrl_enter_refuses_before_adding() {
    let mut fixture = Fixture::new();
    fixture.tab = Some((remote("notebook", "alpha"), Some(project_id("ALP"))));
    fixture.open_loaded();
    fixture.search("remote idea");
    assert_eq!(
        fixture.run(TaskPickerCommand::Dispatch(TaskPickerTab::Current)),
        None
    );
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "This tab shows a session on notebook, and the picker runs pwf on this machine only."
                .to_owned()
        ))
    );
    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::New));
    assert_eq!(
        add.shorthand,
        TrackedTaskShorthand::try_new("remote idea".to_owned()).unwrap()
    );
}

#[test]
fn an_add_that_outlives_its_opening_does_not_start_its_task_and_says_so() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.search("zebra crossing");
    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::New));
    fixture.run(TaskPickerCommand::Close);
    fixture.open();
    fixture.search("quokka");
    let request = fixture.added(&add, Ok(task("ALP-0013", "zebra crossing", "2026-11-11")));
    assert!(
        matches!(request, Some(TaskPickerRequest::Fetch(_))),
        "the task only joins the list: {request:?}"
    );
    let view = fixture.view();
    assert!(fixture.picker.is_shown());
    assert!(!view.pending);
    assert_eq!(view.query, "quokka");
    let not_started = |added: &str| {
        Some(Notice::Failure(format!(
            "Added {added}, but it did not start: the picker closed while pwf was adding it."
        )))
    };
    assert_eq!(view.notice, not_started("ALP-0013"));

    fixture.search("yak shave");
    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::Current));
    fixture.run(TaskPickerCommand::Close);
    let request = fixture.added(&add, Ok(task("ALP-0014", "yak shave", "2026-11-11")));
    assert!(
        !matches!(request, Some(TaskPickerRequest::Dispatch(_))),
        "nothing types into the tab once the picker closed: {request:?}"
    );
    fixture.open();
    assert_eq!(
        fixture.notice(),
        not_started("ALP-0014"),
        "the next opening says why"
    );
}

#[test]
fn text_typed_while_an_add_runs_stays_in_the_search() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.search("zebra crossing");
    let add = fixture.add(TaskPickerCommand::AddNewTask);
    fixture.search("quokka");
    fixture.added(&add, Ok(task("ALP-0013", "zebra crossing", "2026-11-11")));
    assert_eq!(fixture.view().query, "quokka");
    assert_eq!(fixture.highlighted(), "+ quokka");
    assert_eq!(
        fixture.notice(),
        Some(Notice::Success("Added ALP-0013.".to_owned()))
    );

    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::NewInBackground));
    fixture.search("jazz");
    let dispatch = dispatch_of(fixture.added(&add, Ok(task("ALP-0014", "quokka", "2026-11-11"))));
    assert_eq!(dispatch.session.shell_line(), "pwf session ALP-0014 -y");
    assert_eq!(fixture.view().query, "jazz");
    assert_eq!(fixture.highlighted(), "+ jazz");
}

#[test]
fn a_fetch_sent_before_an_add_keeps_the_added_task_and_its_mark() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Close);
    let before_add = fixture.open();
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.search("zebra crossing");
    let add = fixture.add(TaskPickerCommand::Dispatch(TaskPickerTab::Current));
    let dispatch =
        dispatch_of(fixture.added(&add, Ok(task("ALP-0013", "zebra crossing", "2026-11-11"))));
    fixture.answer(dispatch.id, TaskPickerDispatchOutcome::Busy);

    fixture.fetched(before_add, Ok(listing()), Ok(options()));
    assert_eq!(fixture.view().query, "ALP-0013");
    assert_eq!(fixture.highlighted(), "ALP-0013");
    let again = fixture.dispatch(TaskPickerTab::Current).unwrap();
    assert_eq!(
        again.session.shell_line(),
        "pwf session ALP-0012,ALP-0013 -y",
        "dispatching again starts the added task rather than adding another"
    );

    fixture.answer(again.id, TaskPickerDispatchOutcome::Busy);
    fixture.run(TaskPickerCommand::Close);
    let after_add = fixture.open();
    fixture.fetched(after_add, Ok(listing()), Ok(options()));
    assert!(
        !fixture.rows().contains(&"ALP-0013".to_owned()),
        "a fetch sent after the add lists what pwf holds"
    );
}
