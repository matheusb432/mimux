#![cfg(test)]

use mimux_application::{
    ports::AppDbStore as _,
    profiles::{add_profile_projects, create_profile, get_profiles},
    projects::{
        create_project, delete_project, disable_project, enable_project, get_project,
        list_projects, set_project_appearance, update_project,
    },
};
use mimux_infra::SqliteStore;
use mimux_models::{
    ProfileName, ProjectColor, ProjectIcon, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectStatus,
};

struct TestDatabase {
    store: SqliteStore,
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
        store: SqliteStore::new(pool),
        _directory: directory,
    }
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}

async fn create_project(database: &TestDatabase, id: &str, color: Option<&str>) {
    let id = project_id(id);
    let normalized = id.as_ref().to_ascii_lowercase();
    create_project::execute(
        create_project::CreateProject {
            project_id: id,
            display_name: ProjectName::try_new(normalized.clone()).unwrap(),
            directory: ProjectPath::try_new(format!("/projects/{normalized}")).unwrap(),
            mux_session_name: ProjectMuxSessionName::try_new(normalized).unwrap(),
            color: color.map(|color| ProjectColor::try_new(color).unwrap()),
        },
        &database.store,
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn crud_preserves_optional_color_status_and_sorted_identity() {
    let database = database().await;
    create_project(&database, "ZED", Some("#123456")).await;
    create_project(&database, "LOM", None).await;
    set_project_appearance::execute(
        set_project_appearance::SetProjectAppearance {
            project_id: project_id("ZED"),
            icon: ProjectIcon::try_new("gamepad-2").unwrap(),
            color_override: Some(ProjectColor::try_new("#abcdef").unwrap()),
        },
        &database.store,
    )
    .await
    .unwrap();

    let listed = list_projects::execute(list_projects::ListProjects, &database.store)
        .await
        .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|project| project.id().as_ref())
            .collect::<Vec<_>>(),
        ["LOM", "ZED"]
    );
    assert_eq!(listed[0].configured_color(), None);
    assert_eq!(listed[0].color(), ProjectColor::default());
    assert_eq!(listed[1].appearance().icon().as_str(), "gamepad-2");
    assert_eq!(
        listed[1].appearance().color_override(),
        Some(ProjectColor::try_new("#abcdef").unwrap())
    );

    update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            display_name: Some(ProjectName::try_new("loom tools").unwrap()),
            directory: None,
            mux_session_name: None,
            color: update_project::ProjectColorChange::Set(
                ProjectColor::try_new("#abcdef").unwrap(),
            ),
        },
        &database.store,
    )
    .await
    .unwrap();
    update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            display_name: None,
            directory: None,
            mux_session_name: None,
            color: update_project::ProjectColorChange::Clear,
        },
        &database.store,
    )
    .await
    .unwrap();
    let project = get_project::execute(
        get_project::GetProject {
            project_id: project_id("LOM"),
        },
        &database.store,
    )
    .await
    .unwrap();
    assert_eq!(project.display_name().as_ref(), "loom tools");
    assert_eq!(project.configured_color(), None);
    assert_eq!(project.status(), ProjectStatus::Enabled);

    let conflict = update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            display_name: Some(ProjectName::try_new("zed").unwrap()),
            directory: None,
            mux_session_name: None,
            color: update_project::ProjectColorChange::Unchanged,
        },
        &database.store,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        conflict,
        update_project::UpdateProjectError::Conflict
    ));
}

#[tokio::test]
async fn disable_retains_membership_without_order_enable_appends_and_delete_compacts() {
    let database = database().await;
    create_profile::execute(
        create_profile::CreateProfile {
            profile_name: ProfileName::try_new("work").unwrap(),
        },
        &database.store,
    )
    .await
    .unwrap();
    for id in ["ONE", "TWO", "TRI"] {
        create_project(&database, id, None).await;
    }
    add_profile_projects::execute(
        add_profile_projects::AddProfileProjects {
            profile_name: ProfileName::try_new("work").unwrap(),
            project_ids: ["ONE", "TWO", "TRI"].into_iter().map(project_id).collect(),
        },
        &database.store,
    )
    .await
    .unwrap();

    disable_project::execute(
        disable_project::DisableProject {
            project_id: project_id("TWO"),
        },
        &database.store,
    )
    .await
    .unwrap();
    let positions: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY project_id")
            .fetch_all(database.store.pool())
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
    let visible = get_profiles::execute(get_profiles::GetProfiles, &database.store)
        .await
        .unwrap();
    assert_eq!(
        visible.profiles()[0]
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
        &database.store,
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
        &database.store,
    )
    .await
    .unwrap();
    delete_project::execute(
        delete_project::DeleteProject {
            project_id: project_id("TRI"),
        },
        &database.store,
    )
    .await
    .unwrap();
    let ordered: Vec<(String, i64)> =
        sqlx::query_as("SELECT project_id, position FROM profile_project ORDER BY position")
            .fetch_all(database.store.pool())
            .await
            .unwrap();
    assert_eq!(ordered, [("ONE".to_owned(), 0), ("TWO".to_owned(), 1)]);
}
