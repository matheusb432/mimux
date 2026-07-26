use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use application::{
    ports::AppDbStore,
    tab_profiles::{
        add_profile_tabs, create_tab_profile, delete_tab_profile, delete_tab_profile_tab,
        get_tab_profiles, move_tab_profile_tab, set_active_tab_profile,
        set_tab_profile_file_access,
    },
};
use infra::SqliteStore;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use wire::{
    AddProfileTabsRequest, CreateTabProfileRequest, MoveTabProfileTabRequest,
    SetActiveTabProfileRequest, SetTabProfileFileAccessRequest, TabMoveDirection,
};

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
    let pool = infra::db::build_pool(&infra::db::database_path_in(directory.path()))
        .await
        .unwrap();
    infra::db::migrate_database(&pool).await.unwrap();
    TestDatabase {
        store: SqliteStore::new(pool),
        directory,
    }
}

async fn create(database: &TestDatabase, name: &str) {
    create_tab_profile::execute(
        create_tab_profile::CreateTabProfile {
            request: CreateTabProfileRequest { name: name.into() },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn add_tabs(database: &TestDatabase, profile: &str, tabs: &[&str]) {
    add_profile_tabs::execute(
        add_profile_tabs::AddProfileTabs {
            profile: profile.into(),
            request: AddProfileTabsRequest {
                tabs: tabs.iter().map(ToString::to_string).collect(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn activate(database: &TestDatabase, profile: &str) {
    set_active_tab_profile::execute(
        set_active_tab_profile::SetActiveTabProfile {
            request: SetActiveTabProfileRequest {
                profile: profile.into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
}

async fn set_file_access(
    database: &TestDatabase,
    profile: &str,
    all_files_enabled: bool,
) -> models::TabProfiles {
    set_tab_profile_file_access::execute(
        set_tab_profile_file_access::SetTabProfileFileAccess {
            profile: profile.into(),
            request: SetTabProfileFileAccessRequest { all_files_enabled },
        },
        &database.store,
    )
    .await
    .unwrap()
}

fn tab_names<'profiles>(
    profiles: &'profiles models::TabProfiles,
    profile: &str,
) -> Vec<&'profiles str> {
    profiles
        .profile(profile)
        .unwrap()
        .tabs()
        .iter()
        .map(AsRef::as_ref)
        .collect()
}

#[tokio::test]
async fn creates_an_ordered_configuration_and_trims_profile_names() {
    let database = database().await;

    let empty = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(empty, models::TabProfiles::default());

    create(&database, "  work  ").await;
    create(&database, "personal").await;

    let profiles = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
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
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM tab_profile ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn creates_reject_duplicate_normalized_names_without_writing() {
    let database = database().await;
    create(&database, "work").await;

    let error = create_tab_profile::execute(
        create_tab_profile::CreateTabProfile {
            request: CreateTabProfileRequest {
                name: " work ".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        create_tab_profile::Error::AlreadyExists { name } if name == "work"
    ));
    assert_eq!(
        get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
            .await
            .unwrap()
            .profiles()
            .len(),
        1
    );
}

#[tokio::test]
async fn appends_tabs_in_order_and_skips_duplicates() {
    let database = database().await;
    create(&database, "work").await;
    add_tabs(&database, "work", &["one", "two"]).await;
    add_tabs(&database, "work", &["two", "three"]).await;

    let profiles = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(tab_names(&profiles, "work"), ["one", "two", "three"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM tab_profile_tab ORDER BY position")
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
        let profiles = set_file_access(&database, "work", true).await;
        assert!(profiles.profile("work").unwrap().all_files_enabled());
        assert!(!profiles.profile("personal").unwrap().all_files_enabled());
    }
}

#[tokio::test]
async fn move_is_optimistic_idempotent_and_rolls_back_conflicts() {
    let database = database().await;
    create(&database, "work").await;
    add_tabs(&database, "work", &["one", "two", "three"]).await;
    let request = MoveTabProfileTabRequest {
        profile: "work".into(),
        tab: "two".into(),
        position: 1,
        direction: TabMoveDirection::Up,
        adjacent_tab: "one".into(),
    };

    let first = move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab {
            request: request.clone(),
        },
        &database.store,
    )
    .await
    .unwrap();
    let retry = move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab { request },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(first, retry);
    assert_eq!(tab_names(&retry, "work"), ["two", "one", "three"]);

    let moved_down = move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab {
            request: MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "one".into(),
                position: 1,
                direction: TabMoveDirection::Down,
                adjacent_tab: "three".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(tab_names(&moved_down, "work"), ["two", "three", "one"]);

    let before = moved_down.clone();
    let conflict = move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab {
            request: MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "one".into(),
                position: 0,
                direction: TabMoveDirection::Up,
                adjacent_tab: "two".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(conflict, move_tab_profile_tab::Error::Conflict));
    assert_eq!(
        get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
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

    let error = set_active_tab_profile::execute(
        set_active_tab_profile::SetActiveTabProfile {
            request: SetActiveTabProfileRequest {
                profile: "ghost".into(),
            },
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        error,
        set_active_tab_profile::Error::ProfileNotFound { name } if name == "ghost"
    ));
    let selected = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(
        selected.active().map(models::TabProfileName::as_str),
        Some("work")
    );

    let profiles = delete_tab_profile::execute(
        delete_tab_profile::DeleteTabProfile {
            profile: "work".into(),
        },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(profiles.active(), None);
    assert_eq!(
        profiles
            .profiles()
            .iter()
            .map(|profile| profile.name().as_str())
            .collect::<Vec<_>>(),
        ["first", "last"]
    );
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM tab_profile ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0, 1]);
}

#[tokio::test]
async fn second_writer_waits_for_an_overlapping_write_transaction() {
    let database = database().await;
    create(&database, "work").await;
    add_tabs(&database, "work", &["one", "two"]).await;

    let blocking_writer = database
        .store
        .pool()
        .begin_with("BEGIN IMMEDIATE")
        .await
        .unwrap();
    let delete = delete_tab_profile_tab::execute(
        delete_tab_profile_tab::DeleteTabProfileTab {
            profile: "work".into(),
            tab: "one".into(),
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

    let profiles = tokio::time::timeout(Duration::from_secs(5), delete)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tab_names(&profiles, "work"), ["two"]);
}

#[tokio::test]
async fn get_keeps_active_profile_and_rows_in_one_snapshot_during_deletion() {
    let database = database().await;
    create(&database, "work").await;
    activate(&database, "work").await;

    let options = SqliteConnectOptions::new()
        .filename(infra::db::database_path_in(database.directory.path()))
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(infra::db::DATABASE_WAIT);
    let reader_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(infra::db::DATABASE_WAIT)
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
        get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &reader).await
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
        delete_tab_profile::execute(
            delete_tab_profile::DeleteTabProfile {
                profile: "work".into(),
            },
            &database.store,
        ),
    )
    .await;
    gate.release();
    let read = tokio::time::timeout(Duration::from_secs(5), read).await;

    let deleted = delete.expect("overlapping delete timed out").unwrap();
    assert!(deleted.profile("work").is_none());
    let profiles = read
        .expect("overlapping read timed out")
        .expect("overlapping read task panicked")
        .unwrap();
    assert_eq!(
        profiles.active().map(models::TabProfileName::as_str),
        Some("work")
    );
    assert!(profiles.profile("work").is_some());
}

#[tokio::test]
async fn rows_survive_reopening_the_same_database() {
    let database = database().await;
    create(&database, "work").await;
    add_tabs(&database, "work", &["one"]).await;
    let database_path = infra::db::database_path_in(database.directory.path());
    drop(database.store);

    let pool = infra::db::build_pool(&database_path).await.unwrap();
    infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);
    let profiles = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &reopened)
        .await
        .unwrap();
    assert_eq!(tab_names(&profiles, "work"), ["one"]);
}

#[tokio::test]
async fn normalizes_tabs_before_restart_move_and_compacting_delete() {
    let database = database().await;
    create(&database, "work").await;
    add_tabs(&database, "work", &["my tab", "my_tab", "other tab"]).await;

    let stored_tabs: Vec<String> =
        sqlx::query_scalar("SELECT session_name FROM tab_profile_tab ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(stored_tabs, ["my_tab", "other_tab"]);

    let database_path = infra::db::database_path_in(database.directory.path());
    drop(database.store);
    let pool = infra::db::build_pool(&database_path).await.unwrap();
    infra::db::migrate_database(&pool).await.unwrap();
    let reopened = SqliteStore::new(pool);

    let moved = move_tab_profile_tab::execute(
        move_tab_profile_tab::MoveTabProfileTab {
            request: MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "other_tab".into(),
                position: 1,
                direction: TabMoveDirection::Up,
                adjacent_tab: "my_tab".into(),
            },
        },
        &reopened,
    )
    .await
    .unwrap();
    assert_eq!(tab_names(&moved, "work"), ["other_tab", "my_tab"]);

    let deleted = delete_tab_profile_tab::execute(
        delete_tab_profile_tab::DeleteTabProfileTab {
            profile: "work".into(),
            tab: "my_tab".into(),
        },
        &reopened,
    )
    .await
    .unwrap();
    assert_eq!(tab_names(&deleted, "work"), ["other_tab"]);
    let positions: Vec<i64> =
        sqlx::query_scalar("SELECT position FROM tab_profile_tab ORDER BY position")
            .fetch_all(reopened.pool())
            .await
            .unwrap();
    assert_eq!(positions, [0]);
}

#[tokio::test]
async fn rejects_invalid_rows_when_reconstructing_the_model() {
    let database = database().await;
    sqlx::query("INSERT INTO tab_profile (name, position) VALUES ('', 0)")
        .execute(database.store.pool())
        .await
        .unwrap();

    let error = get_tab_profiles::execute(get_tab_profiles::GetTabProfiles, &database.store)
        .await
        .unwrap_err();
    assert!(matches!(error, get_tab_profiles::Error::Unexpected(_)));
}
