#![cfg(test)]

use std::time::Duration;

use mimux_application::{
    profiles::{
        add_profile_projects, create_profile, delete_profile, delete_profile_project,
        get_active_profile, list_profiles, move_profile_project, set_active_profile,
        set_profile_file_filter, update_profile,
    },
    projects::create_project,
};
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, ProjectId, ProjectMoveDirection,
};

fn profile_name(value: &str) -> ProfileName {
    ProfileName::try_new(value).unwrap()
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}

fn move_project(
    profile_id: ProfileId,
    project_id: &str,
    position: u32,
    direction: ProjectMoveDirection,
    adjacent_project_id: &str,
) -> move_profile_project::MoveProfileProject {
    move_profile_project::MoveProfileProject {
        profile_id,
        project_id: self::project_id(project_id),
        position,
        direction,
        adjacent_project_id: self::project_id(adjacent_project_id),
    }
}

fn projects_update(
    observed: &[&str],
    replacement: &[&str],
) -> update_profile::ProfileProjectsUpdate {
    update_profile::ProfileProjectsUpdate::try_new(
        observed.iter().map(|value| project_id(value)).collect(),
        replacement.iter().map(|value| project_id(value)).collect(),
    )
    .unwrap()
}

struct TestDatabase {
    pool: sqlx::SqlitePool,
    directory: tempfile::TempDir,
}

impl TestDatabase {
    async fn connection(&self) -> sqlx::pool::PoolConnection<sqlx::Sqlite> {
        self.pool.acquire().await.unwrap()
    }
}

async fn database() -> TestDatabase {
    let directory = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(directory.path());
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&database_path, &migration_pool)
        .await
        .unwrap();
    migration_pool.close().await;
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
    TestDatabase { pool, directory }
}

async fn create(database: &TestDatabase, profile_name: &str) -> ProfileId {
    let mut connection = database.connection().await;
    create_profile::execute(
        create_profile::CreateProfile {
            profile_name: self::profile_name(profile_name),
        },
        &mut connection,
    )
    .await
    .unwrap()
}

async fn stored_profile_id(database: &TestDatabase, profile_name: &str) -> ProfileId {
    let profile_id = sqlx::query_scalar!(
        "SELECT profile_id AS `profile_id!` FROM profile WHERE name = ?1",
        profile_name,
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    ProfileId::try_new(profile_id).unwrap()
}

async fn add_projects(database: &TestDatabase, profile_name: &str, project_ids: &[&str]) {
    let mut connection = database.connection().await;
    for project_id in project_ids {
        let project_id = self::project_id(project_id);
        let normalized = project_id.as_ref().to_ascii_lowercase();
        let result = create_project::execute(
            create_project::CreateProject {
                upload_directory:
                    mimux_models::project::upload_directory::ProjectUploadDirectory::default(),
                project_id,
                display_name: mimux_models::ProjectName::try_new(normalized.clone()).unwrap(),
                directory: mimux_models::ProjectPath::try_new(format!("/tmp/{normalized}"))
                    .unwrap(),
                mux_session_name: mimux_models::ProjectMuxSessionName::try_new(normalized).unwrap(),
                color: None,
                viewable_extensions: mimux_models::ViewableFileExtensions::default(),
                file_ignore_mode: mimux_models::ProjectFileIgnoreMode::GitIgnore,
                push_notifications: mimux_models::ProjectPushNotifications::default(),
            },
            &mut connection,
            &mimux_application::projects::ProjectCatalogCache::default(),
        )
        .await;
        assert!(
            result.is_ok()
                || matches!(
                    result,
                    Err(create_project::CreateProjectError::AlreadyExists)
                )
        );
    }
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_id: stored_profile_id(database, profile_name).await,
            project_ids: project_ids.iter().map(|value| project_id(value)).collect(),
        },
        &mut connection,
    )
    .await
    .unwrap();
}

async fn activate(database: &TestDatabase, profile_name: &str) {
    let mut connection = database.connection().await;
    set_active_profile::execute(
        set_active_profile::SetActiveProfile {
            profile_id: stored_profile_id(database, profile_name).await,
        },
        &mut connection,
    )
    .await
    .unwrap();
}

async fn set_file_filter(
    database: &TestDatabase,
    profile_name: &str,
    file_filter: ProfileFileFilter,
) {
    let mut connection = database.connection().await;
    set_profile_file_filter::execute(
        set_profile_file_filter::SetProfileFileFilter {
            profile_id: stored_profile_id(database, profile_name).await,
            file_filter,
        },
        &mut connection,
    )
    .await
    .unwrap();
}

async fn profiles(database: &TestDatabase) -> Vec<Profile> {
    let mut connection = database.connection().await;
    list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap()
}

