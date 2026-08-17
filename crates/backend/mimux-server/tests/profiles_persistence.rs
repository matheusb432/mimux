#![cfg(test)]

use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use mimux_application::{
    ports::{AppDbStore, ProjectClient, ProjectClientError},
    profiles::{
        add_profile_projects, create_profile, delete_profile, delete_profile_project, get_profiles,
        move_profile_project, set_active_profile, set_profile_file_filter,
        set_profile_project_appearance,
    },
};
use mimux_infra::SqliteStore;
use mimux_models::{
    ProfileFileFilter, ProfileName, ProjectColor, ProjectIcon, ProjectId, ProjectMoveDirection,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

#[derive(Clone)]
struct ProjectClientStub {
    projects: Vec<mimux_models::Project>,
    unavailable: bool,
}

impl ProjectClient for ProjectClientStub {
    async fn list_projects(&self) -> Result<Vec<mimux_models::Project>, ProjectClientError> {
        if self.unavailable {
            return Err(ProjectClientError::unavailable(
                "Loom unavailable",
                std::io::Error::other("fixture Loom failure"),
            ));
        }
        Ok(self.projects.clone())
    }
}

fn profile_name(value: &str) -> ProfileName {
    ProfileName::try_new(value).unwrap()
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}

fn project_icon(value: &str) -> ProjectIcon {
    ProjectIcon::try_new(value).unwrap()
}

fn project_color(value: &str) -> ProjectColor {
    ProjectColor::try_new(value).unwrap()
}

fn move_project(
    profile_name: &str,
    project_id: &str,
    position: u32,
    direction: ProjectMoveDirection,
    adjacent_project_id: &str,
) -> move_profile_project::MoveProfileProject {
    move_profile_project::MoveProfileProject {
        profile_name: self::profile_name(profile_name),
        project_id: self::project_id(project_id),
        position,
        direction,
        adjacent_project_id: self::project_id(adjacent_project_id),
    }
}

fn project(id: &str, color: &str) -> mimux_models::Project {
    let id = mimux_models::ProjectId::try_new(id).unwrap();
    mimux_models::Project::new(
        id.clone(),
        mimux_models::ProjectName::try_new(id.as_ref().to_ascii_lowercase()).unwrap(),
        mimux_models::ProjectMuxSessionName::try_new(id.as_ref().to_ascii_lowercase()).unwrap(),
        mimux_models::ProjectPath::try_new(format!("/tmp/{}", id.as_ref().to_ascii_lowercase()))
            .unwrap(),
        mimux_models::ProjectColor::try_new(color).unwrap(),
    )
}

fn appearance_color(profile: &mimux_models::Profile, id: &str) -> mimux_models::ProjectColor {
    profile
        .project_appearance(&mimux_models::ProjectId::try_new(id).unwrap())
        .unwrap()
        .color()
}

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
            profile_name: self::profile_name(profile_name),
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn add_projects(database: &TestDatabase, profile_name: &str, project_ids: &[&str]) {
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_name: self::profile_name(profile_name),
            project_ids: project_ids.iter().map(|value| project_id(value)).collect(),
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn activate(database: &TestDatabase, profile_name: &str) {
    set_active_profile::execute(
        set_active_profile::SetActiveProfile {
            profile_name: self::profile_name(profile_name),
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn set_file_filter(
    database: &TestDatabase,
    profile_name: &str,
    file_filter: ProfileFileFilter,
) {
    set_profile_file_filter::execute(
        set_profile_file_filter::SetProfileFileFilter {
            profile_name: self::profile_name(profile_name),
            file_filter,
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn set_project_color_override(
    database: &TestDatabase,
    profile_name: &str,
    project_id: &str,
    color_override: Option<&str>,
) {
    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: self::profile_name(profile_name),
            project_id: self::project_id(project_id),
            icon: project_icon("folder-git-2"),
            color_override: color_override.map(project_color),
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn profiles(database: &TestDatabase) -> mimux_models::Profiles {
    get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap()
}

fn project_ids<'profiles>(
    profiles: &'profiles mimux_models::Profiles,
    profile_name: &str,
) -> Vec<&'profiles str> {
    profiles
        .profile(&self::profile_name(profile_name))
        .unwrap()
        .projects()
        .iter()
        .map(|project| project.id().as_ref())
        .collect()
}

#[tokio::test]
async fn creates_ordered_profiles_and_trims_profile_names() {
    let database = database().await;

    let empty = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap();
    assert_eq!(empty, mimux_models::Profiles::default());

    create(&database, "  work  ").await;
    create(&database, "personal").await;

    let profiles = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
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
            profile_name: profile_name(" work "),
        },
        &database.store,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        create_profile::CreateProfileError::AlreadyExists(name) if name.as_str() == "work"
    ));
    assert_eq!(
        get_profiles::execute(
            get_profiles::GetProfiles,
            &database.store,
            &mimux_infra::hermetic::NullProjectClient
        )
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
    add_projects(&database, "work", &["ONE", "TWO"]).await;
    add_projects(&database, "work", &["TWO", "TRI"]).await;

    let profiles = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap();
    assert_eq!(project_ids(&profiles, "work"), ["ONE", "TWO", "TRI"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM profile_project ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0, 1, 2]);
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
            profiles
                .profile(&profile_name("work"))
                .unwrap()
                .file_filter(),
            ProfileFileFilter::AllFiles,
        );
        assert_eq!(
            profiles
                .profile(&profile_name("personal"))
                .unwrap()
                .file_filter(),
            ProfileFileFilter::ProfileProjects,
        );
    }
}

#[tokio::test]
async fn project_appearance_is_scoped_to_one_profile_project_and_persists() {
    let database = database().await;
    create(&database, "work").await;
    create(&database, "personal").await;
    add_projects(&database, "work", &["SHR"]).await;
    add_projects(&database, "personal", &["SHR"]).await;

    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: profile_name("work"),
            project_id: project_id("SHR"),
            icon: project_icon("database"),
            color_override: Some(project_color("#39a89f")),
        },
        &database.store,
    )
    .await
    .unwrap();
    let updated = profiles(&database).await;
    let work = updated.profile(&profile_name("work")).unwrap();
    let personal = updated.profile(&profile_name("personal")).unwrap();
    let expected_work_appearance = mimux_models::ProjectAppearance::with_color_override(
        mimux_models::ProjectIcon::try_new("database").unwrap(),
        mimux_models::ProjectColor::try_new("#39a89f").unwrap(),
    );
    assert_eq!(
        work.project_appearance(work.projects()[0].id()),
        Some(&expected_work_appearance)
    );
    let expected_personal_appearance = mimux_models::ProjectAppearance::default();
    assert_eq!(
        personal.project_appearance(personal.projects()[0].id()),
        Some(&expected_personal_appearance)
    );
}

#[tokio::test]
async fn effective_colors_use_override_then_project_color_then_mimux_default() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["LOM", "SMP", "MUX"]).await;
    let project_source = ProjectClientStub {
        projects: vec![project("LOM", "#112233"), project("SMP", "#445566")],
        unavailable: false,
    };

    let sourced =
        get_profiles::execute(get_profiles::GetProfiles, &database.store, &project_source)
            .await
            .unwrap();
    let profile = sourced.profile(&profile_name("work")).unwrap();
    assert_eq!(appearance_color(profile, "LOM").to_string(), "#112233");
    assert_eq!(appearance_color(profile, "SMP").to_string(), "#445566");
    assert_eq!(
        appearance_color(profile, "MUX"),
        mimux_models::ProjectColor::default()
    );

    set_project_color_override(&database, "work", "LOM", Some("#abcdef")).await;
    let stored_override: Option<String> =
        sqlx::query_scalar("SELECT appearance_color FROM profile_project WHERE project_id = 'LOM'")
            .fetch_one(database.store.pool())
            .await
            .unwrap();
    assert_eq!(stored_override.as_deref(), Some("#abcdef"));

    let overridden =
        get_profiles::execute(get_profiles::GetProfiles, &database.store, &project_source)
            .await
            .unwrap();
    let profile = overridden.profile(&profile_name("work")).unwrap();
    assert_eq!(appearance_color(profile, "LOM").to_string(), "#abcdef");
    assert_eq!(
        profile
            .project_appearance(&mimux_models::ProjectId::try_new("LOM").unwrap())
            .unwrap()
            .color_override()
            .unwrap()
            .to_string(),
        "#abcdef"
    );

    set_project_color_override(&database, "work", "LOM", None).await;
    let stored_override: Option<String> =
        sqlx::query_scalar("SELECT appearance_color FROM profile_project WHERE project_id = 'LOM'")
            .fetch_one(database.store.pool())
            .await
            .unwrap();
    assert_eq!(stored_override, None);

    let inherited =
        get_profiles::execute(get_profiles::GetProfiles, &database.store, &project_source)
            .await
            .unwrap();
    let profile = inherited.profile(&profile_name("work")).unwrap();
    assert_eq!(appearance_color(profile, "LOM").to_string(), "#112233");
    assert_eq!(
        profile
            .project_appearance(&mimux_models::ProjectId::try_new("LOM").unwrap())
            .unwrap()
            .color_override(),
        None
    );

    let unavailable_source = ProjectClientStub {
        projects: Vec::new(),
        unavailable: true,
    };
    let fallback = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &unavailable_source,
    )
    .await
    .unwrap();
    let profile = fallback.profile(&profile_name("work")).unwrap();
    assert_eq!(
        appearance_color(profile, "LOM"),
        mimux_models::ProjectColor::default()
    );
    assert_eq!(
        appearance_color(profile, "SMP"),
        mimux_models::ProjectColor::default()
    );
    assert_eq!(
        appearance_color(profile, "MUX"),
        mimux_models::ProjectColor::default()
    );
}

