#![cfg(test)]

use mimux_application::{
    profile_terminal_tabs::{
        adopt_local_machine_name, close_profile_terminal_tabs, get_profile_terminal_tabs,
        open_profile_terminal_tab, reorder_project_terminal_tabs,
    },
    profiles::{add_profile_projects, update_profile},
    projects::{pause_project, project_selection::ProjectSelection, update_project},
};
use mimux_models::{
    HostSession, MachineName, PROFILE_TERMINAL_TABS_MAX, ProfileId, ProjectId,
    ProjectMuxSessionName, ProjectUpdateWarning, RemoteHost, SessionName,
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
    let database = TestDatabase {
        pool,
        path,
        _directory: directory,
    };
    adopt(&database, tower()).await;
    database
}

/// The machine each test database belongs to.
fn tower() -> MachineName {
    MachineName::try_new("tower".to_owned()).unwrap()
}

fn session_name(value: &str) -> SessionName {
    SessionName::try_new(value.to_owned()).unwrap()
}

fn session(value: &str) -> HostSession {
    HostSession::local(session_name(value))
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
    open_after(database, profile_id, session(session_name), None).await
}

async fn open_after(
    database: &TestDatabase,
    profile_id: ProfileId,
    session: HostSession,
    insert_after: Option<HostSession>,
) -> mimux_models::ProfileTerminalTabs {
    let mut connection = database.connection().await;
    open_profile_terminal_tab::execute(
        open_profile_terminal_tab::OpenProfileTerminalTab {
            profile_id,
            session,
            insert_after,
        },
        &mut connection,
        &tower(),
        &[RemoteHost::try_new("notebook".to_owned()).unwrap()],
    )
    .await
    .unwrap()
}

async fn reorder(
    database: &TestDatabase,
    project_id: &str,
    sessions_observed: &[&str],
    sessions: &[&str],
) -> Result<(), reorder_project_terminal_tabs::ReorderProjectTerminalTabsError> {
    let local = |names: &[&str]| names.iter().map(|name| session(name)).collect();
    let mut connection = database.connection().await;
    reorder_project_terminal_tabs::execute(
        reorder_project_terminal_tabs::ReorderProjectTerminalTabs {
            project_id: ProjectId::try_new(project_id.to_owned()).unwrap(),
            reorder: reorder_project_terminal_tabs::ProjectTerminalTabsReorder::try_new(
                local(sessions_observed),
                local(sessions),
            )
            .unwrap(),
        },
        &mut connection,
        &tower(),
    )
    .await
}

async fn tab_sessions(database: &TestDatabase, profile_id: ProfileId) -> Vec<String> {
    let mut connection = database.connection().await;
    get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap()
    .sessions()
    .map(ToString::to_string)
    .collect()
}

/// Fills the profile's tab capacity with one project's canonical and indexed sessions.
async fn seed_full_profile(
    database: &TestDatabase,
    profile_id: ProfileId,
    position: i64,
) -> Vec<ProjectId> {
    seed_project(database, profile_id, "FUL", "full", position).await;
    open(database, profile_id, "full").await;
    for index in 1..PROFILE_TERMINAL_TABS_MAX {
        open(database, profile_id, &format!("full-{index}")).await;
    }
    vec![ProjectId::try_new("FUL".to_owned()).unwrap()]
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
        additional
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
        [&session_name("mimux"), &session_name("mimux-1")]
    );

    let mut connection = database.connection().await;
    let personal_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs {
            profile_id: personal,
        },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(
        personal_tabs
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
        additional
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>()
    );
    drop(connection);

    let personal_tabs = open(&database, personal, "mimux").await;
    assert_eq!(
        personal_tabs
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
        [&session_name("mimux"), &session_name("mimux-1")]
    );

    let mut connection = database.connection().await;
    let closed = close_profile_terminal_tabs::execute(
        close_profile_terminal_tabs::CloseProfileTerminalTabs {
            profile_id: personal,
            sessions: vec![session("mimux-1")],
        },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(
        closed.sessions().map(HostSession::name).collect::<Vec<_>>(),
        [&session_name("mimux")]
    );
    let work_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id: work },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(
        work_tabs
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
        closed.sessions().map(HostSession::name).collect::<Vec<_>>()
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
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(
        restored
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
        [&session_name("mimux")]
    );
}

