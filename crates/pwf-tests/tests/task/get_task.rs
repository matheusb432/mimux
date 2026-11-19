use pwf_application::task::{get_task, get_task_inspection, get_task_record};
use pwf_models::task::{EffortTier, PriorityTier, TaskBody, TaskTags};
use pwf_wire::task::{GetTaskInspection, RawTaskTags, StoredBlockedBy, TaskInspectionOutcome};

use crate::support::{InMemoryStore, insert_project, task_record};

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn get_task_returns_parsed_values_without_changing_the_body(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let mut record = task_record("FOO-0001");
    record.title = "Typed task".to_string();
    record.body = "\n  exact authored body  \n".to_string();
    record.tags = Some(RawTaskTags::new("[Rust, SQLite]"));
    record.effort = Some(" high ".to_string());
    record.priority = Some("highest".to_string());
    record.commits = Some("'a..b, a..b, c..d'".to_string());
    record.created_at = Some("2026-07-26T12:34:56Z".parse().unwrap());
    let store = InMemoryStore::default().with_project("foo", vec![record.clone()]);
    let task = get_task::execute(
        &record.id,
        &store,
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
    )
    .await
    .unwrap();
    assert_eq!(task.title.as_ref(), "Typed task");
    assert_eq!(task.body.as_ref(), record.body);
    assert_eq!(
        task.tags.as_ref(),
        Some(&TaskTags::parse_frontmatter("[rust, sqlite]").unwrap())
    );
    assert_eq!(task.effort, Some(EffortTier::High));
    assert_eq!(task.priority, Some(PriorityTier::Highest));
    assert_eq!(task.commits.as_ref().unwrap().as_ref(), "a..b, c..d");
    assert_eq!(task.created_at, record.created_at);
    assert_eq!(task.revision, record.revision);
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn get_task_rejects_malformed_metadata_while_raw_lookup_preserves_it(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    for field in [
        "title",
        "tags",
        "effort",
        "priority",
        "commits",
        "blocked_by",
    ] {
        let mut record = task_record("FOO-0001");
        match field {
            "title" => record.title = "x".repeat(201),
            "tags" => record.tags = Some(RawTaskTags::new("[]")),
            "effort" => record.effort = Some("extreme".to_string()),
            "priority" => record.priority = Some("urgent".to_string()),
            "commits" => record.commits = Some("''".to_string()),
            "blocked_by" => {
                record.blocked_by = StoredBlockedBy::Malformed {
                    raw: "bad links".to_string(),
                    reason: "expected a sequence".to_string(),
                }
            }
            _ => {}
        }
        let store = InMemoryStore::default().with_project("foo", vec![record.clone()]);
        assert_eq!(
            get_task_record::execute(
                &record.id,
                &store,
                &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
                &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone())
            )
            .await
            .unwrap()
            .record,
            record
        );
        let error = get_task::execute(
            &record.id,
            &store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains(field), "{error}");
        assert!(
            error.contains(record.locator.to_string().as_str()),
            "{error}"
        );
        let reads = store.record_reads().len();
        let inspected = get_task_inspection::execute(
            &GetTaskInspection {
                id: record.id.clone(),
                include_body: false,
            },
            &store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
            &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        )
        .await
        .unwrap();
        assert_eq!(store.record_reads().len(), reads + 1);
        assert_eq!(inspected.body, None);
        assert_eq!(inspected.locator, record.locator);
        assert!(
            matches!(inspected.metadata, TaskInspectionOutcome::Repair { title_raw, diagnostic } if title_raw == record.title && diagnostic == error)
        );
    }
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn task_inspection_selects_the_body_without_weakening_metadata_checks(
    pool: sqlx::SqlitePool,
) {
    insert_project(&pool, "FOO", "foo", "/projects/foo", "/tasks/foo", false).await;
    let mut record = task_record("FOO-0001");
    record.body.clear();
    let store = InMemoryStore::default().with_project("foo", vec![record.clone()]);
    for include_body in [false, true] {
        let inspected = get_task_inspection::execute(
            &GetTaskInspection {
                id: record.id.clone(),
                include_body,
            },
            &store,
            &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
            &pwf_infra::task_group_store::SqliteTaskGroupStore::new(pool.clone()),
        )
        .await
        .unwrap();
        assert!(
            matches!(inspected.metadata, TaskInspectionOutcome::Valid(metadata) if metadata.title.as_ref() == record.title)
        );
        assert_eq!(
            inspected.body.as_ref().map(TaskBody::as_str),
            include_body.then_some("")
        );
    }
    assert_eq!(store.record_reads(), [record.id.clone(), record.id]);
}
