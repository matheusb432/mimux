#![cfg(test)]

use mimux_application::{
    profiles::{add_profile_projects, create_profile, list_profiles},
    projects::{
        ProjectCatalogCache, create_project, delete_project, disable_project, enable_project,
        get_project, list_projects, set_project_appearance, update_project,
    },
    push_notifications::list_push_targets,
};
use mimux_models::{
    PatchField, ProfileName, Project, ProjectChanges, ProjectColor, ProjectFileIgnoreMode,
    ProjectIcon, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    ProjectPushNotifications, ProjectStatus, ProjectUpdateWarnings, SetField,
    ViewableFileExtensions,
};

struct TestDatabase {
    pool: sqlx::SqlitePool,
    catalog: ProjectCatalogCache,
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
        pool,
        catalog: ProjectCatalogCache::default(),
        _directory: directory,
    }
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}

async fn create_project(
    connection: &mut sqlx::SqliteConnection,
    catalog: &ProjectCatalogCache,
    id: &str,
    color: Option<&str>,
) {
    let id = project_id(id);
    let normalized = id.as_ref().to_ascii_lowercase();
    create_project::execute(
        create_project::CreateProject {
            upload_directory:
                mimux_models::project::upload_directory::ProjectUploadDirectory::default(),
            project_id: id,
            display_name: ProjectName::try_new(normalized.clone()).unwrap(),
            directory: ProjectPath::try_new(format!("/projects/{normalized}")).unwrap(),
            mux_session_name: ProjectMuxSessionName::try_new(normalized).unwrap(),
            color: color.map(|color| ProjectColor::try_new(color).unwrap()),
            viewable_extensions: mimux_models::ViewableFileExtensions::default(),
            file_ignore_mode: ProjectFileIgnoreMode::GitIgnore,
            push_notifications: ProjectPushNotifications::default(),
        },
        connection,
        catalog,
    )
    .await
    .unwrap();
}

fn assert_default_project_settings(project: &mimux_models::Project) {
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
    let empty = list_projects::execute(
        list_projects::ListProjects,
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    assert!(empty.is_empty());
    sqlx::query("ALTER TABLE project RENAME TO unavailable_project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert!(
        list_projects::execute(
            list_projects::ListProjects,
            &mut connection,
            &database.catalog
        )
        .await
        .unwrap()
        .is_empty()
    );
    sqlx::query("ALTER TABLE unavailable_project RENAME TO project")
        .execute(&mut *connection)
        .await
        .unwrap();
    create_project(&mut connection, &database.catalog, "MUX", None).await;
    let loaded = list_projects::execute(
        list_projects::ListProjects,
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].id(), &project_id("MUX"));
    sqlx::query("ALTER TABLE project RENAME TO unavailable_project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert_eq!(
        list_projects::execute(
            list_projects::ListProjects,
            &mut connection,
            &database.catalog
        )
        .await
        .unwrap(),
        loaded
    );
    let restarted = ProjectCatalogCache::default();
    assert!(
        list_projects::execute(list_projects::ListProjects, &mut connection, &restarted)
            .await
            .is_err()
    );
    sqlx::query("ALTER TABLE unavailable_project RENAME TO project")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert_eq!(
        list_projects::execute(list_projects::ListProjects, &mut connection, &restarted)
            .await
            .unwrap(),
        loaded
    );
}

#[tokio::test]
async fn catalog_reload_after_cancelled_mutation_waits_for_sqlite_writer() {
    use std::time::Duration;

    use sqlx::Connection as _;

    let database = database().await;
    let mut writer_connection = database.pool.acquire().await.unwrap();
    create_project(&mut writer_connection, &database.catalog, "MUX", None).await;
    list_projects::execute(
        list_projects::ListProjects,
        &mut writer_connection,
        &database.catalog,
    )
    .await
    .unwrap();
    let mut writer = writer_connection
        .begin_with("BEGIN IMMEDIATE")
        .await
        .unwrap();
    sqlx::query("UPDATE project SET display_name = 'Committed name' WHERE project_id = 'MUX'")
        .execute(&mut *writer)
        .await
        .unwrap();
    let mut mutation_connection = database.pool.acquire().await.unwrap();
    let cancelled = tokio::time::timeout(
        Duration::from_millis(30),
        disable_project::execute(
            disable_project::DisableProject {
                project_id: project_id("MUX"),
            },
            &mut mutation_connection,
            &database.catalog,
        ),
    )
    .await;
    assert!(cancelled.is_err());

    let mut reader_connection = database.pool.acquire().await.unwrap();
    let loading = list_projects::execute(
        list_projects::ListProjects,
        &mut reader_connection,
        &database.catalog,
    );
    tokio::pin!(loading);
    assert!(
        tokio::time::timeout(Duration::from_millis(30), &mut loading)
            .await
            .is_err()
    );
    writer.commit().await.unwrap();
    let loaded = tokio::time::timeout(Duration::from_secs(6), loading)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded[0].display_name().as_ref(), "Committed name");
    assert!(loaded[0].is_enabled());
}

