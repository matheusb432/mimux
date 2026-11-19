use pwf_application::project::{select_project, select_project::SelectProjectError};
use pwf_infra::project_store::SqliteProjectStore;
use pwf_wire::project::{ProjectStatusFilter, SelectProject};

use crate::support::insert_project;

async fn select(
    pool: &sqlx::SqlitePool,
    selector: &str,
    status: ProjectStatusFilter,
) -> Result<String, SelectProjectError> {
    select_project::execute(
        SelectProject {
            selector: selector.parse().unwrap(),
            status,
        },
        &SqliteProjectStore::new(pool.clone()),
    )
    .await
    .map(|project| project.id.to_string())
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn selects_by_id_first_then_by_title_ignoring_case(pool: sqlx::SqlitePool) {
    insert_project(&pool, "NOVA", "nova-go", "/work/nova", "/tasks/nova", false).await;
    insert_project(&pool, "MUX", "mimux", "/work/mux", "/tasks/mux", false).await;
    insert_project(&pool, "POD", "mux", "/work/pod", "/tasks/pod", false).await;
    let active = ProjectStatusFilter::ActiveOnly;

    assert_eq!(select(&pool, "nova", active).await.unwrap(), "NOVA");
    assert_eq!(select(&pool, "NoVA-go", active).await.unwrap(), "NOVA");
    assert_eq!(select(&pool, "MIMUX", active).await.unwrap(), "MUX");
    assert_eq!(select(&pool, "mux", active).await.unwrap(), "MUX");
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn not_found_lists_the_eligible_projects_as_id_and_title(pool: sqlx::SqlitePool) {
    insert_project(&pool, "NOVA", "nova-go", "/work/nova", "/tasks/nova", false).await;
    insert_project(&pool, "POD", "podcast", "/work/pod", "/tasks/pod", false).await;
    insert_project(&pool, "OLD", "archive", "/work/old", "/tasks/old", true).await;

    let error = select(&pool, "archive", ProjectStatusFilter::ActiveOnly)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "project not found: \"archive\"; use an ID or name from: NOVA (nova-go), POD (podcast)"
    );
    assert_eq!(
        select(&pool, "archive", ProjectStatusFilter::IncludingPaused)
            .await
            .unwrap(),
        "OLD"
    );
    pool.close().await;
}

#[sqlx::test(migrator = "pwf_infra::database::FIXTURE_MIGRATOR")]
async fn not_found_without_projects_says_none_are_registered(pool: sqlx::SqlitePool) {
    let error = select(&pool, "pwf", ProjectStatusFilter::IncludingPaused)
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "project not found: \"PWF\"; no projects are registered"
    );
    pool.close().await;
}
