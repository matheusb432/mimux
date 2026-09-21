use mimux_application::profiles::{
    add_profile_projects::{self, AddProfileProjects, AddProfileProjectsError},
    get_profile::{self, GetProfile},
};
use mimux_models::{Profile, ProfileId, ProjectId};

use crate::application::support::{
    ProfileFixture, ProjectFixture, TestDatabase, numbered_project_ids, profile_project_ids,
};

async fn insert_projects(database: &TestDatabase, project_ids: &[ProjectId]) {
    for project_id in project_ids {
        database
            .insert_project(ProjectFixture::new(project_id.as_ref()))
            .await;
    }
}

async fn add(
    database: &TestDatabase,
    profile_id: ProfileId,
    project_ids: Vec<ProjectId>,
) -> Result<(), AddProfileProjectsError> {
    let mut connection = database.connection().await;
    add_profile_projects::execute(
        AddProfileProjects {
            profile_id,
            project_ids,
        },
        &mut connection,
    )
    .await
}

async fn get(database: &TestDatabase, profile_id: ProfileId) -> Profile {
    let mut connection = database.connection().await;
    get_profile::execute(GetProfile { profile_id }, &mut connection)
        .await
        .unwrap()
}

#[tokio::test]
async fn add_accepts_thirty_projects_and_rejects_the_next_membership() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    let project_ids = numbered_project_ids(31);
    insert_projects(&database, &project_ids).await;

    add(&database, profile_id, project_ids[..30].to_vec())
        .await
        .unwrap();
    let error = add(&database, profile_id, vec![project_ids[30].clone()])
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        AddProfileProjectsError::ProjectLimitReached
    ));
    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await).len(),
        30
    );
}

#[tokio::test]
async fn add_rolls_back_the_whole_batch_when_it_would_cross_the_limit() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    let project_ids = numbered_project_ids(31);
    insert_projects(&database, &project_ids).await;
    add(&database, profile_id, project_ids[..29].to_vec())
        .await
        .unwrap();

    let error = add(&database, profile_id, project_ids[29..].to_vec())
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        AddProfileProjectsError::ProjectLimitReached
    ));
    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await).len(),
        29
    );
}
