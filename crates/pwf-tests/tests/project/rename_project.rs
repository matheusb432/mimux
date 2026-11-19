use std::{assert_matches, io, path::Path};

use pwf_application::{
    ports::project_task_files::{
        ProjectTaskFilesClient, ProjectTaskFilesRenameCommit, StagedProjectTaskFilesRename,
    },
    project::{
        TaskLocationError,
        rename_project::{self, RenameProjectError},
    },
};
use pwf_models::project::{
    HomeDirectory, ProjectId, ProjectIdentity, ProjectName, ProjectSource, ProjectSourceKind,
    ProjectSourceValue, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
};
use pwf_wire::project::{ProjectFields, RenameProject};

use crate::support::insert_project;

#[derive(Clone, Copy)]
enum TaskFilesClient {
    Available,
    Missing,
    Occupied,
}

struct StagedTaskFiles;

impl ProjectTaskFilesClient for TaskFilesClient {
    type Error = io::Error;
    type StagedRename = StagedTaskFiles;

    fn destination_is_available(&self, _destination: &Path) -> Result<bool, Self::Error> {
        Ok(!matches!(self, Self::Occupied))
    }

    fn stage_project_rename(
        &self,
        _source: &Path,
        _destination: &Path,
        _current: &ProjectIdentity,
        _next: &ProjectIdentity,
    ) -> Result<Self::StagedRename, Self::Error> {
        match self {
            Self::Available | Self::Occupied => Ok(StagedTaskFiles),
            Self::Missing => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "task files are missing",
            )),
        }
    }
}

impl StagedProjectTaskFilesRename for StagedTaskFiles {
    type Error = io::Error;

    fn commit(self) -> Result<ProjectTaskFilesRenameCommit, Self::Error> {
        Ok(ProjectTaskFilesRenameCommit::Complete)
    }

