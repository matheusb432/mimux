use std::assert_matches;

use pwf_application::project::{get_project, update_project, update_project::UpdateProjectError};
use pwf_models::project::{Project, ProjectSource, ProjectSourceKind, ProjectSourceValue};
use pwf_wire::{
    patch_field::PatchField,
    project::{GetProject, ProjectStatusFilter, UpdateProject},
    set_field::SetField,
};

use crate::support::insert_project;

fn update(project_id: &str, source_value: &str) -> UpdateProject {
    UpdateProject {
        source: PatchField::Set(ProjectSource::new(
            ProjectSourceKind::Directory,
            ProjectSourceValue::try_new(source_value).unwrap(),
        )),
        ..unchanged_update(project_id)
    }
}

fn unchanged_update(project_id: &str) -> UpdateProject {
    UpdateProject {
        id: project_id.parse().unwrap(),
        source: PatchField::NoAction,
        obsidian_vault: PatchField::NoAction,
        snapshot_enabled: SetField::NoAction,
        landing: SetField::NoAction,
    }
}

async fn read_project(project_id: &str, pool: &sqlx::SqlitePool) -> Project {
    get_project::execute(
        GetProject {
            id: project_id.parse().unwrap(),
            status: ProjectStatusFilter::IncludingPaused,
        },
        &crate::support::project_store(pool),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn source_update_moves_the_catalogue_directory_and_refuses_another_projects() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/old", "/tasks/foo", true).await;
    insert_project(&pool, "BAR", "bar", "/work/shared", "/tasks/bar", false).await;

    for _ in 0..2 {
        update_project::execute(
            update("FOO", "/work/new"),
            &crate::support::project_store(&pool),
        )
        .await
        .unwrap();
    }
    let stored: (String, String, String) = sqlx::query_as(
        "SELECT title, directory, status FROM test_catalogue_project WHERE project_id = 'FOO'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored,
        (
            "foo".to_string(),
            "/work/new".to_string(),
            "paused".to_string()
        )
    );
    let error = update_project::execute(
        update("FOO", "/work/shared"),
        &crate::support::project_store(&pool),
    )
    .await
    .unwrap_err();
    assert_matches!(error, UpdateProjectError::DuplicateProjectDirectory { .. });
    pool.close().await;
}

#[tokio::test]
async fn missing_project_leaves_the_catalogue_unchanged() {
    let (pool, _directory) = crate::support::migrated_database().await;
    let error = update_project::execute(
        update("MISS", "/work/candidate"),
        &crate::support::project_store(&pool),
    )
    .await
    .unwrap_err();

    assert_matches!(
        error,
        UpdateProjectError::ProjectNotFound { id } if id.as_ref() == "MISS"
    );
    let catalogue_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM test_catalogue_project WHERE directory = '/work/candidate'",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or(0);
    assert_eq!(catalogue_count, 0);
    pool.close().await;
}

#[tokio::test]
async fn snapshot_updates_preserve_omitted_fields_when_repeated() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", true).await;
    let mut expected = read_project("FOO", &pool).await;
    for enabled in [true, true, false, false] {
        update_project::execute(
            UpdateProject {
                snapshot_enabled: SetField::Set(enabled),
                ..unchanged_update("FOO")
            },
            &crate::support::project_store(&pool),
        )
        .await
        .unwrap();

        expected.snapshot_enabled = enabled;
        assert_eq!(read_project("FOO", &pool).await, expected);
    }
    pool.close().await;
}

#[tokio::test]
async fn source_clear_preserves_omitted_fields_when_repeated() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", true).await;
    update_project::execute(
        UpdateProject {
            obsidian_vault: PatchField::Set("/vault/foo".parse().unwrap()),
            snapshot_enabled: SetField::Set(true),
            ..unchanged_update("FOO")
        },
        &crate::support::project_store(&pool),
    )
    .await
    .unwrap();
    let mut expected = read_project("FOO", &pool).await;
    expected.source = None;
    for _ in 0..2 {
        update_project::execute(
            UpdateProject {
                source: PatchField::Clear,
                ..unchanged_update("FOO")
            },
            &crate::support::project_store(&pool),
        )
        .await
        .unwrap();

        assert_eq!(read_project("FOO", &pool).await, expected);
    }
    pool.close().await;
}

#[tokio::test]
async fn missing_project_rejects_updates_without_setting_source() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    let expected = read_project("FOO", &pool).await;
    for source in [PatchField::NoAction, PatchField::Clear] {
        let error = update_project::execute(
            UpdateProject {
                source,
                obsidian_vault: PatchField::Set("/vault/missing".parse().unwrap()),
                snapshot_enabled: SetField::Set(true),
                ..unchanged_update("MISS")
            },
            &crate::support::project_store(&pool),
        )
        .await
        .unwrap_err();

        assert_matches!(
            error,
            UpdateProjectError::ProjectNotFound { id } if id.as_ref() == "MISS"
        );
    }
    assert_eq!(read_project("FOO", &pool).await, expected);
    pool.close().await;
}

#[tokio::test]
async fn concurrent_disjoint_patches_preserve_each_field() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/old", "/tasks/foo", false).await;
    let mut expected = read_project("FOO", &pool).await;
    let vault = "/vault/foo"
        .parse::<pwf_models::project::ObsidianVault>()
        .unwrap();
    let projects = crate::support::project_store(&pool);
    let (source, obsidian_vault, snapshot_enabled) = tokio::join!(
        update_project::execute(update("FOO", "/work/new"), &projects),
        update_project::execute(
            UpdateProject {
                obsidian_vault: PatchField::Set(vault.clone()),
                ..unchanged_update("FOO")
            },
            &projects,
        ),
        update_project::execute(
            UpdateProject {
                snapshot_enabled: SetField::Set(true),
                ..unchanged_update("FOO")
            },
            &projects,
        ),
    );
    source.unwrap();
    obsidian_vault.unwrap();
    snapshot_enabled.unwrap();

    expected.source = Some(ProjectSource::new(
        ProjectSourceKind::Directory,
        ProjectSourceValue::try_new("/work/new").unwrap(),
    ));
    expected.obsidian_vault = Some(vault);
    expected.snapshot_enabled = true;
    assert_eq!(read_project("FOO", &pool).await, expected);
    pool.close().await;
}
