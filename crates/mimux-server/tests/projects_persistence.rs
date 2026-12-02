#![cfg(test)]

use mimux_application::{
    profiles::{add_profile_projects, create_profile, list_profiles, update_profile},
    projects::{
        create_project, delete_project, get_project, list_projects, pause_project,
        project_selection::{ProjectOutcome, ProjectSelection, ProjectStateOutcome},
        resume_project, set_project_appearance, set_project_management, update_project,
    },
    push_notifications::list_push_targets,
};
use mimux_models::{
    NewProject, PatchField, ProfileName, Project, ProjectAffiliation, ProjectChanges, ProjectColor,
    ProjectFileIgnoreMode, ProjectGroups, ProjectIcon, ProjectId, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectPauseSelector, ProjectPushNotifications, ProjectStatus,
    ProjectUpdateWarnings, SessionName, SetField, ViewableFileExtensions,
};

struct TestDatabase {
    pool: sqlx::SqlitePool,
    db: mimux_infra::app_db::SqliteAppDb,
    _directory: tempfile::TempDir,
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
    TestDatabase {
        db: mimux_infra::app_db::SqliteAppDb::new(pool.clone()),
        pool,
        _directory: directory,
    }
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value.to_owned()).unwrap()
}

async fn create_project(db: &mimux_infra::app_db::SqliteAppDb, id: &str, color: Option<&str>) {
    let id = project_id(id);
    let normalized = id.as_ref().to_ascii_lowercase();
    create_project::execute(
        create_project::CreateProject {
            profile_id: None,
            project: NewProject {
                color: color.map(|color| ProjectColor::try_new(color).unwrap()),
                ..NewProject::new(
                    id,
                    ProjectName::try_new(normalized.clone()).unwrap(),
                    ProjectPath::try_new(format!("/projects/{normalized}").into()).unwrap(),
                    ProjectMuxSessionName::try_new(normalized).unwrap(),
                )
            },
        },
        db,
    )
    .await
    .unwrap();
}

fn assert_default_project_settings(project: &mimux_models::Project) {
    assert_eq!(
        project.appearance().terminal_tab_title().as_str(),
        "icon_session_name"
    );
    assert_eq!(project.configured_color(), None);
    assert_eq!(project.color(), ProjectColor::default());
    assert_eq!(
        project.viewable_extensions(),
        &ViewableFileExtensions::default()
    );
    assert_eq!(project.file_ignore_mode(), ProjectFileIgnoreMode::GitIgnore);
    assert_eq!(
        project.push_notifications(),
        ProjectPushNotifications::FollowsDevice
    );
}

#[tokio::test]
async fn catalog_caches_empty_and_loaded_snapshots_but_retries_failed_loads() {
    let database = database().await;
    let mut connection = database.pool.acquire().await.unwrap();
    let empty = list_projects::execute(list_projects::ListProjects, &database.db)
        .await
        .unwrap();
    assert!(empty.is_empty());
    sqlx::query("ALTER TABLE project RENAME TO unavailable_project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert!(
        list_projects::execute(list_projects::ListProjects, &database.db)
            .await
            .unwrap()
            .is_empty()
    );
    sqlx::query("ALTER TABLE unavailable_project RENAME TO project")
        .execute(&mut *connection)
        .await
        .unwrap();
    create_project(&database.db, "MUX", None).await;
    let loaded = list_projects::execute(list_projects::ListProjects, &database.db)
        .await
        .unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id(), &project_id("MUX"));
    sqlx::query("ALTER TABLE project RENAME TO unavailable_project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert_eq!(
        list_projects::execute(list_projects::ListProjects, &database.db)
            .await
            .unwrap(),
        loaded
    );
    let restarted = mimux_infra::app_db::SqliteAppDb::new(database.pool.clone());
    assert!(
        list_projects::execute(list_projects::ListProjects, &restarted)
            .await
            .is_err()
    );
    sqlx::query("ALTER TABLE unavailable_project RENAME TO project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert_eq!(
        list_projects::execute(list_projects::ListProjects, &restarted)
            .await
            .unwrap(),
        loaded
    );
}