fn project_ids<'profiles>(
    profiles: &'profiles [Profile],
    profile_name: &str,
) -> Vec<&'profiles str> {
    profile(profiles, profile_name)
        .projects()
        .iter()
        .map(|project| project.id().as_ref())
        .collect()
}

fn profile<'profiles>(profiles: &'profiles [Profile], profile_name: &str) -> &'profiles Profile {
    profiles
        .iter()
        .find(|profile| profile.name().as_str() == profile_name)
        .unwrap()
}

#[tokio::test]
async fn creates_ordered_profiles_and_trims_profile_names() {
    let database = database().await;

    let empty = profiles(&database).await;
    assert!(empty.is_empty());

    create(&database, "  work  ").await;
    create(&database, "personal").await;

    let profiles = profiles(&database).await;
    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile.name().as_str())
            .collect::<Vec<_>>(),
        ["work", "personal"]
    );
    let positions: Vec<i64> = sqlx::query_scalar("SELECT position FROM profile ORDER BY position")
        .fetch_all(&database.pool)
        .await
        .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn creates_reject_duplicate_normalized_names_without_writing() {
    let database = database().await;
    create(&database, "work").await;

    let mut connection = database.connection().await;
    let error = create_profile::execute(
        create_profile::CreateProfile {
            profile_name: profile_name(" work "),
        },
        &mut connection,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        create_profile::CreateProfileError::AlreadyExists(name) if name.as_str() == "work"
    ));
    drop(connection);
    assert_eq!(profiles(&database).await.len(), 1);
}

#[tokio::test]
async fn appends_projects_in_order_and_skips_duplicates() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE", "TWO"]).await;
    add_projects(&database, "work", &["TWO", "TRI"]).await;

    let profiles = profiles(&database).await;
    assert_eq!(project_ids(&profiles, "work"), ["ONE", "TWO", "TRI"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM profile_project ORDER BY position")
            .fetch_all(&database.pool)
            .await
            .unwrap();
    assert_eq!(positions, [0, 1, 2]);
}

#[tokio::test]
async fn profile_update_replaces_project_membership_and_order_idempotently() {
    let database = database().await;
    let profile_id = create(&database, "work").await;
    add_projects(&database, "work", &["ONE", "TWO", "TRI"]).await;
    let retained_membership_id = sqlx::query_scalar!(
        "SELECT profile_project_id AS `profile_project_id!` FROM profile_project WHERE profile_id = ?1 AND project_id = 'TWO'",
        profile_id.as_ref(),
    )
    .fetch_one(&database.pool)
    .await
    .unwrap();
    let mut connection = database.connection().await;

    for _ in 0..2 {
        update_profile::execute(
            update_profile::UpdateProfile {
                profile_id,
                projects: projects_update(&["ONE", "TWO", "TRI"], &["TRI", "TWO"]),
            },
            &mut connection,
        )
        .await
        .unwrap();
    }

    let updated = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&updated, "work"), ["TRI", "TWO"]);
    let retained_membership_id_after = sqlx::query_scalar!(
        "SELECT profile_project_id AS `profile_project_id!` FROM profile_project WHERE profile_id = ?1 AND project_id = 'TWO'",
        profile_id.as_ref(),
    )
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    assert_eq!(retained_membership_id_after, retained_membership_id);

    let conflict = update_profile::execute(
        update_profile::UpdateProfile {
            profile_id,
            projects: projects_update(&["ONE", "TWO", "TRI"], &["TWO", "TRI"]),
        },
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        update_profile::UpdateProfileError::Conflict
    ));
    assert_eq!(
        project_ids(
            &list_profiles::execute(list_profiles::ListProfiles, &mut connection)
                .await
                .unwrap(),
            "work",
        ),
        ["TRI", "TWO"]
    );
}

#[tokio::test]
async fn file_filter_updates_one_profile_idempotently() {
    let database = database().await;
    create(&database, "work").await;
    create(&database, "personal").await;

    for _ in 0..2 {
        set_file_filter(&database, "work", ProfileFileFilter::AllFiles).await;
        let profiles = profiles(&database).await;
        assert_eq!(
            profile(&profiles, "work").file_filter(),
            ProfileFileFilter::AllFiles,
        );
        assert_eq!(
            profile(&profiles, "personal").file_filter(),
            ProfileFileFilter::ProfileProjects,
        );
    }
}