fn assert_updated_project_settings(project: &mimux_models::Project) {
    assert_eq!(project.display_name().as_ref(), "loom tools");
    assert_eq!(project.configured_color(), None);
    assert_eq!(project.status(), ProjectStatus::Enabled);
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
    let mut connection = database.pool.acquire().await.unwrap();
    create_project(&mut connection, &database.catalog, "ZED", Some("#123456")).await;
    create_project(&mut connection, &database.catalog, "LOM", None).await;
    set_project_appearance::execute(
        set_project_appearance::SetProjectAppearance {
            project_id: project_id("ZED"),
            icon: ProjectIcon::try_new("gamepad-2").unwrap(),
            color_override: Some(ProjectColor::try_new("#abcdef").unwrap()),
        },
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();

    let listed = list_projects::execute(
        list_projects::ListProjects,
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    assert_eq!(listed_ids(&listed), ["LOM", "ZED"]);
    assert_default_project_settings(&listed[0]);
    assert_eq!(listed[1].appearance().icon().as_str(), "gamepad-2");
    assert_eq!(
        listed[1].appearance().color_override(),
        Some(ProjectColor::try_new("#abcdef").unwrap())
    );

    update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("loom tools").unwrap()),
                color: PatchField::Set(ProjectColor::try_new("#abcdef").unwrap()),
                viewable_extensions: SetField::Set(
                    ViewableFileExtensions::try_new(["md", "rs"]).unwrap(),
                ),
                file_ignore_mode: SetField::Set(ProjectFileIgnoreMode::ShowAll),
                push_notifications: SetField::Set(ProjectPushNotifications::Enabled),
                ..ProjectChanges::default()
            },
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        },
        &mut connection,
        &database.catalog,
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
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    let project = get_project::execute(
        get_project::GetProject {
            project_id: project_id("LOM"),
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_updated_project_settings(&project);

    let conflict = update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            changes: ProjectChanges {
                display_name: SetField::Set(ProjectName::try_new("zed").unwrap()),
                ..ProjectChanges::default()
            },
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        },
        &mut connection,
        &database.catalog,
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
    create_project(&mut connection, &database.catalog, "FOL", None).await;
    create_project(&mut connection, &database.catalog, "ENA", None).await;
    create_project(&mut connection, &database.catalog, "DIS", None).await;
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
            &mut connection,
            &database.catalog,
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
    let mut targets = subscribed
        .session_names()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    targets.sort();

    assert_eq!(targets, ["ena", "ena-1", "ena-2", "fol", "fol-1", "fol-2"]);
}

#[tokio::test]
async fn disable_retains_membership_without_order_enable_appends_and_delete_compacts() {
    let database = database().await;
    let mut connection = database.pool.acquire().await.unwrap();
    let profile_id = create_profile::execute(
        create_profile::CreateProfile {
            profile_name: ProfileName::try_new("work").unwrap(),
        },
        &mut connection,
    )
    .await
    .unwrap();
    for id in ["ONE", "TWO", "TRI"] {
        create_project(&mut connection, &database.catalog, id, None).await;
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

    disable_project::execute(
        disable_project::DisableProject {
            project_id: project_id("TWO"),
        },
        &mut connection,
        &database.catalog,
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
    let repeated = disable_project::execute(
        disable_project::DisableProject {
            project_id: project_id("TWO"),
        },
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        repeated,
        disable_project::DisableProjectError::AlreadyDisabled { .. }
    ));

    enable_project::execute(
        enable_project::EnableProject {
            project_id: project_id("TWO"),
        },
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    delete_project::execute(
        delete_project::DeleteProject {
            project_id: project_id("TRI"),
        },
        &mut connection,
        &database.catalog,
    )
    .await
    .unwrap();
    let ordered: Vec<(String, i64)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY position")
            .fetch_all(&mut *connection)
            .await
            .unwrap();
    assert_eq!(ordered, [("ONE".to_owned(), 0), ("TWO".to_owned(), 1)]);
}
