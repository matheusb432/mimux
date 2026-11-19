use std::sync::Arc;

use gtl_application::{
    ports::InMemoryProjectCatalogue,
    projects::{
        catalogue::{
            ProjectCatalogueError,
            create_project::{self, CreateProject, CreateProjectOk},
            get_project,
        },
        set_project_status::{self, SetProjectStatus},
    },
    utils::catalogue_project,
};
use gtl_infra::app_state::SqliteAppState;
use gtl_models::projects::catalogue::{
    ProjectGroups, ProjectMetadata, ProjectMutationOutcome, ProjectOperationMode, ProjectStatus,
};

fn source(id: &str) -> String {
    std::env::temp_dir().join(id).to_string_lossy().into_owned()
}

fn project_request(id: &str, title: &str) -> anyhow::Result<CreateProject> {
    Ok(CreateProject {
        id: id.try_into()?,
        metadata: ProjectMetadata {
            title: title.to_owned().try_into()?,
            source: source(id).try_into()?,
            git_remote: None,
            color: None,
            groups: ProjectGroups::default(),
        },
        include_in_full_export: true,
    })
}

async fn state() -> anyhow::Result<(
    tempfile::TempDir,
    SqliteAppState,
    Arc<InMemoryProjectCatalogue>,
)> {
    let directory = tempfile::tempdir()?;
    let catalogue = Arc::new(InMemoryProjectCatalogue::default());
    let state =
        SqliteAppState::open_for_test_with_catalogue(directory.path(), catalogue.clone()).await?;
    Ok((directory, state, catalogue))
}

#[tokio::test]
async fn creating_registers_a_missing_project_and_adopts_one_core_holds_under_its_title()
-> anyhow::Result<()> {
    let (_directory, state, catalogue) = state().await?;
    let mut connection = state.connection().await?;
    catalogue.insert(catalogue_project("CORE", "Core held", &source("CORE")));

    let registered = create_project::execute(
        &project_request("GTL", "GTL")?,
        catalogue.as_ref(),
        &mut connection,
    )
    .await?;
    let adopted = create_project::execute(
        &project_request("CORE", "Core held")?,
        catalogue.as_ref(),
        &mut connection,
    )
    .await?;

    assert_eq!(registered, CreateProjectOk::Registered);
    assert_eq!(adopted, CreateProjectOk::Adopted);
    assert_eq!(
        catalogue
            .projects()
            .iter()
            .map(|project| project.id.to_string())
            .collect::<Vec<_>>(),
        ["CORE", "GTL"]
    );
    let settings: i64 = sqlx::query_scalar("SELECT count(*) FROM git_project_settings")
        .fetch_one(&mut *connection)
        .await?;
    assert_eq!(settings, 2);
    Ok(())
}

#[tokio::test]
async fn creating_refuses_taken_identities_without_keeping_settings() -> anyhow::Result<()> {
    let (_directory, state, catalogue) = state().await?;
    let mut connection = state.connection().await?;
    catalogue.insert(catalogue_project("CORE", "Core held", &source("CORE")));
    create_project::execute(
        &project_request("GTL", "GTL")?,
        catalogue.as_ref(),
        &mut connection,
    )
    .await?;

    for request in [
        project_request("GTL", "GTL")?,
        project_request("CORE", "Another title")?,
        project_request("NEW", "Core held")?,
    ] {
        let error = create_project::execute(&request, catalogue.as_ref(), &mut connection)
            .await
            .unwrap_err();
        assert!(
            matches!(error, ProjectCatalogueError::AlreadyExists),
            "{error:?}"
        );
    }

    let settings: Vec<String> =
        sqlx::query_scalar("SELECT project_id FROM git_project_settings ORDER BY project_id")
            .fetch_all(&mut *connection)
            .await?;
    assert_eq!(settings, ["GTL"]);
    Ok(())
}

#[tokio::test]
async fn project_status_changes_the_catalogue_and_previews_change_nothing() -> anyhow::Result<()> {
    let (_directory, state, catalogue) = state().await?;
    let mut connection = state.connection().await?;
    create_project::execute(
        &project_request("GTL", "GTL")?,
        catalogue.as_ref(),
        &mut connection,
    )
    .await?;
    for (initial_status, target_status) in [
        (ProjectStatus::Active, ProjectStatus::Active),
        (ProjectStatus::Active, ProjectStatus::Paused),
        (ProjectStatus::Paused, ProjectStatus::Active),
        (ProjectStatus::Paused, ProjectStatus::Paused),
    ] {
        for mode in [ProjectOperationMode::Preview, ProjectOperationMode::Apply] {
            let mut held = catalogue_project("GTL", "GTL", &source("GTL"));
            held.status = initial_status;
            catalogue.insert(held);
            let request = SetProjectStatus {
                id: "GTL".try_into()?,
                status: target_status,
                mode,
            };
            let result =
                set_project_status::execute(&request, catalogue.as_ref(), &mut connection).await?;
            let changed = initial_status != target_status;
            assert_eq!(result.target_status, target_status);
            assert_eq!(
                result.outcome,
                if changed {
                    ProjectMutationOutcome::Changed
                } else {
                    ProjectMutationOutcome::Unchanged
                }
            );
            let applied = changed && mode == ProjectOperationMode::Apply;
            let stored =
                get_project::execute(&request.id, catalogue.as_ref(), &mut connection).await?;
            assert_eq!(
                stored.status,
                if applied {
                    target_status
                } else {
                    initial_status
                }
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn project_status_refuses_projects_the_module_keeps_no_settings_for() -> anyhow::Result<()> {
    let (_directory, state, catalogue) = state().await?;
    let mut connection = state.connection().await?;
    catalogue.insert(catalogue_project("CORE", "Core held", &source("CORE")));

    for id in ["CORE", "GONE"] {
        let error = set_project_status::execute(
            &SetProjectStatus {
                id: id.try_into()?,
                status: ProjectStatus::Paused,
                mode: ProjectOperationMode::Apply,
            },
            catalogue.as_ref(),
            &mut connection,
        )
        .await
        .err()
        .unwrap();
        assert!(
            matches!(error, ProjectCatalogueError::NotFound),
            "{error:?}"
        );
    }
    assert_eq!(catalogue.projects()[0].status, ProjectStatus::Active);
    Ok(())
}
