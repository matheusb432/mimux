use mimux_application::profiles::{
    get_profile::{self, GetProfile, GetProfileError},
    list_profiles::{self, ListProfiles},
};
use mimux_models::{ProfileFileFilter, profiles::appearance::ProfileAppearance};

use crate::application::support::{
    ProfileFixture, ProjectFixture, TestDatabase, profile_id, profile_project_ids, project_id,
};

#[tokio::test]
async fn get_reconstructs_the_profile_with_visible_ordered_projects() {
    let database = TestDatabase::new().await;
    let expected_appearance = ProfileAppearance::candidates().nth(4).unwrap();
    let work_id = database
        .insert_profile(
            ProfileFixture::new("work", 4).with_file_filter(ProfileFileFilter::AllFiles),
        )
        .await;
    for project in [
        ProjectFixture::new("ONE"),
        ProjectFixture::new("TWO"),
        ProjectFixture::new("OFF").paused(),
        ProjectFixture::new("HID"),
    ] {
        database.insert_project(project).await;
    }
    database
        .insert_profile_project(work_id, &project_id("TWO"), Some(0))
        .await;
    database
        .insert_profile_project(work_id, &project_id("OFF"), Some(1))
        .await;
    database
        .insert_profile_project(work_id, &project_id("ONE"), Some(2))
        .await;
    database
        .insert_profile_project(work_id, &project_id("HID"), None)
        .await;
    let mut connection = database.connection().await;

    let profile = get_profile::execute(
        GetProfile {
            profile_id: work_id,
        },
        &mut connection,
    )
    .await
    .unwrap();

    assert_eq!(profile.id(), work_id);
    assert_eq!(profile.name().as_str(), "work");
    assert_eq!(profile.file_filter(), ProfileFileFilter::AllFiles);
    assert_eq!(profile.appearance(), expected_appearance);
    assert_eq!(profile_project_ids(&profile), ["TWO", "ONE"]);
    assert_eq!(profile.project_count(), 4);

    let listed = list_profiles::execute(ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(listed, [profile]);
}

#[tokio::test]
async fn an_unmanaged_member_uses_capacity_even_when_no_projects_are_visible() {
    let database = TestDatabase::new().await;
    let work_id = database
        .insert_profile(ProfileFixture::new("work", 0))
        .await;
    database
        .insert_profile(ProfileFixture::new("empty", 1))
        .await;
    database.insert_project(ProjectFixture::new("OLD")).await;
    database
        .insert_profile_project(work_id, &project_id("OLD"), Some(0))
        .await;
    let mut connection = database.connection().await;
    sqlx::query(
        "UPDATE project SET unmanaged_at = '2026-09-18T00:00:00.000Z' WHERE project_id = 'OLD'",
    )
    .execute(&mut *connection)
    .await
    .unwrap();

    let profile = get_profile::execute(
        GetProfile {
            profile_id: work_id,
        },
        &mut connection,
    )
    .await
    .unwrap();
    assert_eq!(profile.projects(), &[]);
    assert_eq!(profile.project_count(), 1);

    let listed = list_profiles::execute(ListProfiles, &mut connection)
        .await
        .unwrap();
    assert_eq!(listed[0], profile);
    assert_eq!(listed[1].project_count(), 0);
}

#[tokio::test]
async fn get_reports_an_unknown_profile() {
    let database = TestDatabase::new().await;
    let missing_id = profile_id(999);
    let mut connection = database.connection().await;

    let error = get_profile::execute(
        GetProfile {
            profile_id: missing_id,
        },
        &mut connection,
    )
    .await
    .unwrap_err();

    assert!(matches!(error, GetProfileError::NotFound(id) if id == missing_id));
}
