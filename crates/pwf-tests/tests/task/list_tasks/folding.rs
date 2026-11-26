use pwf_application::ports::task_groups::{TaskGroupChange, TaskGroupStore};
use pwf_infra::task_group_store::SqliteTaskGroupStore;
use pwf_models::task::{FoldChoice, TaskGroupName};

use super::*;

fn name(raw: &str) -> TaskGroupName {
    TaskGroupName::try_new(raw).unwrap()
}

fn id(raw: &str) -> TaskId {
    TaskId::try_new(raw).unwrap()
}

/// Takes each listed task's details and reports whether they carried the task's source.
fn take_detail_sources(rows: &mut [TaskListRow]) -> Vec<bool> {
    let mut sources = Vec::new();
    for row in rows {
        row.for_each_task_mut(&mut |task| {
            sources.push(task.details.take().unwrap().source.is_some());
        });
    }
    sources
}

/// FOO-0005 blocks FOO-0004 and FOO-0003; FOO-0002 and FOO-0001 form `release_prep`,
/// where FOO-0001 waits on a backlogged FOO-0006 that the default listing hides.
async fn fixture(pool: &sqlx::SqlitePool) -> InMemoryStore {
    insert_project(pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    SqliteTaskGroupStore::new(pool.clone())
        .apply_task_group_changes(
            &"FOO".parse().unwrap(),
            &[
                TaskGroupChange::Create {
                    name: name("release_prep"),
                    parent: None,
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0002"),
                    group: Some(name("release_prep")),
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0001"),
                    group: Some(name("release_prep")),
                },
                TaskGroupChange::ChooseFold {
                    task: id("FOO-0003"),
                    choice: Some(FoldChoice::Independent),
                },
            ],
        )
        .await
        .unwrap();
    InMemoryStore::default().with_project(
        "foo",
        vec![
            TaskRecord {
                status: TaskStatus::Backlog,
                ..record("FOO-0006")
            },
            record("FOO-0005"),
            TaskRecord {
                blocked_by: stored_blocked_by(&["FOO-0005"]),
                ..record("FOO-0004")
            },
            TaskRecord {
                blocked_by: stored_blocked_by(&["FOO-0005"]),
                ..record("FOO-0003")
            },
            record("FOO-0002"),
            TaskRecord {
                blocked_by: stored_blocked_by(&["FOO-0006"]),
                ..record("FOO-0001")
            },
        ],
    )
}

async fn list(
    pool: &sqlx::SqlitePool,
    store: &InMemoryStore,
    query: ListTasks,
) -> Result<ListedTasks, ListTasksError> {
    list_tasks::execute(
        &query,
        store,
        &crate::support::project_store(pool),
        &SqliteTaskGroupStore::new(pool.clone()),
        &list_tasks::ListTasksSnapshots::default(),
        &FixedSettings::default(),
        &TaskClaims::default(),
    )
    .await
}

fn query(folding: TaskListFolding) -> ListTasks {
    ListTasks {
        project_id: Some("FOO".parse().unwrap()),
        folding,
        ..default_query()
    }
}

#[tokio::test]
async fn content_tree_rows_preserve_marks_and_read_representatives_once() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let fixture = fixture(&pool).await;
    let summary = list(&pool, &fixture, query(TaskListFolding::Tree))
        .await
        .unwrap();
    for detail in [ListDetail::Preview, ListDetail::Detailed] {
        let store = InMemoryStore::default().with_project("foo", fixture.tasks("foo"));
        let mut result = list(
            &pool,
            &store,
            ListTasks {
                detail,
                ..query(TaskListFolding::Tree)
            },
        )
        .await
        .unwrap();
        assert!(
            take_detail_sources(&mut result.rows)
                .into_iter()
                .all(|has_source| has_source == (detail == ListDetail::Detailed))
        );
        assert_eq!(result.rows, summary.rows);
        for task_id in [id("FOO-0002"), id("FOO-0001")] {
            assert_eq!(
                store
                    .record_reads()
                    .iter()
                    .filter(|read| **read == task_id)
                    .count(),
                1
            );
        }
    }
}

#[tokio::test]
async fn content_rows_drop_whole_rows_after_nested_changes() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let fixture = fixture(&pool).await;
    let changes = [
        (TaskListFolding::Tree, "FOO-0004", 2, &["FOO-0003"][..], 1),
        (
            TaskListFolding::Folded,
            "FOO-0002",
            3,
            &["FOO-0005", "FOO-0003"][..],
            0,
        ),
        (
            TaskListFolding::Tree,
            "FOO-0001",
            3,
            &["FOO-0005", "FOO-0003"][..],
            0,
        ),
    ];
    let cases = [ListDetail::Preview, ListDetail::Detailed]
        .into_iter()
        .flat_map(|detail| changes.map(|change| (detail, change)))
        .flat_map(|case| [false, true].map(|missing| (case, missing)));
    for ((detail, (folding, changed_id, cap, expected, hidden)), missing) in cases {
        let tasks = fixture.tasks("foo");
        let mut fresh = tasks
            .iter()
            .find(|task| task.id == id(changed_id))
            .unwrap()
            .clone();
        fresh.status = TaskStatus::Done;
        let store = InMemoryStore::default()
            .with_project("foo", tasks)
            .with_record_read(changed_id, Ok((!missing).then_some(fresh)));
        let result = list(
            &pool,
            &store,
            ListTasks {
                detail,
                number: TaskListLimit::try_new(cap).ok(),
                ..query(folding)
            },
        )
        .await
        .unwrap();
        assert_eq!(
            listed_ids(&result),
            expected,
            "{detail:?}, {folding:?}, {changed_id}, {missing}"
        );
        assert_eq!(result.hidden, hidden);
        assert!(flat(&result).iter().all(|task| task.details.is_some()));
    }
}

