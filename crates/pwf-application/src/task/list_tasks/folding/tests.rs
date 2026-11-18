use std::{collections::BTreeMap, fmt::Write as _};

use pwf_models::{
    project::{ProjectId, ProjectName},
    task::{FoldChoice, PriorityTier, TaskGroupName, TaskId, TaskStatus},
};
use pwf_wire::task::{ListedTask, TaskListRow};

use super::{DEPENDENT_DEPTH_MAX, FoldingTask, fold};
use crate::{
    ports::{task_groups::TaskGroupRecord, task_vault::TaskSummaryRecord},
    task::{group::ProjectTaskGroups, task_projection},
    testing::task_record,
};

fn name(raw: &str) -> TaskGroupName {
    TaskGroupName::try_new(raw).unwrap()
}

/// Builds a listed task; `blockers` are its unresolved blockers in `blocked_by` order. Every
/// built task ties on the list order's keys, so only its list position separates it.
fn task(id: &str, group: Option<&str>, blockers: &[&str]) -> FoldingTask {
    let mut listed = task_projection::summarize(
        TaskSummaryRecord::from(task_record(id)),
        ProjectName::try_new("foo").unwrap(),
    )
    .unwrap();
    listed.blocked = !blockers.is_empty();
    FoldingTask {
        task: listed,
        group: group.map(name),
        unresolved_blockers: blockers
            .iter()
            .map(|id| TaskId::try_new(*id).unwrap())
            .collect(),
        running: false,
        order_rank: 0,
    }
}

fn rank(mut task: FoldingTask, order_rank: usize) -> FoldingTask {
    task.order_rank = order_rank;
    task
}

fn prioritize(mut task: FoldingTask, priority: PriorityTier) -> FoldingTask {
    task.task.priority = Some(priority);
    task
}

fn choose(mut task: FoldingTask, choice: FoldChoice) -> FoldingTask {
    task.task.fold_choice = Some(choice);
    task
}

fn tree(project: &str, edges: &[(&str, Option<&str>)]) -> BTreeMap<ProjectId, ProjectTaskGroups> {
    BTreeMap::from([(
        ProjectId::try_new(project).unwrap(),
        ProjectTaskGroups::try_new(
            edges
                .iter()
                .map(|(group, parent)| TaskGroupRecord {
                    name: name(group),
                    parent: parent.map(name),
                })
                .collect(),
        )
        .unwrap(),
    )])
}

/// Renders rows as `ID` for tasks, `ID(n)[...]` for folded dependents, and
/// `path(n)~REP[...]` for groups, keeping nested members when the listing is expanded.
fn shape(rows: &[TaskListRow]) -> Vec<String> {
    rows.iter().map(row_shape).collect()
}

fn row_shape(row: &TaskListRow) -> String {
    match row {
        TaskListRow::Task(row) => {
            let mut text = row.task.id.to_string();
            if row.dependent_count > 0 {
                let _ = write!(text, "({})", row.dependent_count);
            }
            if !row.dependents.is_empty() {
                let nested: Vec<String> = row
                    .dependents
                    .iter()
                    .map(|dependent| row_shape(&TaskListRow::Task(dependent.clone())))
                    .collect();
                let _ = write!(text, "[{}]", nested.join(" "));
            }
            text
        }
        TaskListRow::Group(row) => {
            let mut text = format!(
                "{}({})~{}",
                row.path, row.member_count, row.representative.id
            );
            if !row.members.is_empty() {
                let _ = write!(text, "[{}]", shape(&row.members).join(" "));
            }
            text
        }
    }
}

#[test]
fn blocked_tasks_fold_under_their_first_listed_unresolved_blocker() {
    let rows = fold(
        vec![
            task("FOO-0005", None, &["FOO-0009", "FOO-0003", "FOO-0002"]),
            task("FOO-0003", None, &[]),
            task("FOO-0002", None, &[]),
            task("FOO-0001", None, &["FOO-0002"]),
        ],
        &BTreeMap::new(),
        None,
        true,
    );
    assert_eq!(
        shape(&rows),
        ["FOO-0003(1)[FOO-0005]", "FOO-0002(1)[FOO-0001]"]
    );
}

#[test]
fn folded_listings_keep_counts_without_members() {
    let rows = fold(
        vec![
            task("FOO-0003", None, &[]),
            task("FOO-0002", None, &["FOO-0003"]),
            task("FOO-0001", None, &["FOO-0002"]),
        ],
        &BTreeMap::new(),
        None,
        false,
    );
    assert_eq!(shape(&rows), ["FOO-0003(2)"]);
}

