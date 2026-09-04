#![cfg(test)]

use mimux_application::{
    profiles::{add_profile_projects, create_profile, list_profiles},
    projects::{
        create_project, delete_project, disable_project, enable_project, get_project,
        list_projects, set_project_appearance, update_project,
    },
};
use mimux_models::{
    ProfileName, ProjectColor, ProjectFileIgnoreMode, ProjectIcon, ProjectId,
    ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, ViewableFileExtensions,
};

struct TestDatabase {
    pool: sqlx::SqlitePool,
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
        _directory: directory,
    }
}

fn project_id(value: &str) -> ProjectId {
    ProjectId::try_new(value).unwrap()
}

async fn create_project(connection: &mut sqlx::SqliteConnection, id: &str, color: Option<&str>) {
    let id = project_id(id);
    let normalized = id.as_ref().to_ascii_lowercase();
    create_project::execute(
        create_project::CreateProject {
            project_id: id,
            display_name: ProjectName::try_new(normalized.clone()).unwrap(),
            directory: ProjectPath::try_new(format!("/projects/{normalized}")).unwrap(),
            mux_session_name: ProjectMuxSessionName::try_new(normalized).unwrap(),
            color: color.map(|color| ProjectColor::try_new(color).unwrap()),
            viewable_extensions: mimux_models::ViewableFileExtensions::default(),
            file_ignore_mode: ProjectFileIgnoreMode::GitIgnore,
        },
        connection,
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
}

#[tokio::test]
async fn crud_preserves_optional_color_status_and_sorted_identity() {
    let database = database().await;
    let mut connection = database.pool.acquire().await.unwrap();
    create_project(&mut connection, "ZED", Some("#123456")).await;
    create_project(&mut connection, "LOM", None).await;
    set_project_appearance::execute(
        set_project_appearance::SetProjectAppearance {
            project_id: project_id("ZED"),
            icon: ProjectIcon::try_new("gamepad-2").unwrap(),
            color_override: Some(ProjectColor::try_new("#abcdef").unwrap()),
        },
        &mut connection,
    )
    .await
    .unwrap();

    let listed = list_projects::execute(list_projects::ListProjects, &mut connection)
        .await
        .unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|project| project.id().as_ref())
            .collect::<Vec<_>>(),
        ["LOM", "ZED"]
    );
    assert_default_project_settings(&listed[0]);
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
            viewable_extensions: Some(ViewableFileExtensions::try_new(["md", "rs"]).unwrap()),
            file_ignore_mode: Some(ProjectFileIgnoreMode::ShowAll),
        },
        &mut connection,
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
            viewable_extensions: None,
            file_ignore_mode: None,
        },
        &mut connection,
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

    let conflict = update_project::execute(
        update_project::UpdateProject {
            project_id: project_id("LOM"),
            display_name: Some(ProjectName::try_new("zed").unwrap()),
            directory: None,
            mux_session_name: None,
            color: update_project::ProjectColorChange::Unchanged,
            viewable_extensions: None,
            file_ignore_mode: None,
        },
        &mut connection,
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
        create_project(&mut connection, id, None).await;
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
    )
    .await
    .unwrap();
    delete_project::execute(
        delete_project::DeleteProject {
            project_id: project_id("TRI"),
        },
        &mut connection,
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