#[tokio::test]
async fn move_is_optimistic_idempotent_and_rolls_back_conflicts() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE", "TWO", "TRI"]).await;
    let profile_id = stored_profile_id(&database, "work").await;
    let mut connection = database.connection().await;
    move_profile_project::execute(
        move_project(profile_id, "TWO", 1, ProjectMoveDirection::Up, "ONE"),
        &mut connection,
    )
    .await
    .unwrap();
    move_profile_project::execute(
        move_project(profile_id, "TWO", 1, ProjectMoveDirection::Up, "ONE"),
        &mut connection,
    )
    .await
    .unwrap();
    let retry = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&retry, "work"), ["TWO", "ONE", "TRI"]);

    move_profile_project::execute(
        move_project(profile_id, "ONE", 1, ProjectMoveDirection::Down, "TRI"),
        &mut connection,
    )
    .await
    .unwrap();
    let moved_down = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&moved_down, "work"), ["TWO", "TRI", "ONE"]);

    let before = moved_down.clone();
    let conflict = move_profile_project::execute(
        move_project(profile_id, "ONE", 0, ProjectMoveDirection::Up, "TWO"),
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        move_profile_project::MoveProfileProjectError::Conflict
    ));
    assert_eq!(
        list_profiles::execute(list_profiles::ListProfiles, &mut connection)
            .await
            .unwrap(),
        before
    );
}

#[tokio::test]
async fn unknown_selection_preserves_active_profile_and_delete_compacts_positions() {
    let database = database().await;
    create(&database, "first").await;
    let work_profile_id = create(&database, "work").await;
    create(&database, "last").await;
    activate(&database, "work").await;

    let mut connection = database.connection().await;
    let error = set_active_profile::execute(
        set_active_profile::SetActiveProfile {
            profile_id: ProfileId::try_new(999).unwrap(),
        },
        &mut connection,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        set_active_profile::SetActiveProfileError::ProfileNotFound(profile_id)
            if profile_id == ProfileId::try_new(999).unwrap()
    ));
    let active_profile =
        get_active_profile::execute(get_active_profile::GetActiveProfile, &mut connection)
            .await
            .unwrap();
    assert_eq!(active_profile.id(), work_profile_id);

    delete_profile::execute(
        delete_profile::DeleteProfile {
            profile_id: work_profile_id,
        },
        &mut connection,
    )
    .await
    .unwrap();
    let profiles = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert!(matches!(
        get_active_profile::execute(get_active_profile::GetActiveProfile, &mut connection).await,
        Err(get_active_profile::GetActiveProfileError::NoActiveProfile)
    ));
    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile.name().as_str())
            .collect::<Vec<_>>(),
        ["first", "last"]
    );
    let positions: Vec<i64> = sqlx::query_scalar("SELECT position FROM profile ORDER BY position")
        .fetch_all(&mut *connection)
        .await
        .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn second_writer_waits_for_an_overlapping_write_transaction() {
    let database = database().await;
    let profile_id = create(&database, "work").await;
    add_projects(&database, "work", &["ONE", "TWO"]).await;

    let blocking_writer = database.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let mut delete_connection = database.connection().await;
    let delete = delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_id,
            project_id: project_id("ONE"),
        },
        &mut delete_connection,
    );
    tokio::pin!(delete);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut delete)
            .await
            .is_err()
    );
    blocking_writer.commit().await.unwrap();

    tokio::time::timeout(Duration::from_secs(5), delete)
        .await
        .unwrap()
        .unwrap();
    let profiles = profiles(&database).await;
    assert_eq!(project_ids(&profiles, "work"), ["TWO"]);
}

#[tokio::test]
async fn rows_survive_reopening_the_same_database() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE"]).await;
    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.pool);

    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
    let mut connection = pool.acquire().await.unwrap();
    let profiles = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&profiles, "work"), ["ONE"]);
}

#[tokio::test]
async fn normalizes_project_ids_before_restart_move_and_compacting_delete() {
    let database = database().await;
    let profile_id = create(&database, "work").await;
    add_projects(&database, "work", &[" mux ", "MUX", "loom"]).await;

    let project_ids_stored: Vec<String> =
        sqlx::query_scalar("SELECT project_id FROM profile_project ORDER BY position")
            .fetch_all(&database.pool)
            .await
            .unwrap();
    assert_eq!(project_ids_stored, ["MUX", "LOOM"]);

    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.pool);
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .unwrap();
    mimux_infra::db::check_database_ready(&pool).await.unwrap();
    let mut connection = pool.acquire().await.unwrap();

    move_profile_project::execute(
        move_project(profile_id, "LOOM", 1, ProjectMoveDirection::Up, "MUX"),
        &mut connection,
    )
    .await
    .unwrap();
    let moved = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&moved, "work"), ["LOOM", "MUX"]);

    delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_id,
            project_id: project_id("MUX"),
        },
        &mut connection,
    )
    .await
    .unwrap();
    let deleted = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(project_ids(&deleted, "work"), ["LOOM"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM profile_project ORDER BY position")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert_eq!(positions, [0]);
}

#[tokio::test]
async fn rejects_invalid_rows_when_reconstructing_the_model() {
    let database = database().await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('', 0)")
        .execute(&database.pool)
        .await
        .unwrap();

    let mut connection = database.connection().await;
    let error = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        list_profiles::ListProfilesError::Unexpected(_)
    ));
}