#[tokio::test]
async fn a_project_s_tool_tab_is_saved_and_read_back_as_one_of_its_tabs() {
    let database = database().await;
    let work = seed_profile(&database, "work", 0).await;
    seed_project(&database, work, "MUX", "mimux", 0).await;

    open(&database, work, "mimux").await;
    let tabs = open(&database, work, "mimux-pwf").await;

    assert_eq!(
        tabs.sessions().map(HostSession::name).collect::<Vec<_>>(),
        [&session_name("mimux"), &session_name("mimux-pwf")]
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
            sessions: vec![session("mimux"), session("beta")],
        },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(closed.tabs(), []);
    let personal_tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs {
            profile_id: personal,
        },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(
        personal_tabs
            .sessions()
            .map(HostSession::name)
            .collect::<Vec<_>>(),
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
            session: session("mimux"),
            insert_after: None,
        },
        &mut connection,
        &tower(),
        &[],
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
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(tabs.tabs().len(), PROFILE_TERMINAL_TABS_MAX);
    assert!(!tabs.contains_session(&session("mimux")));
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
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(tabs.tabs(), []);
    drop(connection);

    open(&database, profile_id, "renamed").await;
    let mut connection = database.connection().await;
    pause_project::execute(
        pause_project::PauseProject {
            selection: ProjectSelection::Id(ProjectId::try_new("MUX".to_owned()).unwrap()),
        },
        &db,
    )
    .await
    .unwrap();
    let tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(tabs.tabs(), []);
}

#[tokio::test]
async fn tab_capacity_rejects_only_the_session_beyond_capacity() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_full_profile(&database, profile_id, 0).await;
    open(&database, profile_id, "full").await;

    let mut connection = database.connection().await;
    let error = open_profile_terminal_tab::execute(
        open_profile_terminal_tab::OpenProfileTerminalTab {
            profile_id,
            session: session(&format!("full-{PROFILE_TERMINAL_TABS_MAX}")),
            insert_after: None,
        },
        &mut connection,
        &tower(),
        &[],
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        open_profile_terminal_tab::OpenProfileTerminalTabError::Capacity(id)
            if id == profile_id
    ));
}

#[tokio::test]
async fn tabs_follow_project_order_then_open_order_and_canonical_names_win_collisions() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "WRK", "work", 0).await;
    seed_project(&database, profile_id, "ONE", "work-1", 1).await;
    for session in ["work-1-2", "work-10", "work-1", "work", "work-2"] {
        open(&database, profile_id, session).await;
    }
    let notebook = HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        session_name("work-3"),
    );
    open_after(&database, profile_id, notebook, None).await;
    open(&database, profile_id, "work-4").await;

    let mut connection = database.connection().await;
    let tabs = get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();

    assert_eq!(
        tabs.tabs()
            .iter()
            .map(|tab| (tab.project_id().as_ref(), tab.session().to_string()))
            .collect::<Vec<_>>(),
        [
            ("WRK", "work-10".to_owned()),
            ("WRK", "work".to_owned()),
            ("WRK", "work-2".to_owned()),
            ("WRK", tab_label("notebook", "work-3")),
            ("WRK", "work-4".to_owned()),
            ("ONE", "work-1-2".to_owned()),
            ("ONE", "work-1".to_owned()),
        ]
    );
}

fn tab_label(host: &str, session: &str) -> String {
    HostSession::remote(
        RemoteHost::try_new(host.to_owned()).unwrap(),
        session_name(session),
    )
    .to_string()
}

