use mimux_application::profiles::{
    get_profile::{self, GetProfile},
    update_profile::{self, ProfileProjectsUpdate, UpdateProfile, UpdateProfileError},
};
use mimux_models::{Profile, ProfileId};

use crate::application::support::{
    ProfileFixture, ProjectFixture, TestDatabase, numbered_project_ids, profile_id,
    profile_project_ids, project_id,
};

fn projects_update(observed: &[&str], replacement: &[&str]) -> ProfileProjectsUpdate {
    ProfileProjectsUpdate::try_new(
        observed.iter().map(|value| project_id(value)).collect(),
        replacement.iter().map(|value| project_id(value)).collect(),
    )
    .unwrap()
}

async fn get(database: &TestDatabase, profile_id: ProfileId) -> Profile {
    let mut connection = database.connection().await;
    get_profile::execute(GetProfile { profile_id }, &mut connection)
        .await
        .unwrap()
}

async fn insert_projects(database: &TestDatabase, project_ids: &[&str]) {
    for project_id in project_ids {
        database
            .insert_project(ProjectFixture::new(project_id))
            .await;
    }
}

async fn update(
    database: &TestDatabase,
    profile_id: ProfileId,
    observed: &[&str],
    replacement: &[&str],
) -> Result<(), UpdateProfileError> {
    let mut connection = database.connection().await;
    update_profile::execute(
        UpdateProfile {
            profile_id,
            name: None,
            projects: Some(projects_update(observed, replacement)),
        },
        &mut connection,
    )
    .await
}

#[tokio::test]
async fn update_replaces_order_idempotently_and_preserves_retained_memberships() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    insert_projects(&database, &["ONE", "TWO", "TRI"]).await;
    database
        .insert_profile_projects(
            profile_id,
            &[project_id("ONE"), project_id("TWO"), project_id("TRI")],
        )
        .await;
    let membership_id_before: i64 = sqlx::query_scalar(
        "SELECT profile_project_id FROM profile_project \
         WHERE profile_id = ?1 AND project_id = 'TWO'",
    )
    .bind(profile_id.as_ref())
    .fetch_one(database.pool())
    .await
    .unwrap();

    update(
        &database,
        profile_id,
        &["ONE", "TWO", "TRI"],
        &["TRI", "TWO"],
    )
    .await
    .unwrap();
    update(
        &database,
        profile_id,
        &["ONE", "TWO", "TRI"],
        &["TRI", "TWO"],
    )
    .await
    .unwrap();

    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await),
        ["TRI", "TWO"]
    );
    let membership_id_after: i64 = sqlx::query_scalar(
        "SELECT profile_project_id FROM profile_project \
         WHERE profile_id = ?1 AND project_id = 'TWO'",
    )
    .bind(profile_id.as_ref())
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(membership_id_after, membership_id_before);
}

#[tokio::test]
async fn update_rejects_a_stale_observation_without_writing() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    insert_projects(&database, &["ONE", "TWO"]).await;
    database
        .insert_profile_projects(profile_id, &[project_id("ONE"), project_id("TWO")])
        .await;

    let error = update(&database, profile_id, &["ONE"], &["TWO"])
        .await
        .unwrap_err();

    assert!(matches!(error, UpdateProfileError::ProjectsConflict));
    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await),
        ["ONE", "TWO"]
    );
}

#[tokio::test]
async fn update_reports_an_unknown_profile_without_writing() {
    let database = TestDatabase::new().await;
    let missing_id = profile_id(999);

    let error = update(&database, missing_id, &[], &[]).await.unwrap_err();

    assert!(matches!(
        error,
        UpdateProfileError::ProfileNotFound(profile_id) if profile_id == missing_id
    ));
    let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile_project")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(membership_count, 0);
}

#[tokio::test]
async fn update_rejects_missing_and_paused_projects_without_partial_writes() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    insert_projects(&database, &["ONE", "TWO"]).await;
    database
        .insert_project(ProjectFixture::new("OFF").paused())
        .await;
    database
        .insert_profile_projects(profile_id, &[project_id("ONE")])
        .await;

    for unavailable_id in ["MISS", "OFF"] {
        let error = update(&database, profile_id, &["ONE"], &["TWO", unavailable_id])
            .await
            .unwrap_err();

        assert!(matches!(
            error,
            UpdateProfileError::ProjectNotFound(project_id)
                if project_id == self::project_id(unavailable_id)
        ));
        assert_eq!(
            profile_project_ids(&get(&database, profile_id).await),
            ["ONE"]
        );
    }
}

#[tokio::test]
async fn update_can_clear_every_project_membership() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    insert_projects(&database, &["ONE", "TWO"]).await;
    database
        .insert_profile_projects(profile_id, &[project_id("ONE"), project_id("TWO")])
        .await;

    update(&database, profile_id, &["ONE", "TWO"], &[])
        .await
        .unwrap();

    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await),
        Vec::<&str>::new()
    );
    let membership_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM profile_project WHERE profile_id = ?1")
            .bind(profile_id.as_ref())
            .fetch_one(database.pool())
            .await
            .unwrap();
    assert_eq!(membership_count, 0);
}

#[tokio::test]
async fn update_rejects_an_added_thirty_first_project_without_writing() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    let project_ids = numbered_project_ids(31);
    for project_id in &project_ids {
        database
            .insert_project(ProjectFixture::new(project_id.as_ref()))
            .await;
    }
    database
        .insert_profile_projects(profile_id, &project_ids[..30])
        .await;
    let projects =
        ProfileProjectsUpdate::try_new(project_ids[..30].to_vec(), project_ids[..31].to_vec())
            .unwrap();

    let mut connection = database.connection().await;
    let error = update_profile::execute(
        UpdateProfile {
            profile_id,
            name: None,
            projects: Some(projects),
        },
        &mut connection,
    )
    .await
    .unwrap_err();

    assert!(matches!(error, UpdateProfileError::ProjectLimitReached));
    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await),
        project_ids[..30]
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn update_can_remove_from_a_profile_created_above_the_limit() {
    let database = TestDatabase::new().await;
    let profile_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    let project_ids = numbered_project_ids(31);
    for project_id in &project_ids {
        database
            .insert_project(ProjectFixture::new(project_id.as_ref()))
            .await;
    }
    database
        .insert_profile_projects(profile_id, &project_ids)
        .await;
    let projects =
        ProfileProjectsUpdate::try_new(project_ids.clone(), project_ids[..30].to_vec()).unwrap();

    let mut connection = database.connection().await;
    update_profile::execute(
        UpdateProfile {
            profile_id,
            name: None,
            projects: Some(projects),
        },
        &mut connection,
    )
    .await
    .unwrap();

    assert_eq!(
        profile_project_ids(&get(&database, profile_id).await),
        project_ids[..30]
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>()
    );
}
