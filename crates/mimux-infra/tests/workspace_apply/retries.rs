//! Records that wait on the clock or fail to decode, and parked records applied on a retry.

use super::*;

async fn parked_reasons(database: &Database) -> Vec<(String, String)> {
    sqlx::query_as("SELECT kind, reason FROM workspace_parked ORDER BY kind")
        .fetch_all(&database.pool)
        .await
        .unwrap()
}

async fn retry(database: &Database, now_unix_millis: i64) -> usize {
    retry_parked_workspace_records::execute(
        RetryParkedWorkspaceRecords { now_unix_millis },
        &database.db,
    )
    .await
    .unwrap()
    .applied
    .len()
}

/// A record whose version runs further ahead than a clock may, or that this build cannot read,
/// waits parked alone; the rest of its page, such as a revocation, applies.
#[tokio::test]
async fn a_record_ahead_of_the_clock_or_unreadable_waits_alone_while_its_page_applies() {
    let database = database().await;
    let ahead = WorkspaceVersion {
        hlc: WorkspaceHlc::default().tick(NOW + 10 * 60 * 1000),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    };
    let unread = UnreadWorkspaceRecord {
        record: EncodedWorkspaceRecord {
            kind: "terminal_theme".to_owned(),
            key: "dusk".to_owned(),
            version: version(2),
            encoded: vec![1, 2, 3],
        },
        reason: "a newer Mimux sent it".to_owned(),
    };
    let records = vec![
        project_record(1, "ALP", 1, false),
        record(
            2,
            WorkspaceRecordId::Project(project_id("BET")),
            ahead,
            Some(WorkspaceRecordValue::Project(Box::new(project_value(
                "bet", false,
            )))),
        ),
    ];
    let applied = apply_workspace_records::execute(
        ApplyWorkspaceRecords {
            peer: MachineName::try_new("gus".to_owned()).unwrap(),
            incarnation: WorkspaceStoreIncarnation::new(9),
            page: WorkspaceRecordPage::try_new(records, WorkspaceSyncRevision::new(3)).unwrap(),
            unread: vec![unread],
            caught_up: true,
            now_unix_millis: NOW,
        },
        &database.db,
    )
    .await
    .unwrap();

    assert_eq!(applied.applied.len(), 1, "{applied:?}");
    assert!(matches!(
        applied.parked.as_slice(),
        [(
            WorkspaceRecordId::Project(_),
            WorkspaceApplyRefusal::ClockAhead
        )]
    ));
    let reasons = parked_reasons(&database).await;
    assert_eq!(
        reasons
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["project", "terminal_theme"]
    );
    let clock: i64 = sqlx::query_scalar("SELECT clock_hlc FROM workspace_store")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert!(
        clock < WorkspaceHlc::default().tick(NOW + 60 * 1000).get(),
        "the clock stays near now"
    );

    assert_eq!(
        retry(&database, NOW).await,
        0,
        "the clock has not caught up"
    );
    assert_eq!(retry(&database, NOW + 11 * 60 * 1000).await, 1);
    assert_eq!(
        parked_reasons(&database)
            .await
            .into_iter()
            .map(|(kind, _)| kind)
            .collect::<Vec<_>>(),
        ["terminal_theme"],
        "an unreadable record waits for an upgrade"
    );
}

/// A record parked for a reference applies once a change here makes the reference, without
/// waiting for the peer's next page.
#[tokio::test]
async fn a_parked_record_applies_on_a_retry_after_a_change_here() {
    let database = database().await;
    let work = shared_id(
        &database,
        "SELECT shared_id FROM profile WHERE name = 'work'",
    )
    .await;
    let parked = apply(
        &database,
        vec![record(
            1,
            WorkspaceRecordId::ProfileProjects(work),
            version(1),
            Some(WorkspaceRecordValue::ProfileProjects(
                ProfileProjectsValue {
                    shown: vec![project_id("ZET")],
                    paused: Vec::new(),
                },
            )),
        )],
    )
    .await;
    assert_eq!(parked.parked.len(), 1);
    assert_eq!(retry(&database, NOW).await, 0);

    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ZET', 'Zeta', '/projects/zeta', 'zeta')",
    )
    .execute(&database.pool)
    .await
    .unwrap();

    assert_eq!(retry(&database, NOW).await, 1);
    assert_eq!(memberships(&database).await, [("ZET".to_owned(), Some(0))]);
    assert_eq!(parked_reasons(&database).await, Vec::new());
}
