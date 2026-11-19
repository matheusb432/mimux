#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use gtl_application::utils::database::git_catalog_connection;
use mimux_replica_models::{MachineName, ReplicaHlc};

use super::*;

fn name(key: &str) -> RecordName {
    RecordName::try_from_parts(
        GitRecordKind::ProjectSettings.as_str().to_owned(),
        key.to_owned(),
    )
    .unwrap()
}

fn version(hlc: i64) -> ReplicaVersion {
    ReplicaVersion {
        hlc: ReplicaHlc::new(hlc),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    }
}

/// A connection to a database with core's and the git catalog, this box named, and a page
/// applying when `applying`.
async fn connection(applying: bool) -> SqliteConnection {
    let mut connection = git_catalog_connection().await;
    sqlx::query("INSERT INTO local_machine (name) VALUES ('tower')")
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO replica_store (replica_store_id, incarnation, sync_rev, clock_hlc, applying) \
         VALUES (1, 7, 0, 0, ?1)",
    )
    .bind(applying)
    .execute(&mut connection)
    .await
    .unwrap();
    connection
}

async fn apply(
    connection: &mut SqliteConnection,
    key: &str,
    value: Option<&str>,
) -> Result<GitApplied, ReplicaApplyRefusal> {
    RecordKindWrites::apply(
        &GitRecordKinds::new().unwrap(),
        &name(key),
        value
            .map(|json| EncodedRecordValue::new(json.as_bytes().to_vec()))
            .as_ref(),
        Some(&version(5)),
        connection,
    )
    .await
    .unwrap()
}

async fn local_stamps(connection: &mut SqliteConnection) -> Vec<(String, String, bool)> {
    sqlx::query_as(
        "SELECT kind, key, deleted FROM replica_record WHERE version_machine = 'tower' \
         ORDER BY kind, key",
    )
    .fetch_all(connection)
    .await
    .unwrap()
}

const SETTINGS: &str = r#"{"comparison_branch":"develop","favorite":true,
    "excluded_from_push_all":true,
    "tag_patterns":{"default":"release","patterns":{"release":"v{major}.{minor}.{patch}"}}}"#;

#[tokio::test]
async fn local_settings_writes_stamp_their_record() {
    let mut connection = connection(false).await;

    sqlx::query("INSERT INTO git_project_settings (project_id) VALUES ('GT')")
        .execute(&mut connection)
        .await
        .unwrap();
    sqlx::query("UPDATE git_project_settings SET favorite = 1")
        .execute(&mut connection)
        .await
        .unwrap();

    assert_eq!(
        local_stamps(&mut connection).await,
        [("git.project_settings".to_owned(), "GT".to_owned(), false)]
    );
    assert_eq!(
        RecordKindReads::live_records(&GitRecordKinds::new().unwrap(), &mut connection)
            .await
            .unwrap(),
        [name("GT")]
    );
}

#[tokio::test]
async fn a_peers_settings_apply_read_back_and_leave_with_its_tombstone() {
    let mut connection = connection(true).await;

    apply(&mut connection, "GT", Some(SETTINGS)).await.unwrap();

    let read = RecordKindReads::read(
        &GitRecordKinds::new().unwrap(),
        &name("GT"),
        &mut connection,
    )
    .await
    .unwrap()
    .unwrap();
    let read: ProjectSettingsRecordValue = decode_record_value(read.as_bytes()).unwrap();
    let expected: ProjectSettingsRecordValue = serde_json::from_str(SETTINGS).unwrap();
    assert_eq!(read, expected);
    assert_eq!(local_stamps(&mut connection).await, Vec::new());

    apply(&mut connection, "GT", None).await.unwrap();
    let held: i64 = sqlx::query_scalar("SELECT count(*) FROM git_project_settings")
        .fetch_one(&mut connection)
        .await
        .unwrap();
    assert_eq!(held, 0);
}

#[tokio::test]
async fn settings_this_box_rejects_refuse_as_invalid() {
    let mut connection = connection(true).await;

    for (key, value) in [
        ("toolong", SETTINGS),
        (
            "GT",
            r#"{"comparison_branch":" ","favorite":false,"excluded_from_push_all":false}"#,
        ),
        (
            "GT",
            r#"{"comparison_branch":"main","favorite":false,"excluded_from_push_all":false,
            "tag_patterns":{"patterns":{}}}"#,
        ),
    ] {
        assert!(
            matches!(
                apply(&mut connection, key, Some(value)).await,
                Err(ReplicaApplyRefusal::Invalid(_))
            ),
            "{key} {value}"
        );
    }
}
