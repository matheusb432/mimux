use pwf_application::project::{add_project, add_project::*};
use pwf_models::project::{
    HomeDirectory, ProjectId, ProjectName, ProjectSource, ProjectSourceKind, ProjectSourceValue,
    ProjectTasks, ProjectTasksKind, ProjectTasksPath,
};
use pwf_wire::project::ProjectFields;

use crate::support::insert_project;

fn project(project_id: &str, title: &str, source_value: &str, tasks_path: &str) -> ProjectFields {
    ProjectFields {
        obsidian_vault: None,
        snapshot_enabled: false,
        id: project_id.parse().unwrap(),
        title: ProjectName::try_new(title).unwrap(),
        source: Some(ProjectSource::new(
            ProjectSourceKind::Directory,
            ProjectSourceValue::try_new(source_value).unwrap(),
        )),
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(tasks_path).unwrap(),
        ),
    }
}

fn home() -> HomeDirectory {
    HomeDirectory::new("/home/tester".into())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_source_another_project_holds_is_refused(pool: sqlx::SqlitePool) {
    let home = home();

    add_project::execute(
        project("ONE", "one", "/work/shared", "/tasks/one"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap();
    let error = add_project::execute(
        project("TWO", "two", "/work/shared", "/tasks/two"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        AddProjectError::DuplicateProjectDirectory { .. }
    ));
    let settings_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tasks_project_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(settings_count, 1);
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn duplicate_project_id_is_classified(pool: sqlx::SqlitePool) {
    let home = home();
    add_project::execute(
        project("FOO", "foo", "/work/foo", "/tasks/foo"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap();

    let error = add_project::execute(
        project("foo", "other", "/work/other", "/tasks/other"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        AddProjectError::DuplicateProjectId { id }
            if id == ProjectId::try_new("FOO").unwrap()
    ));
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn duplicate_project_title_is_classified(pool: sqlx::SqlitePool) {
    let home = home();
    add_project::execute(
        project("FOO", "foo", "/work/foo", "/tasks/foo"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap();

    let error = add_project::execute(
        project("ALT", "foo", "/work/other", "/tasks/other"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        AddProjectError::DuplicateProjectTitle { title }
            if title == ProjectName::try_new("foo").unwrap()
    ));
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn a_refused_registration_leaves_no_project(pool: sqlx::SqlitePool) {
    let home = home();
    add_project::execute(
        project("FOO", "foo", "/work/foo", "/tasks/foo"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap();

    let error = add_project::execute(
        project("ALT", "foo", "/work/rolled-back", "/tasks/other"),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        AddProjectError::DuplicateProjectTitle { .. }
    ));
    let held: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM test_catalogue_project WHERE project_id = 'ALT') \
             + (SELECT COUNT(*) FROM tasks_project_settings WHERE project_id = 'ALT')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(held, 0);
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn runtime_alias_of_paused_project_is_rejected(pool: sqlx::SqlitePool) {
    let home_path = std::path::PathBuf::from("/home/tester");
    let home = HomeDirectory::new(home_path.clone());
    let resolved_path = home_path.join("tasks/shared");
    insert_project(&pool, "FOO", "foo", "/work/foo", "~/tasks/shared", true).await;

    let error = add_project::execute(
        project(
            "ALT",
            "other",
            "/work/ALT",
            &resolved_path.to_string_lossy(),
        ),
        &crate::support::project_store(&pool),
        &home,
    )
    .await
    .unwrap_err();

    assert_eq!(
        error.to_string(),
        format!(
            "managed projects ALT and FOO resolve to the same task location: {}",
            resolved_path.display()
        )
    );
    pool.close().await;
}
