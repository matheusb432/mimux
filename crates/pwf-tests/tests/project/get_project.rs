use pwf_application::project::{get_project, get_project::*};
use pwf_models::project::ProjectId;
use pwf_wire::project::{GetProject, ProjectStatusFilter};

use crate::support::insert_project;

#[tokio::test]
async fn status_filter_controls_paused_project_visibility() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", true).await;
    let id = ProjectId::try_new("FOO").unwrap();

    let active = get_project::execute(
        GetProject {
            id: id.clone(),
            status: ProjectStatusFilter::ActiveOnly,
        },
        &crate::support::project_store(&pool),
    )
    .await;
    let all = get_project::execute(
        GetProject {
            id,
            status: ProjectStatusFilter::IncludingPaused,
        },
        &crate::support::project_store(&pool),
    )
    .await
    .unwrap();

    assert!(matches!(
        active,
        Err(GetProjectError::ProjectNotFound { .. })
    ));
    assert_eq!(all.status, pwf_models::project::ProjectStatus::Paused);
}
