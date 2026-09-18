use mimux_application::profiles::create_profile::{self, CreateProfile, CreateProfileError};
use mimux_models::{ProfileFileFilter, ProfileId, profiles::appearance::ProfileAppearance};
use sqlx::QueryBuilder;

use crate::application::support::{ProfileFixture, TestDatabase, profile_name};

async fn create(database: &TestDatabase, name: &str) -> Result<ProfileId, CreateProfileError> {
    let mut connection = database.connection().await;
    create_profile::execute(
        CreateProfile {
            profile_name: profile_name(name),
        },
        &mut connection,
    )
    .await
}

async fn insert_every_profile_appearance(database: &TestDatabase) -> usize {
    const ROWS_PER_INSERT: usize = 1_000;

    let appearances = ProfileAppearance::candidates().collect::<Vec<_>>();
    for (batch, chunk) in appearances.chunks(ROWS_PER_INSERT).enumerate() {
        let position_start = batch * ROWS_PER_INSERT;
        let mut query = QueryBuilder::new(
            "INSERT INTO profile (name, position, appearance_icon, appearance_color) ",
        );
        query.push_values(chunk.iter().enumerate(), |mut row, (offset, appearance)| {
            let position = position_start + offset;
            row.push_bind(format!("profile-{position}"))
                .push_bind(i64::try_from(position).unwrap())
                .push_bind(appearance.icon().as_str())
                .push_bind(appearance.color().rgb().to_string());
        });
        query.build().execute(database.pool()).await.unwrap();
    }
    appearances.len()
}

#[tokio::test]
async fn create_appends_empty_profiles_with_distinct_candidate_appearances() {
    let database = TestDatabase::new().await;

    let work_id = create(&database, "work").await.unwrap();
    let personal_id = create(&database, "personal").await.unwrap();

    let stored = sqlx::query_as::<_, (i64, String, i64, String, String, String)>(
        "SELECT profile_id, name, position, file_filter, appearance_icon, appearance_color \
         FROM profile ORDER BY position",
    )
    .fetch_all(database.pool())
    .await
    .unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].0, *work_id.as_ref());
    assert_eq!(stored[0].1, "work");
    assert_eq!(stored[0].2, 0);
    assert_eq!(stored[0].3, ProfileFileFilter::ProfileProjects.as_str());
    assert_eq!(stored[1].0, *personal_id.as_ref());
    assert_eq!(stored[1].1, "personal");
    assert_eq!(stored[1].2, 1);
    assert_eq!(stored[1].3, ProfileFileFilter::ProfileProjects.as_str());

    let expected = ProfileAppearance::candidates().take(2).collect::<Vec<_>>();
    let actual = stored
        .iter()
        .map(|row| ProfileAppearance::try_new(&row.4, &row.5).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);

    let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile_project")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(membership_count, 0);
}

#[tokio::test]
async fn create_reports_a_normalized_duplicate_without_writing() {
    let database = TestDatabase::new().await;
    create(&database, "work").await.unwrap();

    let error = create(&database, " work ").await.unwrap_err();

    assert!(matches!(
        error,
        CreateProfileError::AlreadyExists(name) if name == profile_name("work")
    ));
    let stored_names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM profile ORDER BY position")
            .fetch_all(database.pool())
            .await
            .unwrap();
    assert_eq!(stored_names, ["work"]);
}

#[tokio::test]
async fn create_selects_the_first_available_appearance() {
    let database = TestDatabase::new().await;
    let appearances = ProfileAppearance::candidates().take(3).collect::<Vec<_>>();
    database
        .insert_profile(ProfileFixture::new("first", 0))
        .await;
    database
        .insert_profile(ProfileFixture::new("third", 2))
        .await;

    let created_id = create(&database, "second").await.unwrap();

    let (icon, color): (String, String) = sqlx::query_as(
        "SELECT appearance_icon, appearance_color FROM profile WHERE profile_id = ?1",
    )
    .bind(created_id.as_ref())
    .fetch_one(database.pool())
    .await
    .unwrap();
    assert_eq!(
        ProfileAppearance::try_new(&icon, &color).unwrap(),
        appearances[1]
    );
}

#[tokio::test]
async fn create_reports_exhausted_appearances_without_writing() {
    let database = TestDatabase::new().await;
    let appearance_count = insert_every_profile_appearance(&database).await;

    let error = create(&database, "overflow").await.unwrap_err();

    assert!(matches!(error, CreateProfileError::AppearancesExhausted));
    let profile_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile")
        .fetch_one(database.pool())
        .await
        .unwrap();
    assert_eq!(usize::try_from(profile_count).unwrap(), appearance_count);
}