#[tokio::test]
async fn folded_lists_count_rows_and_carry_blocked_and_group_marks() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let store = fixture(&pool).await;
    let folded = list(&pool, &store, query(TaskListFolding::Folded))
        .await
        .unwrap();
    assert!(
        matches!(
            folded.rows.as_slice(),
            [
                TaskListRow::Task(_),
                TaskListRow::Task(_),
                TaskListRow::Group(_)
            ]
        ),
        "{:?}",
        folded.rows
    );
    let [
        TaskListRow::Task(blocker),
        TaskListRow::Task(independent),
        TaskListRow::Group(group),
    ] = folded.rows.as_slice()
    else {
        return;
    };
    assert_eq!(blocker.task.id, id("FOO-0005"));
    assert_eq!(blocker.dependent_count, 1);
    assert_eq!(blocker.dependents, []);
    assert_eq!(independent.task.id, id("FOO-0003"));
    assert!(independent.task.blocked);
    assert_eq!(independent.task.fold_choice, Some(FoldChoice::Independent));
    assert_eq!(group.path.to_string(), "release_prep");
    assert_eq!(group.member_count, 2);
    assert_eq!(group.representative.id, id("FOO-0002"));
    assert_eq!(
        group.representative.group.as_ref().map(ToString::to_string),
        Some("release_prep".to_string())
    );

    let capped = list(
        &pool,
        &store,
        ListTasks {
            number: TaskListLimit::try_new(2).ok(),
            ..query(TaskListFolding::Folded)
        },
    )
    .await
    .unwrap();
    assert_eq!(capped.rows.len(), 2);
    assert_eq!(capped.hidden, 1);
}

#[tokio::test]
async fn flat_and_tree_lists_keep_every_task() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let store = fixture(&pool).await;
    let flat_list = list(&pool, &store, query(TaskListFolding::Flat))
        .await
        .unwrap();
    assert_eq!(
        listed_ids(&flat_list),
        ["FOO-0005", "FOO-0004", "FOO-0003", "FOO-0002", "FOO-0001"]
    );
    let blocked_states: Vec<bool> = flat(&flat_list).iter().map(|task| task.blocked).collect();
    assert_eq!(blocked_states, [false, true, true, false, true]);

    let tree = list(&pool, &store, query(TaskListFolding::Tree))
        .await
        .unwrap();
    assert!(
        matches!(
            tree.rows.as_slice(),
            [TaskListRow::Task(_), _, TaskListRow::Group(_)]
        ),
        "{:?}",
        tree.rows
    );
    let [TaskListRow::Task(blocker), _, TaskListRow::Group(group)] = tree.rows.as_slice() else {
        return;
    };
    assert_eq!(blocker.dependents[0].task.id, id("FOO-0004"));
    assert_eq!(group.members.len(), 2);
}

#[tokio::test]
async fn group_filters_list_one_expanded_subtree() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let store = fixture(&pool).await;
    let filtered = list(
        &pool,
        &store,
        ListTasks {
            group: Some("release_prep".parse().unwrap()),
            ..query(TaskListFolding::Folded)
        },
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&filtered), ["FOO-0002", "FOO-0001"]);
    assert!(matches!(
        list(
            &pool,
            &store,
            ListTasks {
                group: Some("missing".parse().unwrap()),
                ..query(TaskListFolding::Folded)
            },
        )
        .await,
        Err(ListTasksError::Group(_))
    ));
    assert!(matches!(
        list(
            &pool,
            &store,
            ListTasks {
                project_id: None,
                group: Some("release_prep".parse().unwrap()),
                ..query(TaskListFolding::Folded)
            },
        )
        .await,
        Err(ListTasksError::GroupWithoutProject)
    ));
}

#[tokio::test]
async fn folded_pages_resume_after_their_last_row() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let store = fixture(&pool).await;
    let snapshots = list_tasks::ListTasksSnapshots::default();
    let mut paged = ListTasks {
        page_size: Some(TaskPageSize::try_new(2).unwrap()),
        ..query(TaskListFolding::Folded)
    };
    let run_page = |query: ListTasks| {
        let snapshots = &snapshots;
        let pool = pool.clone();
        let store = &store;
        async move {
            list_tasks::execute(
                &query,
                store,
                &crate::support::project_store(&pool),
                &SqliteTaskGroupStore::new(pool),
                snapshots,
                &FixedSettings::default(),
                &TaskClaims::default(),
            )
            .await
            .unwrap()
        }
    };
    let first = run_page(paged.clone()).await;
    assert_eq!(listed_ids(&first), ["FOO-0005", "FOO-0003"]);
    paged.page_token = first.next_page_token;
    let second = run_page(paged.clone()).await;
    assert_eq!(listed_ids(&second), ["FOO-0002"]);
    assert_eq!(second.next_page_token, None);
    paged.folding = TaskListFolding::Tree;
    assert!(matches!(
        list(&pool, &store, paged).await,
        Err(ListTasksError::InvalidPageToken { .. })
    ));
}