#[tokio::test]
async fn catalog_waits_for_writes_and_never_publishes_rolled_back_changes() {
    use std::time::Duration;

    use mimux_application::{
        ports::app_db::{AppDb, AppDbTransaction},
        projects::project_store::ProjectWriteStore,
    };
    let database = database().await;
    create_project(&database.db, "MUX", None).await;
    list_projects::execute(list_projects::ListProjects, &database.db)
        .await
        .unwrap();
    let mut tx = database.db.begin_write().await.unwrap();
    database
        .db
        .projects()
        .set_status(&project_id("MUX"), ProjectStatus::PAUSED, &mut tx)
        .await
        .unwrap();
    assert_eq!(
        database
            .db
            .projects()
            .status(&project_id("MUX"), &mut tx)
            .await
            .unwrap(),
        Some(ProjectStatus::PAUSED)
    );
    let loading = list_projects::execute(list_projects::ListProjects, &database.db);
    tokio::pin!(loading);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut loading)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    let loaded = tokio::time::timeout(Duration::from_secs(6), loading)
        .await
        .unwrap()
        .unwrap();
    assert!(loaded[0].is_active());
    let mut tx = database.db.begin_write().await.unwrap();
    database
        .db
        .projects()
        .set_status(&project_id("MUX"), ProjectStatus::PAUSED, &mut tx)
        .await
        .unwrap();
    drop(tx);
    assert!(
        list_projects::execute(list_projects::ListProjects, &database.db)
            .await
            .unwrap()[0]
            .is_active()
    );
    database.db.shutdown().await.unwrap();
}

fn assert_updated_project_settings(project: &mimux_models::Project) {
    assert_eq!(project.display_name().as_ref(), "loom tools");
    assert_eq!(project.configured_color(), None);
    assert_eq!(project.status(), ProjectStatus::Active);
    assert_eq!(
        project
            .viewable_extensions()
            .as_slice()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["md", "rs"]
    );
    assert_eq!(project.file_ignore_mode(), ProjectFileIgnoreMode::ShowAll);
    assert_eq!(
        project.push_notifications(),
        ProjectPushNotifications::Enabled
    );
}

fn listed_ids(projects: &[Project]) -> Vec<&str> {
    projects
        .iter()
        .map(|project| project.id().as_ref())
        .collect()
}

#[tokio::test]
async fn crud_preserves_optional_color_status_and_sorted_identity() {
    let database = database().await;
    create_project(&database.db, "ZED", Some("#123456")).await;
    create_project(&database.db, "LOM", None).await;
    set_project_appearance::execute(
        set_project_appearance::SetProjectAppearance {
            terminal_tab_title:
                mimux_models::project::terminal_tab_title::ProjectTerminalTabTitle::Icon,
            project_id: project_id("ZED"),
            icon: ProjectIcon::try_new("gamepad-2".to_owned()).unwrap(),
            color_override: Some(ProjectColor::try_new("#abcdef").unwrap()),
        },
        &database.db,
    )
    .await
    .unwrap();

    let listed = list_projects::execute(list_projects::ListProjects, &database.db)
        .await
        .unwrap();
    assert_eq!(listed_ids(&listed), ["LOM", "ZED"]);
    assert_default_project_settings(&listed[0]);
    assert_eq!(listed[1].appearance().icon().as_str(), "gamepad-2");
    assert_eq!(listed[1].appearance().terminal_tab_title().as_str(), "icon");
    assert_eq!(
        listed[1].appearance().color_override(),
        Some(ProjectColor::try_new("#abcdef").unwrap())
    );

    update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("loom tools".to_owned()).unwrap()),
                color: PatchField::Set(ProjectColor::try_new("#abcdef").unwrap()),
                viewable_extensions: SetField::Set(
                    ViewableFileExtensions::try_new(["md", "rs"].map(str::to_owned).to_vec())
                        .unwrap(),
                ),
                file_ignore_mode: SetField::Set(ProjectFileIgnoreMode::ShowAll),
                push_notifications: SetField::Set(ProjectPushNotifications::Enabled),
                ..ProjectChanges::default()
            },
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        },
        &database.db,
    )
    .await
    .unwrap();
    update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            changes: ProjectChanges {
                color: PatchField::Clear,
                ..ProjectChanges::default()
            },
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        },
        &database.db,
    )
    .await
    .unwrap();
    let project = get_project::execute(
        get_project::GetProject {
            project_id: project_id("LOM"),
        },
        &database.db,
    )
    .await
    .unwrap();
    assert_updated_project_settings(&project);

    let conflict = update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("zed".to_owned()).unwrap()),
                ..ProjectChanges::default()
            },
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        },
        &database.db,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        update_project::UpdateProjectError::Conflict
    ));
}