#[tokio::test]
async fn project_appearance_accepts_typed_values_and_reports_missing_projects() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE"]).await;

    set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: profile_name("work"),
            project_id: project_id("ONE"),
            icon: project_icon("gamepad-2"),
            color_override: Some(project_color("#39a89f")),
        },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(
        profiles(&database)
            .await
            .profile(&profile_name("work"))
            .unwrap()
            .project_appearance(&mimux_models::ProjectId::try_new("ONE").unwrap())
            .unwrap()
            .icon()
            .as_str(),
        "gamepad-2"
    );

    let missing = set_profile_project_appearance::execute(
        set_profile_project_appearance::SetProfileProjectAppearance {
            profile_name: profile_name("work"),
            project_id: project_id("GHO"),
            icon: project_icon("database"),
            color_override: Some(project_color("#39a89f")),
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        missing,
        set_profile_project_appearance::SetProfileProjectAppearanceError::ProjectNotFound {
            profile_name,
            project_id,
        } if profile_name.as_str() == "work" && project_id.as_ref() == "GHO"
    ));
}

#[tokio::test]
async fn move_is_optimistic_idempotent_and_rolls_back_conflicts() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE", "TWO", "TRI"]).await;
    move_profile_project::execute(
        move_project("work", "TWO", 1, ProjectMoveDirection::Up, "ONE"),
        &database.store,
    )
    .await
    .unwrap();
    move_profile_project::execute(
        move_project("work", "TWO", 1, ProjectMoveDirection::Up, "ONE"),
        &database.store,
    )
    .await
    .unwrap();
    let retry = profiles(&database).await;
    assert_eq!(project_ids(&retry, "work"), ["TWO", "ONE", "TRI"]);

    move_profile_project::execute(
        move_project("work", "ONE", 1, ProjectMoveDirection::Down, "TRI"),
        &database.store,
    )
    .await
    .unwrap();
    let moved_down = profiles(&database).await;
    assert_eq!(project_ids(&moved_down, "work"), ["TWO", "TRI", "ONE"]);

    let before = moved_down.clone();
    let conflict = move_profile_project::execute(
        move_project("work", "ONE", 0, ProjectMoveDirection::Up, "TWO"),
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        move_profile_project::MoveProfileProjectError::Conflict
    ));
    assert_eq!(
        get_profiles::execute(
            get_profiles::GetProfiles,
            &database.store,
            &mimux_infra::hermetic::NullProjectClient
        )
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
            profile_name: profile_name("GHO"),
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        set_active_profile::SetActiveProfileError::ProfileNotFound(profile)
            if profile.as_str() == "GHO"
    ));
    let profiles_selected = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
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
            profile_name: profile_name("work"),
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
    add_projects(&database, "work", &["ONE", "TWO"]).await;

    let blocking_writer = database
        .store
        .pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .unwrap();
    let delete = delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name: profile_name("work"),
            project_id: project_id("ONE"),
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
    assert_eq!(project_ids(&profiles, "work"), ["TWO"]);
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
    let read = tokio::spawn(async move {
        get_profiles::execute(
            get_profiles::GetProfiles,
            &reader,
            &mimux_infra::hermetic::NullProjectClient,
        )
        .await
    });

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
                profile_name: profile_name("work"),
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
    assert!(profiles.profile(&profile_name("work")).is_some());
    assert!(
        get_profiles::execute(
            get_profiles::GetProfiles,
            &database.store,
            &mimux_infra::hermetic::NullProjectClient
        )
        .await
        .unwrap()
        .profile(&profile_name("work"))
        .is_none()
    );
}