    fn discard(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn fields(project_id: ProjectId, title: &str, source: &str, tasks: &str) -> ProjectFields {
    ProjectFields {
        obsidian_vault: None,
        snapshot_enabled: false,
        id: project_id,
        title: ProjectName::try_new(title).unwrap(),
        source: Some(ProjectSource::new(
            ProjectSourceKind::Directory,
            ProjectSourceValue::try_new(source).unwrap(),
        )),
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(tasks).unwrap(),
        ),
    }
}

fn home() -> HomeDirectory {
    HomeDirectory::new("/home/tester".into())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn rename_replaces_identity_and_preserves_project_state(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        true,
    )
    .await;

    let renamed = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/project-notes/projects/renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap();

    assert_eq!(renamed.id.as_ref(), "NEW");
    assert_eq!(renamed.title.as_ref(), "renamed-app");
    assert_eq!(
        renamed.source.as_ref().unwrap().value().as_ref(),
        "/projects/renamed-app"
    );
    assert_eq!(
        renamed.tasks.path().as_ref(),
        "/project-notes/projects/renamed-app"
    );
    assert_eq!(renamed.created_at.as_ref(), "2026-07-26T00:00:00.000Z");
    assert!(renamed.is_paused);
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn task_file_staging_failure_leaves_registry_unchanged(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        false,
    )
    .await;

    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/project-notes/projects/renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Missing,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(error, RenameProjectError::StageTaskFiles { .. });
    let stored: (String, String) =
        sqlx::query_as("SELECT id, title FROM tasks_projects WHERE id = 'OLD'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, ("OLD".to_string(), "sample-app".to_string()));
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn missing_source_project_is_classified(pool: sqlx::SqlitePool) {
    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/project-notes/projects/renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        RenameProjectError::SourceProjectNotFound { id }
            if id == ProjectId::try_new("OLD").unwrap()
    );
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn destination_id_conflict_leaves_source_unchanged(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        false,
    )
    .await;
    insert_project(
        &pool,
        "NEW",
        "other",
        "/projects/other",
        "/project-notes/projects/other",
        false,
    )
    .await;

    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/project-notes/projects/renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        RenameProjectError::DestinationProjectIdExists { id }
            if id == ProjectId::try_new("NEW").unwrap()
    );
    let source: (String, String, String) =
        sqlx::query_as("SELECT id, title, tasks_path FROM tasks_projects WHERE id = 'OLD'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        source,
        (
            "OLD".to_string(),
            "sample-app".to_string(),
            "/project-notes/projects/sample-app".to_string(),
        )
    );
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn destination_title_conflict_is_classified(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        false,
    )
    .await;
    insert_project(
        &pool,
        "ALT",
        "renamed-app",
        "/projects/other",
        "/project-notes/projects/other",
        false,
    )
    .await;

    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/project-notes/projects/renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        RenameProjectError::DestinationProjectTitleExists { title }
            if title == ProjectName::try_new("renamed-app").unwrap()
    );
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn runtime_task_collision_leaves_source_unchanged(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        false,
    )
    .await;
    insert_project(
        &pool,
        "ALT",
        "other",
        "/projects/other",
        "~/tasks/shared",
        false,
    )
    .await;

    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "/home/tester/tasks/shared",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        RenameProjectError::TaskLocation(TaskLocationError::Collision {
            first_id,
            second_id,
            ..
        }) if first_id == ProjectId::try_new("ALT").unwrap()
            && second_id == ProjectId::try_new("NEW").unwrap()
    );
    let title: String = sqlx::query_scalar("SELECT title FROM tasks_projects WHERE id = 'OLD'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(title, "sample-app");
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn invalid_task_path_is_classified(pool: sqlx::SqlitePool) {
    insert_project(
        &pool,
        "OLD",
        "sample-app",
        "/projects/sample-app",
        "/project-notes/projects/sample-app",
        false,
    )
    .await;

    let error = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("OLD").unwrap(),
            fields: fields(
                "NEW".parse().unwrap(),
                "renamed-app",
                "/projects/renamed-app",
                "~/tasks/../renamed-app",
            ),
        },
        &pwf_infra::project_store::SqliteProjectStore::new(pool.clone()),
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        RenameProjectError::TaskLocation(TaskLocationError::InvalidPath { .. })
    );
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn relocation_keeps_identity_and_task_numbering(pool: sqlx::SqlitePool) {
    use pwf_application::ports::project_store::ProjectStore as _;

    insert_project(
        &pool,
        "ALP",
        "sample-game",
        "/games/sample-game",
        "/games/sample-game/.pwf",
        false,
    )
    .await;
    sqlx::query("UPDATE tasks_projects SET last_task_number = 41 WHERE id = 'ALP'")
        .execute(&pool)
        .await
        .unwrap();
    let store = pwf_infra::project_store::SqliteProjectStore::new(pool.clone());

    let relocated = rename_project::execute(
        RenameProject {
            current_id: ProjectId::try_new("ALP").unwrap(),
            fields: fields(
                "ALP".parse().unwrap(),
                "sample-game",
                "/games/sample-game",
                "/vault/games/sample-game",
            ),
        },
        &store,
        &TaskFilesClient::Available,
        &crate::support::InMemoryStore::default(),
        &home(),
    )
    .await
    .unwrap();

    assert_eq!(relocated.tasks.path().as_ref(), "/vault/games/sample-game");
    assert_eq!(
        store
            .reserve_task_id(&"ALP".parse().unwrap(), None)
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        "ALP-0042"
    );
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn relocation_refuses_nested_or_occupied_destinations(pool: sqlx::SqlitePool) {
    insert_project(&pool, "FOO", "foo", "/work/foo", "/vault/foo", false).await;
    insert_project(&pool, "BAR", "bar", "/work/bar", "/vault/bar", true).await;
    let store = pwf_infra::project_store::SqliteProjectStore::new(pool.clone());
    let relocate = async |tasks: &str, client: TaskFilesClient| {
        rename_project::execute(
            RenameProject {
                current_id: ProjectId::try_new("FOO").unwrap(),
                fields: fields("FOO".parse().unwrap(), "foo", "/work/foo", tasks),
            },
            &store,
            &client,
            &crate::support::InMemoryStore::default(),
            &home(),
        )
        .await
        .unwrap_err()
    };

    assert_matches!(
        relocate("/vault/bar/nested", TaskFilesClient::Available).await,
        RenameProjectError::DestinationInsideProject { project, .. } if project.as_ref() == "BAR"
    );
    assert_matches!(
        relocate("/vault/foo/archive", TaskFilesClient::Available).await,
        RenameProjectError::DestinationInsideSource { .. }
    );
    assert_matches!(
        relocate("/vault/elsewhere", TaskFilesClient::Occupied).await,
        RenameProjectError::DestinationOccupied { .. }
    );
}
