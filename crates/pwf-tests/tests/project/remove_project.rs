use pwf_application::project::{
    list_projects,
    remove_project::{self, RemoveProjectError},
};
use pwf_wire::project::ProjectStatusFilter;

use crate::support::insert_project;

async fn count(pool: &sqlx::SqlitePool, statement: &'static str) -> i64 {
    sqlx::query_scalar(statement).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn removal_drops_the_project_and_its_settings_and_leaves_others() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", true).await;
    insert_project(&pool, "BAR", "bar", "/work/bar", "/tasks/bar", false).await;
    sqlx::query(
        "INSERT INTO tasks_task_groups (id, project_id, name) VALUES (1, 'FOO', 'release')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) \
         VALUES ('FOO', 1, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let projects = crate::support::project_store(&pool);

    remove_project::execute("FOO".parse().unwrap(), &projects)
        .await
        .unwrap();

    let listed = list_projects::execute(ProjectStatusFilter::IncludingPaused, &projects)
        .await
        .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|project| project.id.as_ref())
            .collect::<Vec<_>>(),
        ["BAR"]
    );
    for statement in [
        "SELECT count(*) FROM tasks_project_settings WHERE project_id = 'FOO'",
        "SELECT count(*) FROM tasks_task_groups WHERE project_id = 'FOO'",
        "SELECT count(*) FROM tasks_task_group_members WHERE project_id = 'FOO'",
    ] {
        assert_eq!(count(&pool, statement).await, 0, "{statement}");
    }
    let repeated = remove_project::execute("FOO".parse().unwrap(), &projects)
        .await
        .unwrap_err();
    assert!(matches!(
        repeated,
        RemoveProjectError::ProjectNotFound { .. }
    ));
    pool.close().await;
}