#[tokio::test]
async fn opening_after_an_anchor_inserts_beside_it_and_otherwise_appends() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "ALP", "alpha", 0).await;
    seed_project(&database, profile_id, "BET", "beta", 1).await;
    for name in ["alpha", "alpha-1", "alpha-2", "beta"] {
        open(&database, profile_id, name).await;
    }

    open_after(
        &database,
        profile_id,
        session("alpha-3"),
        Some(session("alpha")),
    )
    .await;
    assert_eq!(
        tab_sessions(&database, profile_id).await,
        ["alpha", "alpha-3", "alpha-1", "alpha-2", "beta"]
    );

    open_after(
        &database,
        profile_id,
        session("alpha-4"),
        Some(session("alpha-2")),
    )
    .await;
    open_after(
        &database,
        profile_id,
        session("alpha-5"),
        Some(session("beta")),
    )
    .await;
    open_after(
        &database,
        profile_id,
        session("alpha-6"),
        Some(session("alpha-9")),
    )
    .await;
    open_after(
        &database,
        profile_id,
        session("alpha-1"),
        Some(session("alpha-6")),
    )
    .await;
    assert_eq!(
        tab_sessions(&database, profile_id).await,
        [
            "alpha", "alpha-3", "alpha-1", "alpha-2", "alpha-4", "alpha-5", "alpha-6", "beta"
        ]
    );
}

#[tokio::test]
async fn reordering_a_projects_tabs_reorders_them_in_every_profile_unless_they_changed() {
    let database = database().await;
    let work = seed_profile(&database, "work", 0).await;
    let personal = seed_profile(&database, "personal", 1).await;
    seed_project(&database, work, "ALP", "alpha", 0).await;
    seed_project(&database, work, "BET", "beta", 1).await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) VALUES (?1, 'ALP', 0)",
    )
    .bind(personal.as_ref())
    .execute(&database.pool)
    .await
    .unwrap();
    for name in ["alpha", "alpha-1", "alpha-2", "beta"] {
        open(&database, work, name).await;
    }

    reorder(
        &database,
        "ALP",
        &["alpha", "alpha-1", "alpha-2"],
        &["alpha-2", "alpha", "alpha-1"],
    )
    .await
    .unwrap();
    assert_eq!(
        tab_sessions(&database, work).await,
        ["alpha-2", "alpha", "alpha-1", "beta"]
    );
    assert_eq!(
        tab_sessions(&database, personal).await,
        ["alpha-2", "alpha", "alpha-1"]
    );

    reorder(
        &database,
        "ALP",
        &["alpha", "alpha-1", "alpha-2"],
        &["alpha-2", "alpha", "alpha-1"],
    )
    .await
    .unwrap();
    let stale = reorder(
        &database,
        "ALP",
        &["alpha", "alpha-1", "alpha-2"],
        &["alpha-1", "alpha", "alpha-2"],
    )
    .await;
    assert!(matches!(
        stale,
        Err(reorder_project_terminal_tabs::ReorderProjectTerminalTabsError::Conflict)
    ));
    open(&database, work, "alpha-3").await;
    let missing_tab = reorder(
        &database,
        "ALP",
        &["alpha-2", "alpha", "alpha-1"],
        &["alpha", "alpha-1", "alpha-2"],
    )
    .await;
    assert!(matches!(
        missing_tab,
        Err(reorder_project_terminal_tabs::ReorderProjectTerminalTabsError::Conflict)
    ));
    assert_eq!(
        tab_sessions(&database, personal).await,
        ["alpha-2", "alpha", "alpha-1", "alpha-3"]
    );
    let unknown = reorder(&database, "GHO", &[], &[]).await;
    assert!(matches!(
        unknown,
        Err(reorder_project_terminal_tabs::ReorderProjectTerminalTabsError::ProjectNotFound(id))
            if id.as_ref() == "GHO"
    ));
}