#[test]
fn independent_tasks_stay_top_level_and_unclassified_tasks_fold() {
    let rows = fold(
        vec![
            task("FOO-0003", None, &[]),
            choose(
                task("FOO-0002", None, &["FOO-0003"]),
                FoldChoice::Independent,
            ),
            choose(task("FOO-0001", None, &["FOO-0003"]), FoldChoice::Followup),
            task("FOO-0004", None, &["FOO-0003"]),
        ],
        &BTreeMap::new(),
        None,
        true,
    );
    assert_eq!(shape(&rows), ["FOO-0003(2)[FOO-0001 FOO-0004]", "FOO-0002"]);
}

#[test]
fn explicit_groups_win_over_blocker_folds_across_containers() {
    let groups = tree("FOO", &[("release_prep", None)]);
    let rows = fold(
        vec![
            task("FOO-0004", None, &[]),
            task("FOO-0003", Some("release_prep"), &["FOO-0004"]),
            task("FOO-0002", Some("release_prep"), &[]),
            task("FOO-0001", Some("release_prep"), &["FOO-0002"]),
        ],
        &groups,
        None,
        true,
    );
    assert_eq!(
        shape(&rows),
        [
            "FOO-0004",
            "release_prep(3)~FOO-0002[FOO-0002(1)[FOO-0001] FOO-0003]",
        ]
    );
}

#[test]
fn blocker_folds_never_cross_projects() {
    let rows = fold(
        vec![
            task("BAR-0001", None, &[]),
            task("FOO-0001", None, &["BAR-0001"]),
        ],
        &BTreeMap::new(),
        None,
        true,
    );
    assert_eq!(shape(&rows), ["BAR-0001", "FOO-0001"]);
}

#[test]
fn hand_edited_cycles_keep_one_task_top_level() {
    let rows = fold(
        vec![
            task("FOO-0001", None, &["FOO-0002"]),
            task("FOO-0002", None, &["FOO-0003"]),
            task("FOO-0003", None, &["FOO-0001"]),
        ],
        &BTreeMap::new(),
        None,
        true,
    );
    assert_eq!(shape(&rows), ["FOO-0003(2)[FOO-0002(1)[FOO-0001]]"]);
}

#[test]
fn group_rows_nest_subgroups_and_lead_with_their_earliest_unblocked_member() {
    let groups = tree(
        "FOO",
        &[
            ("release_prep", None),
            ("docs", Some("release_prep")),
            ("empty", None),
        ],
    );
    let rows = fold(
        vec![
            task("FOO-0009", Some("docs"), &["FOO-0010"]),
            task("FOO-0008", None, &[]),
            task("FOO-0007", Some("docs"), &[]),
            task("FOO-0006", Some("release_prep"), &[]),
        ],
        &groups,
        None,
        false,
    );
    assert_eq!(shape(&rows), ["release_prep(3)~FOO-0006", "FOO-0008"]);
    let expanded = fold(
        vec![
            task("FOO-0009", Some("docs"), &["FOO-0010"]),
            task("FOO-0008", None, &[]),
            task("FOO-0007", Some("docs"), &[]),
            task("FOO-0006", Some("release_prep"), &[]),
        ],
        &groups,
        None,
        true,
    );
    assert_eq!(
        shape(&expanded),
        [
            "release_prep(3)~FOO-0006[FOO-0006 release_prep/docs(2)~FOO-0007[FOO-0007 FOO-0009]]",
            "FOO-0008",
        ]
    );
}

#[test]
fn fully_blocked_groups_lead_with_their_earliest_member() {
    let groups = tree("FOO", &[("release_prep", None)]);
    let rows = fold(
        vec![
            task("FOO-0002", Some("release_prep"), &["FOO-0009"]),
            task("FOO-0001", Some("release_prep"), &["FOO-0008"]),
        ],
        &groups,
        None,
        false,
    );
    assert_eq!(shape(&rows), ["release_prep(2)~FOO-0001"]);
}

#[test]
fn groups_lead_with_the_unblocked_step_gating_the_most_listed_work() {
    let groups = tree("FOO", &[("gui", None)]);
    let rows = fold(
        vec![
            task("FOO-0009", Some("gui"), &[]),
            task("FOO-0006", Some("gui"), &["FOO-0005"]),
            task("FOO-0005", Some("gui"), &["FOO-0003", "FOO-0002"]),
            task("FOO-0003", Some("gui"), &[]),
            task("FOO-0002", Some("gui"), &[]),
            task("FOO-0001", Some("gui"), &[]),
        ],
        &groups,
        None,
        true,
    );
    assert_eq!(
        shape(&rows),
        ["gui(6)~FOO-0002[FOO-0002 FOO-0003(2)[FOO-0005(1)[FOO-0006]] FOO-0001 FOO-0009]"]
    );
}