#[tokio::test]
async fn push_targets_follow_the_device_subscription_unless_a_project_disables_them() {
    let database = database().await;
    let mut connection = database.pool.acquire().await.unwrap();
    create_project(&database.db, "FOL", None).await;
    create_project(&database.db, "ENA", None).await;
    create_project(&database.db, "DIS", None).await;
    for (id, setting) in [
        ("ENA", ProjectPushNotifications::Enabled),
        ("DIS", ProjectPushNotifications::Disabled),
    ] {
        update_project::execute(
            update_project::UpdateProject {
                project_id: project_id(id),
                changes: ProjectChanges {
                    push_notifications: SetField::Set(setting),
                    ..ProjectChanges::default()
                },
                acknowledged_warnings: ProjectUpdateWarnings::default(),
            },
            &database.db,
        )
        .await
        .unwrap();
    }

    let unsubscribed =
        list_push_targets::execute(list_push_targets::ListPushTargets, &mut connection)
            .await
            .unwrap();
    assert!(unsubscribed.is_empty());

    sqlx::query(
        "INSERT INTO push_subscription (endpoint, app_origin, p256dh, auth) \
         VALUES ('https://push.example/phone', 'https://mimux.example', ?1, ?2)",
    )
    .bind(vec![4u8; 65])
    .bind(vec![5u8; 16])
    .execute(&mut *connection)
    .await
    .unwrap();
    let subscribed =
        list_push_targets::execute(list_push_targets::ListPushTargets, &mut connection)
            .await
            .unwrap();
    let targeted = |session: &str| {
        subscribed
            .project_for_session(&SessionName::try_new(session.to_owned()).unwrap())
            .is_some()
    };

    for session in ["ena", "ena-1", "ena-23", "fol", "fol-4"] {
        assert!(targeted(session), "{session} should push");
    }
    for session in ["dis", "dis-1", "other"] {
        assert!(!targeted(session), "{session} should not push");
    }
}

#[tokio::test]
async fn pause_retains_membership_without_order_resume_appends_and_delete_compacts() {
    let database = database().await;
    let mut connection = database.pool.acquire().await.unwrap();
    let profile_id = create_profile::execute(
        create_profile::CreateProfile {
            profile_name: ProfileName::try_new("work".to_owned()).unwrap(),
        },
        &mut connection,
    )
    .await
    .unwrap();
    for id in ["ONE", "TWO", "TRI"] {
        create_project(&database.db, id, None).await;
    }
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_id,
            project_ids: ["ONE", "TWO", "TRI"].into_iter().map(project_id).collect(),
        },
        &mut connection,
    )
    .await
    .unwrap();

    pause_project::execute(
        pause_project::PauseProject {
            selection: ProjectSelection::Id(project_id("TWO")),
        },
        &database.db,
    )
    .await
    .unwrap();
    let positions: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY project_id")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert_eq!(
        positions,
        [
            ("ONE".to_owned(), Some(0)),
            ("TRI".to_owned(), Some(1)),
            ("TWO".to_owned(), None),
        ]
    );
    let visible = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(
        visible[0]
            .projects()
            .iter()
            .map(|project| project.id().as_ref())
            .collect::<Vec<_>>(),
        ["ONE", "TRI"]
    );
    let repeated = pause_project::execute(
        pause_project::PauseProject {
            selection: ProjectSelection::Id(project_id("TWO")),
        },
        &database.db,
    )
    .await
    .unwrap();
    assert_eq!(repeated[0].outcome, ProjectStateOutcome::Unchanged);

    resume_project::execute(
        resume_project::ResumeProject {
            selection: ProjectSelection::Id(project_id("TWO")),
        },
        &database.db,
    )
    .await
    .unwrap();
    delete_project::execute(
        delete_project::DeleteProject {
            project_id: project_id("TRI"),
        },
        &database.db,
        &NoModuleRows,
    )
    .await
    .unwrap();
    let repeated = delete_project::execute(
        delete_project::DeleteProject {
            project_id: project_id("TRI"),
        },
        &database.db,
        &NoModuleRows,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        repeated,
        delete_project::DeleteProjectError::NotFound { .. }
    ));
    let ordered: Vec<(String, i64)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY position")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert_eq!(ordered, [("ONE".to_owned(), 0), ("TWO".to_owned(), 1)]);
}