#[tokio::test]
async fn rows_survive_reopening_the_same_database() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &["ONE"]).await;
    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.store);

    let pool = mimux_infra::db::build_pool(&database_path).await.unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);
    let profiles = get_profiles::execute(
        get_profiles::GetProfiles,
        &reopened,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap();
    assert_eq!(project_ids(&profiles, "work"), ["ONE"]);
}

#[tokio::test]
async fn normalizes_project_ids_before_restart_move_and_compacting_delete() {
    let database = database().await;
    create(&database, "work").await;
    add_projects(&database, "work", &[" mux ", "MUX", "loom"]).await;

    let project_ids_stored: Vec<String> =
        sqlx::query_scalar("SELECT project_id FROM profile_project ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(project_ids_stored, ["MUX", "LOOM"]);

    let database_path = mimux_infra::db::database_path_in(database.directory.path());
    drop(database.store);
    let pool = mimux_infra::db::build_pool(&database_path).await.unwrap();
    mimux_infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);

    move_profile_project::execute(
        move_project("work", "LOOM", 1, ProjectMoveDirection::Up, "MUX"),
        &reopened,
    )
    .await
    .unwrap();
    let moved = get_profiles::execute(
        get_profiles::GetProfiles,
        &reopened,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap();
    assert_eq!(project_ids(&moved, "work"), ["LOOM", "MUX"]);

    delete_profile_project::execute(
        delete_profile_project::DeleteProfileProject {
            profile_name: profile_name("work"),
            project_id: project_id("MUX"),
        },
        &reopened,
    )
    .await
    .unwrap();
    let deleted = get_profiles::execute(
        get_profiles::GetProfiles,
        &reopened,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap();
    assert_eq!(project_ids(&deleted, "work"), ["LOOM"]);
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

    let error = get_profiles::execute(
        get_profiles::GetProfiles,
        &database.store,
        &mimux_infra::hermetic::NullProjectClient,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        get_profiles::GetProfilesError::Unexpected(_)
    ));
}
