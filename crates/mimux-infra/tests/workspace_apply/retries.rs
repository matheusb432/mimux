//! Records that wait on the clock or fail to decode, and parked records applied on a retry.

use super::*;

async fn parked_reasons(database: &Database) -> Vec<(String, String)> {
    sqlx::query_as("SELECT kind, reason FROM replica_parked ORDER BY kind")
        .fetch_all(&database.pool)
        .await
        .unwrap()
}

async fn retry(database: &Database, now: ReplicaWallTime) -> usize {
    retry_parked_replica_records::execute(
        RetryParkedReplicaRecords { now },
        &database.db,
        &kinds(&database.db),
    )
    .await
    .unwrap()
    .applied
    .len()
}

/// A record whose version runs further ahead than a clock may, or of a kind this build does not
/// know,
/// waits parked alone; the rest of its page, such as a revocation, applies.
#[tokio::test]
async fn a_record_ahead_of_the_clock_or_unreadable_waits_alone_while_its_page_applies() {
    let database = database().await;
    let ahead = ReplicaVersion {
        hlc: ReplicaHlc::default().tick(after_now(10 * 60 * 1000)),
        machine: MachineName::try_new("gus".to_owned()).unwrap(),
    };
    let unknown = RecordEnvelope {
        name: RecordName::try_from_parts("tasks.task".to_owned(), "MUX-0001".to_owned()).unwrap(),
        version: version(2),
        sync_rev: ReplicaSyncRevision::new(3),
        value: Some(EncodedRecordValue::new(vec![1, 2, 3])),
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
    let mut envelopes = core_envelopes(&records).unwrap();
    envelopes.push(unknown);
    let applied = apply_envelopes(&database, envelopes, ReplicaSyncRevision::new(3), true).await;

    assert_eq!(applied.applied.len(), 1, "{applied:?}");
    assert!(matches!(
        applied.parked.as_slice(),
        [(
            WorkspaceRecordId::Project(_),
            ReplicaApplyRefusal::ClockAhead
        )]
    ));
    let reasons = parked_reasons(&database).await;
    assert_eq!(
        reasons
            .iter()
            .map(|(kind, _)| kind.as_str())
            .collect::<Vec<_>>(),
        ["core.project", "tasks.task"]
    );
    let clock: i64 = sqlx::query_scalar("SELECT clock_hlc FROM replica_store")
        .fetch_one(&database.pool)
        .await
        .unwrap();
    assert!(
        clock < ReplicaHlc::default().tick(after_now(60 * 1000)).get(),
        "the clock stays near now"
    );

    assert_eq!(
        retry(&database, NOW).await,
        0,
        "the clock has not caught up"
    );
    assert_eq!(retry(&database, after_now(11 * 60 * 1000)).await, 1);
    assert_eq!(
        parked_reasons(&database)
            .await
            .into_iter()
            .map(|(kind, _)| kind)
            .collect::<Vec<_>>(),
        ["tasks.task"],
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