async fn positions(connection: &mut sqlx::SqliteConnection) -> Vec<(String, Option<i64>)> {
    sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY project_id")
        .fetch_all(connection)
        .await
        .unwrap()
}

/// A profile listing ONE, TWO, TRI, and OWN, of which all but OWN are work projects grouped as
/// clients.
async fn seed_work_profile(database: &TestDatabase) -> sqlx::pool::PoolConnection<sqlx::Sqlite> {
    let mut connection = database.pool.acquire().await.unwrap();
    let profile_id = create_profile::execute(
        create_profile::CreateProfile {
            profile_name: ProfileName::try_new("work".to_owned()).unwrap(),
        },
        &mut connection,
    )
    .await
    .unwrap();
    for id in ["ONE", "TWO", "TRI", "OWN"] {
        create_project(&database.db, id, None).await;
    }
    for id in ["ONE", "TWO", "TRI"] {
        update_project::execute(
            update_project::UpdateProject {
                project_id: project_id(id),
                changes: ProjectChanges {
                    affiliation: SetField::Set(ProjectAffiliation::Work),
                    groups: SetField::Set(
                        ProjectGroups::try_new(vec!["clients".to_owned()]).unwrap(),
                    ),
                    ..ProjectChanges::default()
                },
                acknowledged_warnings: ProjectUpdateWarnings::default(),
            },
            &database.db,
        )
        .await
        .unwrap();
    }
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_id,
            project_ids: ["ONE", "TWO", "TRI", "OWN"]
                .into_iter()
                .map(project_id)
                .collect(),
        },
        &mut connection,
    )
    .await
    .unwrap();
    connection
}

fn outcome(id: &str, outcome: ProjectStateOutcome) -> ProjectOutcome {
    ProjectOutcome {
        project_id: project_id(id),
        outcome,
    }
}

