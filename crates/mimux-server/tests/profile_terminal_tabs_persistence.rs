#![cfg(test)]

use mimux_application::{
    profile_terminal_tabs::{
        close_profile_terminal_tabs, get_profile_terminal_tabs, open_profile_terminal_tab,
    },
    profiles::{add_profile_projects, update_profile},
    projects::{pause_project, update_project},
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
    SessionName::try_new(value.to_owned()).unwrap()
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

async fn seed_full_profile(
    database: &TestDatabase,
    profile_id: ProfileId,
    first_position: i64,
) -> Vec<ProjectId> {
    let mut project_ids = Vec::new();
    for index in 0_u8..16 {
        let project_id = format!("A{}", char::from(b'A' + index));
        let session_name = format!("project_{index}");
        seed_project(
            database,
            profile_id,
            &project_id,
            &session_name,
            i64::from(index) + first_position,
        )
        .await;
        open(database, profile_id, &session_name).await;
        project_ids.push(ProjectId::try_new(project_id).unwrap());
    }
    project_ids
}

#[tokio::test]
async fn tab_mutations_are_idempotent_shared_by_project_and_survive_reconnect() {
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
    assert_eq!(
        personal_tabs.session_names().collect::<Vec<_>>(),
        additional.session_names().collect::<Vec<_>>()
    );
    drop(connection);

    let personal_tabs = open(&database, personal, "mimux").await;
    assert_eq!(
        personal_tabs.session_names().collect::<Vec<_>>(),
        [&session_name("mimux"), &session_name("mimux-1")]
    );

    let mut connection = database.connection().await;
    let closed = close_profile_terminal_tabs::execute(
        close_profile_terminal_tabs::CloseProfileTerminalTabs {
            profile_id: personal,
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
    let work_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id: work },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(
        work_tabs.session_names().collect::<Vec<_>>(),
        closed.session_names().collect::<Vec<_>>()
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
async fn closing_profile_tabs_leaves_other_profiles_exclusive_projects_open() {
    let database = database().await;
    let work = seed_profile(&database, "work", 0).await;
    let personal = seed_profile(&database, "personal", 1).await;
    seed_project(&database, work, "MUX", "mimux", 0).await;
    seed_project(&database, personal, "BET", "beta", 1).await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) VALUES (?1, 'MUX', 0)",
    )
    .bind(personal.as_ref())
    .execute(&database.pool)
    .await
    .unwrap();
    open(&database, work, "mimux").await;
    open(&database, personal, "beta").await;

    let mut connection = database.connection().await;
    let closed = close_profile_terminal_tabs::execute(
        close_profile_terminal_tabs::CloseProfileTerminalTabs {
            profile_id: work,
            session_names: vec![session_name("mimux"), session_name("beta")],
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(closed.tabs(), []);
    let personal_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs {
            profile_id: personal,
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(
        personal_tabs.session_names().collect::<Vec<_>>(),
        [&session_name("beta")]
    );
}

#[tokio::test]
async fn opening_a_shared_project_respects_capacity_in_every_profile() {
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
    seed_full_profile(&database, personal, 1).await;

    let mut connection = database.connection().await;
    let error = open_profile_terminal_tab::execute(
        open_profile_terminal_tab::OpenProfileTerminalTab {
            profile_id: work,
            session_name: session_name("mimux"),
        },
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        open_profile_terminal_tab::OpenProfileTerminalTabError::Capacity(id)
            if id == personal
    ));
}

#[tokio::test]
async fn adding_a_project_rejects_tab_overflow_without_changing_membership() {
    let database = database().await;
    let work = seed_profile(&database, "work", 0).await;
    let personal = seed_profile(&database, "personal", 1).await;
    seed_project(&database, work, "MUX", "mimux", 0).await;
    open(&database, work, "mimux").await;
    let project_ids = seed_full_profile(&database, personal, 0).await;
    let mux_id = ProjectId::try_new("MUX".to_owned()).unwrap();

    let mut connection = database.connection().await;
    let error = add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_id: personal,
            project_ids: vec![mux_id.clone()],
        },
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        add_profile_projects::AddProfileProjectsError::TerminalTabLimitReached
    ));
    drop(connection);

    let mut connection = database.connection().await;
    let error = update_profile::execute(
        update_profile::UpdateProfile {
            profile_id: personal,
            projects: update_profile::ProfileProjectsUpdate::try_new(
                project_ids.clone(),
                project_ids.into_iter().chain([mux_id]).collect(),
            )
            .unwrap(),
        },
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        update_profile::UpdateProfileError::TerminalTabLimitReached
    ));
    let tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs {
            profile_id: personal,
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(tabs.tabs().len(), 16);
    assert!(!tabs.contains_session(&session_name("mimux")));
}

#[tokio::test]
async fn project_session_rename_and_pause_close_affected_tabs() {
    let database = database().await;
    let db = mimux_infra::app_db::SqliteAppDb::new(database.pool.clone());
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "MUX", "mimux", 0).await;
    open(&database, profile_id, "mimux").await;

    let mut connection = database.connection().await;
    update_project::execute(
        update_project::UpdateProject {
            project_id: ProjectId::try_new("MUX".to_owned()).unwrap(),
            changes: mimux_models::ProjectChanges {
                mux_session_name: mimux_models::SetField::Set(
                    ProjectMuxSessionName::try_new("renamed".to_owned()).unwrap(),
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
    assert_eq!(tabs.tabs(), []);
    drop(connection);

    open(&database, profile_id, "renamed").await;
    let mut connection = database.connection().await;
    pause_project::execute(
        pause_project::PauseProject {
            project_id: ProjectId::try_new("MUX".to_owned()).unwrap(),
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
    assert_eq!(tabs.tabs(), []);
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
