use pwf_application::task::{
    get_task_inspection, get_task_record,
    get_task_record::GetTaskRecordError,
    group::{ReadTaskGroupingError, TaskGroupTreeError},
};
use pwf_wire::task::{GetTaskInspection, StoredBlockedBy, TaskRecord};

use crate::support::{FOO_0001_SOURCE, InMemoryStore, insert_project, staged_task, task_record};

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn retrieval_preserves_malformed_metadata(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let record = TaskRecord {
        title: "x".repeat(201),
        effort: Some("extreme".to_string()),
        priority: Some("urgent".to_string()),
        blocked_by: StoredBlockedBy::Malformed {
            raw: "bad links".to_string(),
            reason: "expected a sequence".to_string(),
        },
        ..task_record("FOO-0001")
    };
    let store = InMemoryStore::default().with_project("foo", vec![record.clone()]);
    let result = get_task_record::execute(
        &record.id,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
    )
    .await
    .unwrap();
    assert_eq!(result.record, record);
    assert_eq!((result.group, result.fold_choice), (None, None));
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn retrieval_preserves_source_and_revision(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let (store, _) = staged_task();
    let record = get_task_record::execute(
        &"FOO-0001".parse().unwrap(),
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
    )
    .await
    .unwrap()
    .record;
    assert_eq!(record.source, FOO_0001_SOURCE);
    assert_eq!(record.revision.as_ref().len(), 64);
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn absent_tasks_and_ineligible_projects_are_not_found(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    insert_project(&pool, "BAR", "bar", "/projects/bar", "/tasks/bar", true).await;
    let store = InMemoryStore::default().with_project("bar", vec![task_record("BAR-0001")]);
    for id in ["FOO-0001", "BAR-0001", "MISS-0001"] {
        let error = get_task_record::execute(
            &id.parse().unwrap(),
            &store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
            &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        )
        .await
        .unwrap_err();
        assert!(matches!(error, GetTaskRecordError::TaskNotFound { .. }));
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn ungrouped_reads_reject_an_unrelated_invalid_group_tree(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    sqlx::query(
        "INSERT INTO tasks_task_groups (id, project_id, name) VALUES
        (1, 'FOO', 'first'), (2, 'FOO', 'second')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE tasks_task_groups SET parent_id = 3 - id")
        .execute(&pool)
        .await
        .unwrap();
    let record = task_record("FOO-0001");
    let tasks = InMemoryStore::default().with_project("foo", vec![record.clone()]);
    let projects = pwf_infra::project_store::SqliteProjectStore::new(pool.clone());
    let groups = pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool);
    let record_error = get_task_record::execute(&record.id, &tasks, &projects, &groups)
        .await
        .unwrap_err();
    let inspection_error = get_task_inspection::execute(
        &GetTaskInspection {
            id: record.id,
            include_body: false,
        },
        &tasks,
        &projects,
        &groups,
    )
    .await
    .unwrap_err();
    for error in [record_error, inspection_error] {
        assert!(matches!(
            error,
            GetTaskRecordError::ReadGroups(ReadTaskGroupingError::Tree {
                source: TaskGroupTreeError::Cycle { .. },
                ..
            })
        ));
    }
}