async fn set_managed(database: &TestDatabase, id: &str, managed: bool) -> ProjectStateOutcome {
    set_project_management::execute(
        set_project_management::SetProjectManagement {
            project_id: project_id(id),
            managed,
        },
        &database.db,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn pause_by_affiliation_skips_unmanaged_projects_and_resume_holds_those_paused_by_id() {
    let database = database().await;
    let mut connection = seed_work_profile(&database).await;
    let pause =
        |selection| pause_project::execute(pause_project::PauseProject { selection }, &database.db);
    let resume = |selection| {
        resume_project::execute(resume_project::ResumeProject { selection }, &database.db)
    };

    pause(ProjectSelection::Id(project_id("ONE")))
        .await
        .unwrap();
    set_managed(&database, "TRI", false).await;
    assert_eq!(
        pause(ProjectSelection::Affiliation(ProjectAffiliation::Work))
            .await
            .unwrap(),
        [
            outcome("ONE", ProjectStateOutcome::Unchanged),
            outcome("TWO", ProjectStateOutcome::Changed),
        ]
    );
    let listed = list_projects::execute(list_projects::ListProjects, &database.db)
        .await
        .unwrap();
    let statuses: Vec<_> = listed.iter().map(Project::status).collect();
    assert_eq!(
        statuses,
        [
            ProjectStatus::PAUSED,
            ProjectStatus::Active,
            ProjectStatus::Unmanaged { paused: None },
            ProjectStatus::Paused {
                by: ProjectPauseSelector::Affiliation
            },
        ]
    );
    assert_eq!(listed[0].groups().to_strings(), ["clients"]);

    assert_eq!(
        resume(ProjectSelection::Affiliation(ProjectAffiliation::Work))
            .await
            .unwrap(),
        [
            outcome("ONE", ProjectStateOutcome::Held),
            outcome("TWO", ProjectStateOutcome::Changed),
        ]
    );
    assert_eq!(
        resume(ProjectSelection::Id(project_id("ONE")))
            .await
            .unwrap(),
        [outcome("ONE", ProjectStateOutcome::Changed)]
    );
    assert_eq!(
        positions(&mut connection).await,
        [
            ("ONE".to_owned(), Some(2)),
            ("OWN".to_owned(), Some(0)),
            ("TRI".to_owned(), None),
            ("TWO".to_owned(), Some(1)),
        ]
    );
}

#[tokio::test]
async fn unmanaging_hides_a_project_as_pausing_does_and_managing_restores_it_unless_paused() {
    let database = database().await;
    let mut connection = seed_work_profile(&database).await;

    assert_eq!(
        set_managed(&database, "TRI", false).await,
        ProjectStateOutcome::Changed
    );
    assert_eq!(
        set_managed(&database, "TRI", false).await,
        ProjectStateOutcome::Unchanged
    );
    pause_project::execute(
        pause_project::PauseProject {
            selection: ProjectSelection::Id(project_id("ONE")),
        },
        &database.db,
    )
    .await
    .unwrap();
    set_managed(&database, "ONE", false).await;
    assert_eq!(
        positions(&mut connection).await,
        [
            ("ONE".to_owned(), None),
            ("OWN".to_owned(), Some(1)),
            ("TRI".to_owned(), None),
            ("TWO".to_owned(), Some(0)),
        ]
    );

    set_managed(&database, "ONE", true).await;
    set_managed(&database, "TRI", true).await;
    assert_eq!(
        positions(&mut connection).await,
        [
            ("ONE".to_owned(), None),
            ("OWN".to_owned(), Some(1)),
            ("TRI".to_owned(), Some(2)),
            ("TWO".to_owned(), Some(0)),
        ],
        "a project still paused stays hidden once managed again"
    );
}

#[tokio::test]
async fn a_profile_update_refuses_an_unmanaged_project_as_it_does_a_paused_one() {
    let database = database().await;
    let mut connection = seed_work_profile(&database).await;
    set_managed(&database, "TRI", false).await;
    let profile_id = mimux_models::ProfileId::try_new(
        sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = 'work'")
            .fetch_one(&mut *connection)
            .await
            .unwrap(),
    )
    .unwrap();
    let shown = ["ONE", "TWO", "OWN"].map(project_id).to_vec();
    let with_unmanaged = ["ONE", "TWO", "OWN", "TRI"].map(project_id).to_vec();

    let error = update_profile::execute(
        update_profile::UpdateProfile {
            profile_id,
            name: None,
            projects: Some(
                update_profile::ProfileProjectsUpdate::try_new(shown, with_unmanaged).unwrap(),
            ),
        },
        &mut connection,
    )
    .await
    .unwrap_err();

    assert!(matches!(
        error,
        update_profile::UpdateProfileError::ProjectNotFound(project) if project == project_id("TRI")
    ));
    assert_eq!(
        positions(&mut connection).await,
        [
            ("ONE".to_owned(), Some(0)),
            ("OWN".to_owned(), Some(2)),
            ("TRI".to_owned(), None),
            ("TWO".to_owned(), Some(1)),
        ]
    );
}

/// Modules that keep no rows for any project, so a deletion touches core's rows alone.
struct NoModuleRows;

impl mimux_application::ports::ProjectModuleRows<mimux_infra::app_db::SqliteAppDbTransaction>
    for NoModuleRows
{
    fn delete(
        &self,
        _id: &mimux_models::ProjectId,
        _tx: &mut mimux_infra::app_db::SqliteAppDbTransaction,
    ) -> impl Future<Output = anyhow::Result<bool>> {
        std::future::ready(Ok(false))
    }
}
