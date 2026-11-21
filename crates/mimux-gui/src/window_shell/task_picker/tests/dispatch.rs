//! Marks and where each Enter runs its command: the tab behind, a new tab or session, background
//! dispatches, and a busy session.

use super::*;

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
fn marks_stop_at_pwfs_session_limit_and_the_new_task_row_says_so() {
    let mut fixture = Fixture::new();
    let fetch = fixture.open();
    let tasks = (1..=9)
        .map(|number| task(&format!("ALP-000{number}"), "chore", "2026-11-01"))
        .collect();
    fixture.fetched(
        fetch,
        Ok(TrackedTaskListing {
            tasks,
            skipped_task_count: 0,
        }),
        Ok(options()),
    );
    for _ in 0..8 {
        fixture.run(TaskPickerCommand::ToggleMark);
    }
    assert_eq!(fixture.notice(), None);
    assert_eq!(
        fixture.task_rows().iter().filter(|row| row.marked).count(),
        8
    );

    fixture.run(TaskPickerCommand::ToggleMark);
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint("A session takes at most 8 tasks.".to_owned()))
    );
    assert_eq!(
        fixture.task_rows().iter().filter(|row| row.marked).count(),
        8
    );

    fixture.search("one more");
    assert_eq!(
        fixture.command_line(),
        TaskPickerCommandLine::Blocked(
            "A session takes at most 8 tasks, so the new task cannot join the 8 marked ones."
                .to_owned()
        )
    );
}

#[test]
fn the_marks_keep_the_tasks_a_search_hides_and_toggle_any_task_in_place() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.run(TaskPickerCommand::ToggleMark);
    fixture.search("duplicate");

    let marks = fixture.view().marks;
    assert_eq!(marks.tasks_max, SESSION_TASKS_MAX);
    assert_eq!(
        marks
            .tasks
            .iter()
            .map(|marked| (marked.task.as_ref(), marked.title.as_str(), marked.listed))
            .collect::<Vec<_>>(),
        [
            ("ALP-0012", "merge duplicate rows", true),
            ("ALP-0010", "draft the export format", false)
        ]
    );

    fixture.run(TaskPickerCommand::ToggleMarkOf(id("ALP-0010")));
    assert_eq!(fixture.command_line(), ready("pwf session ALP-0012 -y"));
    fixture.run(TaskPickerCommand::ToggleMarkOf(id("BET-0003")));
    assert_eq!(
        fixture.notice(),
        Some(Notice::Hint(
            "Marks stay within one project: the marked tasks are ALP's, and BET-0003 is BET's."
                .to_owned()
        ))
    );
    fixture.run(TaskPickerCommand::ToggleMarkOf(id("ALP-0012")));
    fixture.run(TaskPickerCommand::ToggleMarkOf(id("BET-0003")));
    assert_eq!(fixture.command_line(), ready("pwf session BET-0003 -y"));
    assert_eq!(
        fixture.highlighted(),
        "ALP-0012",
        "toggling a mark leaves the highlight"
    );
}

#[test]
fn each_enter_names_where_its_command_runs() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    let new_tab = fixture.dispatch(TaskPickerTab::New).unwrap();
    assert_eq!(new_tab.session.shell_line(), "pwf session ALP-0012 -y");
    assert_eq!(
        new_tab.target,
        TaskPickerTarget::ProjectSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(local("alpha")),
            idle_session: Some(session_name("alpha")),
        },
        "the shown tab's session of the task's project takes it when nothing runs in it"
    );
    assert!(fixture.view().pending);
    fixture.answer(
        new_tab.id,
        TaskPickerDispatchOutcome::Failed("invented".to_owned()),
    );

    let background = fixture.dispatch(TaskPickerTab::NewInBackground).unwrap();
    assert_eq!(
        background.target,
        TaskPickerTarget::ProjectSession {
            project: project_id("ALP"),
            show: false,
            insert_after: Some(local("alpha")),
            idle_session: None,
        },
        "a background dispatch leaves the shown tab to the person"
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
        Some(TaskPickerTarget::ProjectSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(fixture.tab.clone().unwrap().0),
            idle_session: None,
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
        TaskPickerTarget::ProjectSession {
            project: project_id("BET"),
            show: true,
            insert_after: None,
            idle_session: None,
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
