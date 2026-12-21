//! The task rows: their order, search ranking, the highlight, the preview, and a failed reading.

use super::*;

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
            group: Some("export".to_owned()),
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
fn an_empty_listing_says_how_to_add_a_task_and_only_enter_says_there_is_none() {
    let mut fixture = Fixture::new();
    let fetch = fixture.open();
    fixture.fetched(fetch, Ok(TrackedTaskListing::default()), Ok(options()));
    let view = fixture.view();
    assert_eq!(
        view.empty.as_deref(),
        Some("No tasks yet. Type a title to add one to pwf, Mimux's task list.")
    );
    assert_eq!(view.command_line, TaskPickerCommandLine::Taskless);
    assert_eq!(view.notice, None);

    fixture.run(TaskPickerCommand::Dispatch(TaskPickerTab::New));
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Failure("No task to start.".to_owned()))
    );
}
