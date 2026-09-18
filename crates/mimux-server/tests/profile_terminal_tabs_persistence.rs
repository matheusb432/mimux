#![cfg(test)]

use mimux_application::{
    profile_terminal_tabs::{
        close_profile_terminal_tabs, get_profile_terminal_tabs, open_profile_terminal_tab,
    },
    projects::{disable_project, update_project},
};
use mimux_models::{
    ProfileId, ProjectId, ProjectMuxSessionName, ProjectUpdateWarning, SessionName,
};

struct TestDatabase {
    pool: sqlx::SqlitePool,
    path: std::path::PathBuf,
    _directory: tempfile::TempDir,
}

impl TestDatabase {
    async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Sqlite> {
        self.pool.acquire().await.unwrap()
    }
}

async fn database() -> TestDatabase {
    let directory = tempfile::tempdir().unwrap();
    let path = mimux_infra::db::database_path_in(directory.path());
    let migration_pool = mimux_infra::db::build_migration_pool(&path).await.unwrap();
    mimux_infra::db::migrate_database(&path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let pool = mimux_infra::db::build_runtime_pool(&path).await.unwrap();
    TestDatabase {
        pool,
        path,
        _directory: directory,
    }
}

fn session_name(value: &str) -> SessionName {
    SessionName::try_new(value).unwrap()
}

async fn seed_profile(database: &TestDatabase, name: &str, position: i64) -> ProfileId {
    let appearance = mimux_models::profiles::appearance::ProfileAppearance::candidates()
        .nth(usize::try_from(position).unwrap())
        .unwrap();
    let profile_id: i64 = sqlx::query_scalar(
        "INSERT INTO profile (name, position, appearance_icon, appearance_color) VALUES (?1, ?2, ?3, ?4) RETURNING profile_id",
    )
    .bind(name)
    .bind(position)
    .bind(appearance.icon().as_str())
    .bind(appearance.color().rgb().to_string())
    .fetch_one(&database.pool)
    .await
    .unwrap();
    ProfileId::try_new(profile_id).unwrap()
}

async fn seed_project(
    database: &TestDatabase,
    profile_id: ProfileId,
    project_id: &str,
    session_name: &str,
    position: i64,
) {
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES (?1, ?2, ?3, ?4)",
    )
    .bind(project_id)
    .bind(format!("Project {project_id}"))
    .bind(format!("/projects/{}", project_id.to_ascii_lowercase()))
    .bind(session_name)
    .execute(&database.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) VALUES (?1, ?2, ?3)",
    )
    .bind(profile_id.as_ref())
    .bind(project_id)
    .bind(position)
    .execute(&database.pool)
    .await
    .unwrap();
}

async fn open(
    database: &TestDatabase,
    profile_id: ProfileId,
    session_name: &str,
) -> mimux_models::ProfileTerminalTabs {
    let mut connection = database.connection().await;
    open_profile_terminal_tab::execute(
        open_profile_terminal_tab::OpenProfileTerminalTab {
            profile_id,
            session_name: self::session_name(session_name),
        },
        &mut connection,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn tab_mutations_are_idempotent_profile_scoped_and_survive_reconnect() {
    let database = database().await;
    let work = seed_profile(&database, "work", 0).await;
    let personal = seed_profile(&database, "personal", 1).await;
    seed_project(&database, work, "MUX", "mimux", 0).await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) VALUES (?1, 'MUX', 0)",
    )
    .bind(personal.as_ref())
    .execute(&database.pool)
    .await
    .unwrap();

    let opened = open(&database, work, "mimux").await;
    let idempotent = open(&database, work, "mimux").await;
    assert_eq!(idempotent, opened);
    let additional = open(&database, work, "mimux-1").await;
    assert_eq!(
        additional.session_names().collect::<Vec<_>>(),
        [&session_name("mimux"), &session_name("mimux-1")]
    );

    let mut connection = database.connection().await;
    let personal_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs {
            profile_id: personal,
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert!(personal_tabs.tabs().is_empty());
    drop(connection);

    let personal_tabs = open(&database, personal, "mimux").await;
    assert_eq!(
        personal_tabs.session_names().collect::<Vec<_>>(),
        [&session_name("mimux")]
    );

    let mut connection = database.connection().await;
    let closed = close_profile_terminal_tabs::execute(
        close_profile_terminal_tabs::CloseProfileTerminalTabs {
            profile_id: work,
            session_names: vec![session_name("mimux-1")],
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(
        closed.session_names().collect::<Vec<_>>(),
        [&session_name("mimux")]
    );
    drop(connection);

    database.pool.close().await;
    let reopened = mimux_infra::db::build_runtime_pool(&database.path)
        .await
        .unwrap();
    let mut connection = reopened.acquire().await.unwrap();
    let restored = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id: work },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(
        restored.session_names().collect::<Vec<_>>(),
        [&session_name("mimux")]
    );
}

#[tokio::test]
async fn project_session_rename_and_disable_close_affected_tabs() {
    let database = database().await;
    let db = mimux_infra::app_db::SqliteAppDb::new(database.pool.clone());
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "MUX", "mimux", 0).await;
    open(&database, profile_id, "mimux").await;

    let mut connection = database.connection().await;
    update_project::execute(
        update_project::UpdateProject {
            project_id: ProjectId::try_new("MUX").unwrap(),
            changes: mimux_models::ProjectChanges {
                mux_session_name: mimux_models::SetField::Set(
                    ProjectMuxSessionName::try_new("renamed").unwrap(),
                ),
                ..mimux_models::ProjectChanges::default()
            },
            acknowledged_warnings: [ProjectUpdateWarning::MuxSessionRenamed]
                .into_iter()
                .collect(),
        },
        &db,
    )
    .await
    .unwrap();
    let tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
    )
    .await
    .unwrap();
    assert!(tabs.tabs().is_empty());
    drop(connection);

    open(&database, profile_id, "renamed").await;
    let mut connection = database.connection().await;
    disable_project::execute(
        disable_project::DisableProject {
            project_id: ProjectId::try_new("MUX").unwrap(),
        },
        &db,
    )
    .await
    .unwrap();
    let tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
    )
    .await
    .unwrap();
    assert!(tabs.tabs().is_empty());
}

#[tokio::test]
async fn tab_capacity_rejects_only_the_seventeenth_distinct_session() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    for index in 0_u8..16 {
        let project_id = format!("A{}", char::from(b'A' + index));
        let session_name = format!("project_{index}");
        seed_project(
            &database,
            profile_id,
            &project_id,
            &session_name,
            i64::from(index),
        )
        .await;
        open(&database, profile_id, &session_name).await;
    }
    seed_project(&database, profile_id, "AQ", "project_16", 16).await;

    let mut connection = database.connection().await;
    let error = open_profile_terminal_tab::execute(
        open_profile_terminal_tab::OpenProfileTerminalTab {
            profile_id,
            session_name: session_name("project_16"),
        },
        &mut connection,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        open_profile_terminal_tab::OpenProfileTerminalTabError::Capacity(id)
            if id == profile_id
    ));
}