async fn stored_tabs(database: &TestDatabase) -> Vec<(Option<String>, String)> {
    sqlx::query_as(
        "SELECT host, session_name FROM project_terminal_tab ORDER BY project_id, position",
    )
    .fetch_all(&database.pool)
    .await
    .unwrap()
}

async fn adopt(
    database: &TestDatabase,
    name: MachineName,
) -> adopt_local_machine_name::AdoptedLocalMachineName {
    let mut connection = database.connection().await;
    adopt_local_machine_name::execute(
        adopt_local_machine_name::AdoptLocalMachineName { name },
        &mut connection,
    )
    .await
    .unwrap()
}

fn stored(host: Option<&str>, session: &str) -> (Option<String>, String) {
    (host.map(ToOwned::to_owned), session.to_owned())
}

#[tokio::test]
async fn saved_tabs_store_their_machine_by_name_and_read_back_this_machines_without_one() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "WRK", "work", 0).await;
    open(&database, profile_id, "work").await;
    let notebook = HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        session_name("work-1"),
    );
    open_after(&database, profile_id, notebook.clone(), None).await;

    assert_eq!(
        stored_tabs(&database).await,
        [
            stored(Some("tower"), "work"),
            stored(Some("notebook"), "work-1")
        ]
    );
    assert_eq!(
        tab_sessions(&database, profile_id).await,
        ["work", "notebook: work-1"]
    );

    let mut connection = database.connection().await;
    let tabs = close_profile_terminal_tabs::execute(
        close_profile_terminal_tabs::CloseProfileTerminalTabs {
            profile_id,
            sessions: vec![session("work")],
        },
        &mut connection,
        &tower(),
    )
    .await
    .unwrap();
    assert_eq!(tabs.sessions().cloned().collect::<Vec<_>>(), [notebook]);
}

#[tokio::test]
async fn adopting_this_machines_name_names_its_older_tabs_and_keeps_what_they_read_as() {
    let database = database().await;
    let profile_id = seed_profile(&database, "work", 0).await;
    seed_project(&database, profile_id, "WRK", "work", 0).await;
    sqlx::query("DELETE FROM local_machine")
        .execute(&database.pool)
        .await
        .unwrap();
    // A Mimux before machine names saved this machine's tabs with no host.
    sqlx::query(
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) VALUES \
         ('WRK', NULL, 'work', 0), ('WRK', 'notebook', 'work-1', 1), ('WRK', NULL, 'work-2', 2)",
    )
    .execute(&database.pool)
    .await
    .unwrap();
    let tabs_before = tab_sessions(&database, profile_id).await;
    assert_eq!(tabs_before, ["work", "notebook: work-1", "work-2"]);

    let adopted = adopt(&database, tower()).await;

    assert_eq!(
        adopted,
        adopt_local_machine_name::AdoptedLocalMachineName {
            name_previous: None,
            terminal_tabs_named: 2,
        }
    );
    let named = [
        stored(Some("tower"), "work"),
        stored(Some("notebook"), "work-1"),
        stored(Some("tower"), "work-2"),
    ];
    assert_eq!(stored_tabs(&database).await, named);
    assert_eq!(tab_sessions(&database, profile_id).await, tabs_before);

    // A session has one tab, so a tab with no host for a session this machine's name already
    // holds goes.
    sqlx::query(
        "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
         VALUES ('WRK', NULL, 'work-2', 3)",
    )
    .execute(&database.pool)
    .await
    .unwrap();
    assert_eq!(
        adopt(&database, tower()).await,
        adopt_local_machine_name::AdoptedLocalMachineName {
            name_previous: None,
            terminal_tabs_named: 0,
        }
    );
    assert_eq!(stored_tabs(&database).await, named);

    let renamed = adopt(&database, MachineName::try_new("desk".to_owned()).unwrap()).await;
    assert_eq!(renamed.name_previous, Some(tower()));
    assert_eq!(
        stored_tabs(&database).await[0],
        stored(Some("tower"), "work"),
        "a renamed machine leaves its tabs where they were"
    );
}
