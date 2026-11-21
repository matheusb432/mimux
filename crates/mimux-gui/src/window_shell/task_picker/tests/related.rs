//! The keys that mark the highlighted task's pwf group or blocker chain at once.

use super::*;

fn marked(fixture: &Fixture) -> Vec<String> {
    fixture
        .view()
        .marks
        .tasks
        .iter()
        .map(|marked| marked.task.to_string())
        .collect()
}

fn hint(text: &str) -> Notice {
    Notice::Hint(text.to_owned())
}

#[test]
fn a_group_marks_the_tasks_no_agent_runs_in_its_project_and_again_unmarks_them() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Highlight(1));

    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    assert_eq!(marked(&fixture), ["ALP-0010"]);
    assert_eq!(
        fixture.notice(),
        Some(hint(
            "Marked 1 of the 3 tasks in group export: an agent runs ALP-0012, and BET-0003 is \
             another project's."
        ))
    );
    assert_eq!(fixture.highlighted(), "ALP-0010", "the highlight stays");

    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    assert_eq!(marked(&fixture), Vec::<String>::new());
}

#[test]
fn a_group_past_a_sessions_limit_marks_the_oldest_and_keeps_the_highlighted_task() {
    let mut fixture = Fixture::new();
    let fetch = fixture.open();
    let count = SESSION_TASKS_MAX + 2;
    let tasks = (1..=count)
        .map(|number| {
            grouped(
                task(
                    &format!("ALP-{number:04}"),
                    &format!("step {number}"),
                    &format!("2026-10-{number:02}"),
                ),
                "bulk",
            )
        })
        .collect();
    fixture.fetched(
        fetch,
        Ok(TrackedTaskListing {
            tasks,
            skipped_task_count: 0,
        }),
        Ok(options()),
    );
    let newest = format!("ALP-{count:04}");
    assert_eq!(fixture.highlighted(), newest);

    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    let mut expected: Vec<String> = (1..SESSION_TASKS_MAX)
        .map(|number| format!("ALP-{number:04}"))
        .collect();
    expected.push(newest);
    assert_eq!(marked(&fixture), expected);
    assert_eq!(
        fixture.notice(),
        Some(hint(&format!(
            "Marked {SESSION_TASKS_MAX} of the {count} tasks in group bulk: a session takes at most \
             {SESSION_TASKS_MAX} tasks."
        )))
    );

    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    assert_eq!(marked(&fixture), Vec::<String>::new());
}

#[test]
fn a_chain_marks_its_projects_tasks_and_unrelated_tasks_say_why_nothing_marks() {
    let mut fixture = Fixture::new();
    fixture.open_loaded();
    fixture.run(TaskPickerCommand::Highlight(3));
    assert_eq!(fixture.highlighted(), "BET-0003");

    fixture.run(TaskPickerCommand::MarkRelated(
        TaskPickerRelation::BlockerChain,
    ));
    assert_eq!(marked(&fixture), ["BET-0003"]);
    assert_eq!(
        fixture.notice(),
        Some(hint(
            "Marked 1 of the 2 tasks in BET-0003's blocker chain: GAM-0001 is another project's."
        ))
    );

    fixture.run(TaskPickerCommand::Highlight(5));
    fixture.run(TaskPickerCommand::MarkRelated(
        TaskPickerRelation::BlockerChain,
    ));
    assert_eq!(
        fixture.notice(),
        Some(hint(
            "ZED-0002 waits on no listed task, and no listed task waits on it."
        ))
    );
    fixture.run(TaskPickerCommand::Highlight(2));
    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    assert_eq!(fixture.notice(), Some(hint("BET-0004 is in no pwf group.")));
    fixture.run(TaskPickerCommand::Highlight(1));
    fixture.run(TaskPickerCommand::MarkRelated(TaskPickerRelation::Group));
    assert_eq!(
        fixture.notice(),
        Some(hint(
            "Marks stay within one project: the marked tasks are BET's, and ALP-0010 is ALP's."
        ))
    );
    assert_eq!(marked(&fixture), ["BET-0003"]);
}
