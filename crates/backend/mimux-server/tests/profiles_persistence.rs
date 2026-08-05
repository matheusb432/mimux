#![cfg(test)]

use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use mimux_application::{
    ports::AppDbStore,
    profiles::{
        add_profile_projects, create_profile, delete_profile, delete_profile_project, get_profiles,
        move_profile_project, set_active_profile, set_profile_file_access,
        set_profile_project_appearance,
    },
};
use mimux_infra::SqliteStore;
use mimux_wire::{
    AddProfileProjectsRequest, CreateProfileRequest, MoveProfileProjectRequest,
    ProjectMoveDirection, SetActiveProfileRequest, SetProfileFileAccessRequest,
    SetProfileProjectAppearanceRequest,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

struct TestDatabase {
    store: SqliteStore,
    directory: tempfile::TempDir,
}

struct ReadGate {
    entered: tokio::sync::Notify,
    entered_once: AtomicBool,
    released: Mutex<bool>,
    released_changed: Condvar,
}

impl ReadGate {
    fn new() -> Self {
        Self {
            entered: tokio::sync::Notify::new(),
            entered_once: AtomicBool::new(false),
            released: Mutex::new(false),
            released_changed: Condvar::new(),
        }
    }

    fn wait_once(&self) -> bool {
        if self.entered_once.swap(true, Ordering::SeqCst) {
            return true;
        }

        self.entered.notify_one();
        let released = self.released.lock().unwrap();
        let (released, timeout) = self
            .released_changed
            .wait_timeout_while(released, Duration::from_secs(5), |released| !*released)
            .unwrap();
        !timeout.timed_out() || *released
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.released_changed.notify_one();
    }
}

async fn database() -> TestDatabase {
    let directory = tempfile::tempdir().unwrap();
    let pool = mimux_infra::db::build_pool(&mimux_infra::db::database_path_in(directory.path()))
        .await
        .unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    TestDatabase {
        store: SqliteStore::new(pool),
        directory,
    }
}

async fn create(database: &TestDatabase, profile_name: &str) {
    create_profile::execute(
        create_profile::CreateProfile {
            request: CreateProfileRequest {
                profile_name: profile_name.into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn add_projects(database: &TestDatabase, profile_name: &str, project_session_names: &[&str]) {
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_name: profile_name.into(),
            request: AddProfileProjectsRequest {
                project_session_names: project_session_names
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn activate(database: &TestDatabase, profile_name: &str) {
    set_active_profile::execute(
        set_active_profile::SetActiveProfile {
            request: SetActiveProfileRequest {
                profile_name: profile_name.into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn set_file_access(database: &TestDatabase, profile_name: &str, all_files_enabled: bool) {
    set_profile_file_access::execute(
        set_profile_file_access::SetProfileFileAccess {
            profile_name: profile_name.into(),
            request: SetProfileFileAccessRequest { all_files_enabled },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn profiles(database: &TestDatabase) -> mimux_models::Profiles {
    get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap()
}

fn project_session_names<'profiles>(
    profiles: &'profiles mimux_models::Profiles,
    profile_name: &str,
) -> Vec<&'profiles str> {
    profiles
        .profile(profile_name)
        .unwrap()
        .projects()
        .iter()
        .map(AsRef::as_ref)
        .collect()
}

#[tokio::test]
async fn creates_ordered_profiles_and_trims_profile_names() {
    let database = database().await;

    let empty = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(empty, mimux_models::Profiles::default());

    create(&database, "  work  ").await;
    create(&database, "personal").await;

    let profiles = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(
        profiles
            .profiles()
            .iter()
            .map(|profile| profile.name().as_str())
            .collect::<Vec<_>>(),
        ["work", "personal"]
    );
    let positions: Vec<i64> = sqlx::query_scalar("SELECT position FROM profile ORDER BY position")
        .fetch_all(database.store.pool())
        .await
        .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn creates_reject_duplicate_normalized_names_without_writing() {
    let database = database().await;
    create(&database, "work").await;

    let error = create_profile::execute(
        create_profile::CreateProfile {
            request: CreateProfileRequest {
                profile_name: " work ".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        create_profile::Error::AlreadyExists { profile_name } if profile_name == "work"
    ));
    assert_eq!(
        get_profiles::execute(get_profiles::GetProfiles, &database.store)
            .await
            .unwrap()
            .profiles()
            .len(),
        1
    );
}

#[tokio::test]
async fn appends_projects_in_order_and_skips_duplicates() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["one", "two"]).await;
    add_projects(&database, "work", &["two", "three"]).await;

    let profiles = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(
        project_session_names(&profiles, "work"),
        ["one", "two", "three"]
    );
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM profile_project ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0, 1, 2]);
}

#[tokio::test]
async fn file_access_updates_one_profile_idempotently() {
    let database = database().await;
    create(&database, "work").await;
    create(&database, "personal").await;

    for _ in 0..2 {
        set_file_access(&database, "work", true).await;
        let profiles = profiles(&database).await;
        assert!(profiles.profile("work").unwrap().all_files_enabled());
        assert!(!profiles.profile("personal").unwrap().all_files_enabled());
    }
}

#[tokio::test]
async fn project_appearance_is_scoped_to_one_profile_project_and_persists() {
    let database = database().await;
    create(&database, "work").await;
    create(&database, "personal").await;
    add_projects(&database, "work", &["shared"]).await;
    add_projects(&database, "personal", &["shared"]).await;

    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: "work".into(),
            project_session_name: "shared".into(),
            request: SetProfileProjectAppearanceRequest {
                icon: "database".into(),
                color: "teal".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
    let updated = profiles(&database).await;
    let work = updated.profile("work").unwrap();
    let personal = updated.profile("personal").unwrap();
    assert_eq!(
        work.project_appearance(&work.projects()[0]),
        Some(mimux_models::ProjectAppearance::new(
            mimux_models::ProjectIcon::Database,
            mimux_models::ProjectColor::Teal,
        ))
    );
    assert_eq!(
        personal.project_appearance(&personal.projects()[0]),
        Some(mimux_models::ProjectAppearance::default())
    );
}

#[tokio::test]
async fn project_appearance_accepts_any_lucide_id_and_rejects_invalid_ids() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["one"]).await;

    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: "work".into(),
            project_session_name: "one".into(),
            request: SetProfileProjectAppearanceRequest {
                icon: "gamepad-2".into(),
                color: "teal".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(
        profiles(&database)
            .await
            .profile("work")
            .unwrap()
            .project_appearance(&mimux_models::SessionName::try_new("one").unwrap())
            .unwrap()
            .icon()
            .as_str(),
        "gamepad-2"
    );

    let invalid = set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: "work".into(),
            project_session_name: "one".into(),
            request: SetProfileProjectAppearanceRequest {
                icon: "not a lucide icon".into(),
                color: "teal".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        invalid,
        set_profile_project_appearance::Error::InvalidAppearance(_)
    ));

    let missing = set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: "work".into(),
            project_session_name: "ghost".into(),
            request: SetProfileProjectAppearanceRequest {
                icon: "database".into(),
                color: "teal".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        missing,
        set_profile_project_appearance::Error::ProjectNotFound {
            profile_name,
            project_session_name,
        } if profile_name == "work" && project_session_name == "ghost"
    ));
}

#[tokio::test]
async fn move_is_optimistic_idempotent_and_rolls_back_conflicts() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["one", "two", "three"]).await;
    let request = MoveProfileProjectRequest {
        profile_name: "work".into(),
        project_session_name: "two".into(),
        position: 1,
        direction: ProjectMoveDirection::Up,
        adjacent_project_session_name: "one".into(),
    };

    move_profile_project::execute(
        move_profile_project::MoveProfileProject {
            request: request.clone(),
        },
        &database.store,
    )
    .await
    .unwrap();
    move_profile_project::execute(
        move_profile_project::MoveProfileProject { request },
        &database.store,
    )
    .await
    .unwrap();
    let retry = profiles(&database).await;
    assert_eq!(
        project_session_names(&retry, "work"),
        ["two", "one", "three"]
    );

    move_profile_project::execute(
        move_profile_project::MoveProfileProject {
            request: MoveProfileProjectRequest {
                profile_name: "work".into(),
                project_session_name: "one".into(),
                position: 1,
                direction: ProjectMoveDirection::Down,
                adjacent_project_session_name: "three".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
    let moved_down = profiles(&database).await;
    assert_eq!(
        project_session_names(&moved_down, "work"),
        ["two", "three", "one"]
    );

    let before = moved_down.clone();
    let conflict = move_profile_project::execute(
        move_profile_project::MoveProfileProject {
            request: MoveProfileProjectRequest {
                profile_name: "work".into(),
                project_session_name: "one".into(),
                position: 0,
                direction: ProjectMoveDirection::Up,
                adjacent_project_session_name: "two".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(conflict, move_profile_project::Error::Conflict));
    assert_eq!(
        get_profiles::execute(get_profiles::GetProfiles, &database.store)
            .await
            .unwrap(),
        before
    );
}

#[tokio::test]
async fn unknown_selection_preserves_active_profile_and_delete_compacts_positions() {
    let database = database().await;
    create(&database, "first").await;
    create(&database, "work").await;
    create(&database, "last").await;
    activate(&database, "work").await;

    let error = set_active_profile::execute(
        set_active_profile::SetActiveProfile {
            request: SetActiveProfileRequest {
                profile_name: "ghost".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        set_active_profile::Error::ProfileNotFound { profile_name } if profile_name == "ghost"
    ));
    let profiles_selected = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(
        profiles_selected
            .active_profile_name()
            .map(mimux_models::ProfileName::as_str),
        Some("work")
    );

    delete_profile::execute(
        delete_profile::DeleteProfile {
            profile_name: "work".into(),
        },
        &database.store,
    )
    .await
    .unwrap();
    let profiles = profiles(&database).await;
    assert_eq!(profiles.active_profile_name(), None);
    assert_eq!(
        profiles
            .profiles()
            .iter()
            .map(|profile| profile.name().as_str())
            .collect::<Vec<_>>(),
        ["first", "last"]
    );
    let positions: Vec<i64> = sqlx::query_scalar("SELECT position FROM profile ORDER BY position")
        .fetch_all(database.store.pool())
        .await
        .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn second_writer_waits_for_an_overlapping_write_transaction() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["one", "two"]).await;

    let blocking_writer = database
        .store
        .pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .unwrap();
    let delete = delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name: "work".into(),
            project_session_name: "one".into(),
        },
        &database.store,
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
    assert_eq!(project_session_names(&profiles, "work"), ["two"]);
}

#[tokio::test]
async fn get_keeps_active_profile_and_rows_in_one_snapshot_during_deletion() {
    let database = database().await;
    create(&database, "work").await;
    activate(&database, "work").await;

    let options = SqliteConnectOptions::new()
        .filename(mimux_infra::db::database_path_in(database.directory.path()))
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(mimux_infra::db::DATABASE_WAIT);
    let reader_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(mimux_infra::db::DATABASE_WAIT)
        .connect_with(options)
        .await
        .unwrap();
    let gate = Arc::new(ReadGate::new());
    {
        let mut connection = reader_pool.acquire().await.unwrap();
        let mut handle = tokio::time::timeout(Duration::from_secs(5), connection.lock_handle())
            .await
            .expect("locking the SQLite reader handle timed out")
            .unwrap();
        let gate_for_handler = Arc::clone(&gate);
        handle.set_progress_handler(10, move || gate_for_handler.wait_once());
    }
    let reader = SqliteStore::new(reader_pool);
    let read =
        tokio::spawn(
            async move { get_profiles::execute(get_profiles::GetProfiles, &reader).await },
        );

    if tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
        .await
        .is_err()
    {
        gate.release();
        let _ = tokio::time::timeout(Duration::from_secs(5), read).await;
        panic!("SQLite reader did not reach the interleaving gate");
    }
    let delete = tokio::time::timeout(
        Duration::from_secs(5),
        delete_profile::execute(
            delete_profile::DeleteProfile {
                profile_name: "work".into(),
            },
            &database.store,
        ),
    )
    .await;
    gate.release();
    let read = tokio::time::timeout(Duration::from_secs(5), read).await;

    delete.expect("overlapping delete timed out").unwrap();
    let profiles = read
        .expect("overlapping read timed out")
        .expect("overlapping read task panicked")
        .unwrap();
    assert_eq!(
        profiles
            .active_profile_name()
            .map(mimux_models::ProfileName::as_str),
        Some("work")
    );
    assert!(profiles.profile("work").is_some());
    assert!(
        get_profiles::execute(get_profiles::GetProfiles, &database.store)
            .await
            .unwrap()
            .profile("work")
            .is_none()
    );
}

#[tokio::test]
async fn rows_survive_reopening_the_same_database() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["one"]).await;
    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.store);

    let pool = mimux_infra::db::build_pool(&database_path).await.unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);
    let profiles = get_profiles::execute(get_profiles::GetProfiles, &reopened)
        .await
        .unwrap();
    assert_eq!(project_session_names(&profiles, "work"), ["one"]);
}

#[tokio::test]
async fn normalizes_projects_before_restart_move_and_compacting_delete() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(
        &database,
        "work",
        &["my project", "my_project", "other project"],
    )
    .await;

    let project_session_names_stored: Vec<String> =
        sqlx::query_scalar("SELECT project_session_name FROM profile_project ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(
        project_session_names_stored,
        ["my_project", "other_project"]
    );

    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.store);
    let pool = mimux_infra::db::build_pool(&database_path).await.unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);

    move_profile_project::execute(
        move_profile_project::MoveProfileProject {
            request: MoveProfileProjectRequest {
                profile_name: "work".into(),
                project_session_name: "other_project".into(),
                position: 1,
                direction: ProjectMoveDirection::Up,
                adjacent_project_session_name: "my_project".into(),
            },
        },
        &reopened,
    )
    .await
    .unwrap();
    let moved = get_profiles::execute(get_profiles::GetProfiles, &reopened)
        .await
        .unwrap();
    assert_eq!(
        project_session_names(&moved, "work"),
        ["other_project", "my_project"]
    );

    delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name: "work".into(),
            project_session_name: "my_project".into(),
        },
        &reopened,
    )
    .await
    .unwrap();
    let deleted = get_profiles::execute(get_profiles::GetProfiles, &reopened)
        .await
        .unwrap();
    assert_eq!(project_session_names(&deleted, "work"), ["other_project"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM profile_project ORDER BY position")
            .fetch_all(reopened.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0]);
}

#[tokio::test]
async fn rejects_invalid_rows_when_reconstructing_the_model() {
    let database = database().await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('', 0)")
        .execute(database.store.pool())
        .await
        .unwrap();

    let error = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap_err();
    assert!(matches!(error, get_profiles::Error::Unexpected(_)));
}
