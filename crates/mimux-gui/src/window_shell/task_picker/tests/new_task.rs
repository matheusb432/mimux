//! The New task row: its drafts, adds and retried adds, starting the added task, and adds that
//! outlive their opening.

use super::*;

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
        TaskPickerTarget::ProjectSession {
            project: project_id("ALP"),
            show: true,
            insert_after: Some(local("alpha")),
            idle_session: Some(session_name("alpha")),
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
