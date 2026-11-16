//! Project and profile schema: identity, colors, membership, positions, and terminal tabs.

use super::*;

#[tokio::test]
async fn project_schema_enforces_identity_metadata_color_and_membership_ownership() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "MUX").await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'MUX', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    for statement in [
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('mux', 'lowercase id', '/projects/lower', 'lower')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('REL', 'relative path', 'projects/rel', 'relative')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name, color) \
         VALUES ('CLR', 'bad color', '/projects/color', 'color', '#ABCDEF')",
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'GHO', 1)",
    ] {
        assert_sql_rejected(&pool, statement).await;
    }

    sqlx::query("DELETE FROM project WHERE project_id = 'MUX'")
        .execute(&pool)
        .await
        .unwrap();
    let membership_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profile_project")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(membership_count, 0);
}

#[tokio::test]
async fn profile_file_filter_defaults_to_profile_projects() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700'), ('personal', 1, '#ef72a8')")
        .execute(&pool)
        .await
        .unwrap();

    let filters: Vec<String> =
        sqlx::query_scalar("SELECT file_filter FROM profile ORDER BY position")
            .fetch_all(&pool)
            .await
            .unwrap();

    assert_eq!(filters, ["profile_projects", "profile_projects"]);
    assert_sql_rejected(
        &pool,
        "UPDATE profile SET file_filter = 'restricted' WHERE name = 'work'",
    )
    .await;
}
#[tokio::test]
async fn profile_project_rejects_an_unknown_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "SHEL").await;

    let error = sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (99, 'SHEL', 0)",
    )
    .execute(&pool)
    .await
    .unwrap_err();

    assert!(matches!(error, sqlx::Error::Database(error) if error.is_foreign_key_violation()));
}

#[tokio::test]
async fn project_terminal_tabs_survive_profile_membership_changes_and_follow_project_lifetime() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    insert_project(&pool, "AAA").await;
    insert_project(&pool, "BET").await;
    sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700'), ('home', 1, '#ef72a8')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'AAA', 0), (2, 'BET', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('AAA', 'shared', 0), ('AAA', 'custom-name', 1), ('BET', 'other', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('AAA', 'shared', 2)",
    )
    .await;
    assert_sql_rejected(
        &pool,
        "INSERT INTO project_terminal_tab (project_id, session_name, position) \
         VALUES ('UNKNOWN', 'foreign-project', 0)",
    )
    .await;

    sqlx::query("DELETE FROM profile_project WHERE profile_id = 1 AND project_id = 'AAA'")
        .execute(&pool)
        .await
        .unwrap();
    let tabs: Vec<(String, String)> = sqlx::query_as(
        "SELECT project_id, session_name FROM project_terminal_tab ORDER BY project_id, session_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tabs,
        [
            ("AAA".to_owned(), "custom-name".to_owned()),
            ("AAA".to_owned(), "shared".to_owned()),
            ("BET".to_owned(), "other".to_owned())
        ]
    );

    sqlx::query("DELETE FROM project WHERE project_id = 'AAA'")
        .execute(&pool)
        .await
        .unwrap();
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT session_name FROM project_terminal_tab")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(remaining, ["other"]);
}

#[tokio::test]
async fn new_profile_projects_start_without_a_color_override() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    insert_project(&pool, "LOM").await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'LOM', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let color: Option<String> = sqlx::query_scalar(
        "SELECT appearance_color_override \
             FROM project WHERE project_id = 'LOM'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(color, None);
}

#[tokio::test]
async fn profile_rejects_duplicate_positions() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        sqlx::query("INSERT INTO profile (name, position, appearance_color) VALUES ('personal', 0, '#ef72a8')")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn profile_project_rejects_duplicate_project_ids_within_one_profile() {
    let directory = tempfile::tempdir().unwrap();
    let pool = migrated_pool(directory.path()).await;
    sqlx::query("INSERT INTO profile (name, position) VALUES ('work', 0)")
        .execute(&pool)
        .await
        .unwrap();
    insert_project(&pool, "SHEL").await;
    sqlx::query(
        "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'SHEL', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    assert!(
        sqlx::query(
            "INSERT INTO profile_project (profile_id, project_id, position) \
         VALUES (1, 'SHEL', 1)",
        )
        .execute(&pool)
        .await
        .is_err()
    );
}