#[test]
fn group_leads_prefer_running_then_active_then_higher_priority_members() {
    let groups = tree(
        "FOO",
        &[("running", None), ("active", None), ("priority", None)],
    );
    let mut claimed = task("FOO-0009", Some("running"), &[]);
    claimed.running = true;
    let mut done = task("FOO-0005", Some("active"), &[]);
    done.task.status = TaskStatus::Done;
    let rows = fold(
        vec![
            claimed,
            task("FOO-0008", Some("running"), &[]),
            task("FOO-0007", Some("running"), &["FOO-0008"]),
            task("FOO-0006", Some("active"), &[]),
            done,
            task("FOO-0004", Some("priority"), &[]),
            task("FOO-0003", Some("priority"), &["FOO-0004"]),
            prioritize(task("FOO-0002", Some("priority"), &[]), PriorityTier::High),
        ],
        &groups,
        None,
        false,
    );
    assert_eq!(
        shape(&rows),
        [
            "running(3)~FOO-0009",
            "active(2)~FOO-0006",
            "priority(3)~FOO-0002"
        ]
    );
}

#[test]
fn group_rows_keep_list_order_ranks_before_gated_work_and_task_numbers() {
    let groups = tree("FOO", &[("gui", None)]);
    let rows = fold(
        vec![
            rank(task("FOO-0005", Some("gui"), &[]), 0),
            rank(task("FOO-0004", Some("gui"), &[]), 1),
            rank(task("FOO-0003", Some("gui"), &["FOO-0001"]), 1),
            rank(task("FOO-0002", Some("gui"), &[]), 1),
            rank(task("FOO-0001", Some("gui"), &[]), 1),
            rank(task("FOO-0006", None, &[]), 5),
            rank(task("FOO-0007", None, &[]), 5),
        ],
        &groups,
        None,
        true,
    );
    assert_eq!(
        shape(&rows),
        [
            "gui(5)~FOO-0001[FOO-0005 FOO-0001(1)[FOO-0003] FOO-0002 FOO-0004]",
            "FOO-0006",
            "FOO-0007"
        ]
    );
}

#[test]
fn rows_sort_at_their_best_member() {
    let groups = tree("FOO", &[("release_prep", None)]);
    let rows = fold(
        vec![
            task("FOO-0001", None, &["FOO-0002"]),
            task("FOO-0005", None, &[]),
            task("FOO-0004", Some("release_prep"), &[]),
            task("FOO-0002", None, &[]),
        ],
        &groups,
        None,
        false,
    );
    assert_eq!(
        shape(&rows),
        ["FOO-0002(1)", "FOO-0005", "release_prep(1)~FOO-0004"]
    );
}

#[test]
fn a_group_root_lists_that_group_s_contents() {
    let groups = tree(
        "FOO",
        &[("release_prep", None), ("docs", Some("release_prep"))],
    );
    let rows = fold(
        vec![
            task("FOO-0003", Some("docs"), &[]),
            task("FOO-0002", Some("release_prep"), &[]),
        ],
        &groups,
        Some(&name("release_prep")),
        true,
    );
    assert_eq!(
        shape(&rows),
        ["FOO-0002", "release_prep/docs(1)~FOO-0003[FOO-0003]"]
    );
}

#[test]
fn deep_blocker_chains_flatten_below_the_nesting_limit() {
    let count = DEPENDENT_DEPTH_MAX + 3;
    let tasks: Vec<FoldingTask> = (1..=count)
        .map(|number| {
            let id = format!("FOO-{number:04}");
            let blocker = format!("FOO-{:04}", number - 1);
            if number == 1 {
                task(&id, None, &[])
            } else {
                task(&id, None, &[blocker.as_str()])
            }
        })
        .collect();
    let rows = fold(tasks, &BTreeMap::new(), None, true);
    assert!(matches!(rows[0], TaskListRow::Task(_)), "{rows:?}");
    let TaskListRow::Task(root) = &rows[0] else {
        return;
    };
    assert_eq!(root.dependent_count, count - 1);
    let mut depth = 0;
    let mut row = root;
    while let Some(next) = row.dependents.first() {
        depth += 1;
        if next.dependents.is_empty() {
            assert_eq!(row.dependents.len(), 3);
        }
        row = next;
    }
    assert_eq!(depth, DEPENDENT_DEPTH_MAX);
}

fn listed(rows: &[TaskListRow]) -> Vec<ListedTask> {
    rows.iter()
        .cloned()
        .flat_map(TaskListRow::into_tasks)
        .collect()
}

#[test]
fn every_task_appears_once_in_expanded_rows_besides_representatives() {
    let groups = tree("FOO", &[("release_prep", None)]);
    let rows = fold(
        vec![
            task("FOO-0003", None, &[]),
            task("FOO-0002", Some("release_prep"), &[]),
            task("FOO-0001", None, &["FOO-0003"]),
        ],
        &groups,
        None,
        true,
    );
    let ids: Vec<String> = listed(&rows)
        .iter()
        .map(|task| task.id.to_string())
        .collect();
    assert_eq!(ids, ["FOO-0003", "FOO-0001", "FOO-0002", "FOO-0002"]);
}
