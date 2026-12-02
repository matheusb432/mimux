use pwf_application::project::get_projects;

use crate::support::{insert_project, insert_unrelated_invalid_project};

#[tokio::test]
async fn referenced_projects_include_paused_and_skip_missing_ids() {
    let (pool, _directory) = crate::support::migrated_database().await;
    insert_project(&pool, "FOO", "foo", "/work/foo", "/tasks/foo", false).await;
    insert_project(&pool, "AUX", "aux", "/work/aux", "/tasks/aux", true).await;
    insert_unrelated_invalid_project(&pool).await;
    let ids = ["FOO", "AUX", "MISS", "FOO"]
        .map(|id| id.parse().unwrap())
        .into();
    let projects = get_projects::execute(&ids, &crate::support::project_store(&pool))
        .await
        .unwrap();
    assert_eq!(
        projects
            .iter()
            .map(|project| project.id.as_ref())
            .collect::<Vec<_>>(),
        ["AUX", "FOO"]
    );
    assert_eq!(
        projects[0].status,
        pwf_models::project::ProjectStatus::Paused
    );
    assert_eq!(
        get_projects::execute(
            &std::collections::BTreeSet::new(),
            &crate::support::project_store(&pool)
        )
        .await
        .unwrap(),
        Vec::<pwf_models::project::Project>::new()
    );
}
