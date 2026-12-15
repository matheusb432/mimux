//! Adopting a peer's workspace and adding the other box's devices, with and without a rehearsal.

use super::*;

async fn all_records(database: &Database) -> Vec<RecordEnvelope> {
    let through = get_replica_store::execute(GetReplicaStore, &database.db)
        .await
        .unwrap()
        .sync_rev;
    let kinds = kinds(&database.db);
    let mut records = Vec::new();
    let mut after = ReplicaSyncRevision::default();
    while after < through {
        let page = list_replica_records::execute(
            ListReplicaRecords { after, through },
            &database.db,
            &kinds,
        )
        .await
        .unwrap();
        after = page.through();
        records.extend(page.into_records());
    }
    records
}

#[derive(Debug)]
struct Adopted {
    refused: Vec<(WorkspaceRecordId, ReplicaApplyRefusal)>,
    committed: bool,
}

async fn adopt(copy: &Database, source: &Database, rehearse: bool) -> Adopted {
    let adopted = adopt_replica_records::execute(
        AdoptReplicaRecords {
            peer: MachineName::try_new("tower".to_owned()).unwrap(),
            peer_records: all_records(source).await,
            held_records: all_records(copy).await,
            rehearse,
            now: NOW,
        },
        &copy.db,
        &kinds(&copy.db),
    )
    .await
    .unwrap();
    Adopted {
        refused: adopted
            .refused
            .into_iter()
            .map(|(name, refusal)| (core_id(&name), refusal))
            .collect(),
        committed: adopted.committed,
    }
}

/// Adds `devices` as the other box's union records, returning the refusals and whether they
/// stand.
async fn add_devices(
    database: &Database,
    devices: Vec<(PairedDeviceId, PairedDeviceValue)>,
    rehearse: bool,
) -> Adopted {
    let records: Vec<WorkspaceRecord> = devices
        .into_iter()
        .map(|(device, value)| {
            record(
                1,
                WorkspaceRecordId::PairedDevice(device),
                version(1),
                Some(WorkspaceRecordValue::PairedDevice(value)),
            )
        })
        .collect();
    let added = add_union_records::execute(
        AddUnionRecords {
            records: core_envelopes(&records).unwrap(),
            rehearse,
        },
        &database.db,
        &kinds(&database.db),
    )
    .await
    .unwrap();
    Adopted {
        refused: added
            .refused
            .into_iter()
            .map(|(name, refusal)| (core_id(&name), refusal))
            .collect(),
        committed: added.committed,
    }
}

async fn text(database: &Database, statement: &'static str) -> String {
    sqlx::query_scalar(statement)
        .fetch_one(&database.pool)
        .await
        .unwrap()
}

const COPY_STATE: &str = "SELECT \
    (SELECT group_concat(name, ' ') FROM (SELECT name FROM profile ORDER BY position)) || ' | ' || \
    (SELECT group_concat(project_id, ' ') FROM (SELECT project_id FROM project ORDER BY 1)) || \
    ' | ' || (SELECT ifnull(group_concat(project_id || ':' || host || ':' || session_name, ' '), '') \
        FROM project_terminal_tab) || ' | ' || \
    (SELECT group_concat(label, ' ') FROM (SELECT label FROM paired_device ORDER BY label))";

/// The copy deletes what the source lacks but its devices, takes every source record, keeps the
/// row IDs of the records both hold, and moves a tab between projects without a clash.
#[tokio::test]
async fn adopting_makes_this_box_a_copy_of_the_peers_workspace_but_for_its_devices() {
    let source = database_named(
        "tower",
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')",
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha'), \
                    ('BET', 'Beta', '/projects/beta', 'beta')",
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES ('BET', 'gus', 'shared', 0)",
            "INSERT INTO profile_project (profile_id, project_id, position) \
             SELECT profile_id, 'ALP', 0 FROM profile",
            "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
             VALUES (lower(hex(randomblob(16))), randomblob(32), 'Phone', 'https://tower.example', 1)",
        ],
    )
    .await;
    let copy = database_named(
        "gus",
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('solo', 0, '#405060')",
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 1, '#102030')",
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES ('ALP', 'Alpha', '/projects/alpha', 'alpha'), \
                    ('BET', 'Beta', '/projects/beta', 'beta'), \
                    ('LOC', 'Local', '/projects/local', 'local')",
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES ('ALP', 'gus', 'shared', 0), ('LOC', 'gus', 'local', 0)",
            "INSERT INTO profile_project (profile_id, project_id, position) \
             SELECT profile_id, 'LOC', 0 FROM profile WHERE name = 'work'",
            "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
             VALUES (lower(hex(randomblob(16))), randomblob(32), 'Tablet', 'https://gus.example', 1)",
        ],
    )
    .await;
    let work_row: i64 = sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = 'work'")
        .fetch_one(&copy.pool)
        .await
        .unwrap();
    let before = text(&copy, COPY_STATE).await;

    let rehearsal = adopt(&copy, &source, true).await;
    assert!(!rehearsal.committed);
    assert_eq!(rehearsal.refused, Vec::new());
    assert_eq!(
        text(&copy, COPY_STATE).await,
        before,
        "a rehearsal changes nothing"
    );

    let adopted = adopt(&copy, &source, false).await;
    assert!(adopted.committed, "{:?}", adopted.refused);
    assert_eq!(
        text(&copy, COPY_STATE).await,
        "work | ALP BET | BET:gus:shared | Phone Tablet"
    );
    let (row, shared): (i64, String) =
        sqlx::query_as("SELECT profile_id, shared_id FROM profile WHERE name = 'work'")
            .fetch_one(&copy.pool)
            .await
            .unwrap();
    assert_eq!(row, work_row, "the profile both hold keeps its row here");
    assert_eq!(
        shared,
        text(&source, "SELECT shared_id FROM profile WHERE name = 'work'").await
    );
    assert_eq!(
        text(
            &copy,
            "SELECT ifnull(group_concat(project_id), '') FROM profile_project"
        )
        .await,
        "ALP"
    );
    let (deleted, machine): (bool, String) = sqlx::query_as(
        "SELECT deleted, version_machine FROM replica_record \
         WHERE kind = 'core.project' AND key = 'LOC'",
    )
    .fetch_one(&copy.pool)
    .await
    .unwrap();
    assert_eq!((deleted, machine.as_str()), (true, "gus"));
    let peers: i64 = sqlx::query_scalar("SELECT count(*) FROM replica_peer")
        .fetch_one(&copy.pool)
        .await
        .unwrap();
    assert_eq!(peers, 1);
}

#[tokio::test]
async fn an_adoption_that_refuses_a_record_changes_nothing_and_joins_no_peer() {
    let source = database_named(
        "tower",
        &["INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')"],
    )
    .await;
    let copy = database_named(
        "gus",
        &[
            "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#102030')",
            "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
             VALUES ('LOC', 'Local', '/projects/local', 'local')",
        ],
    )
    .await;
    sqlx::raw_sql(
        "CREATE TRIGGER refuse_profile_write BEFORE UPDATE OF name ON profile \
         BEGIN SELECT RAISE(ABORT, 'refused for the test'); END",
    )
    .execute(&copy.pool)
    .await
    .unwrap();
    let before = text(&copy, COPY_STATE).await;

    let adopted = adopt(&copy, &source, false).await;

    assert!(!adopted.committed);
    assert!(
        matches!(
            adopted.refused.as_slice(),
            [(WorkspaceRecordId::Profile(_), ReplicaApplyRefusal::Invalid(reason))]
                if reason.contains("refused for the test")
        ),
        "{:?}",
        adopted.refused
    );
    assert_eq!(text(&copy, COPY_STATE).await, before);
    let peers: i64 = sqlx::query_scalar("SELECT count(*) FROM replica_peer")
        .fetch_one(&copy.pool)
        .await
        .unwrap();
    assert_eq!(peers, 0);
}

#[tokio::test]
async fn a_replicated_remote_http_pairing_can_be_revoked_but_cannot_authenticate() {
    use mimux_application::connections::{authenticate, list_devices, revoke_device};

    let database = database().await;
    let device = |byte: u8, origin: &str| {
        (
            PairedDeviceId::parse(format!("{byte:02x}").repeat(16)).unwrap(),
            PairedDeviceValue {
                credential_hash: [byte; 32],
                label: format!("Phone {byte}"),
                origin: origin.to_owned(),
                created_at: i64::from(byte),
            },
        )
    };
    let added = add_devices(
        &database,
        vec![
            device(1, "http://192.168.1.20:7682"),
            device(2, "https://desk.example"),
            device(3, "http://127.0.0.1:7681"),
        ],
        false,
    )
    .await;
    assert!(added.committed, "{added:?}");
    let devices = list_devices::execute(list_devices::ListDevices, &database.pool)
        .await
        .unwrap();
    assert_eq!(devices.len(), 3);
    assert_eq!(devices[0].origin.as_str(), "http://192.168.1.20:7682");
    for (byte, allowed) in [(1, false), (2, true), (3, true)] {
        let authenticated = authenticate::execute([byte; 32], &database.pool)
            .await
            .unwrap();
        assert_eq!(authenticated.is_some(), allowed, "device {byte}");
    }
    revoke_device::execute(devices[0].id.clone(), &database.pool)
        .await
        .unwrap();
    let remaining = list_devices::execute(list_devices::ListDevices, &database.pool)
        .await
        .unwrap();
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|device| device.id != devices[0].id));
}

#[tokio::test]
async fn adding_the_other_boxs_devices_stamps_them_here_and_a_rehearsal_writes_nothing() {
    let database = database().await;
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (?1, ?2, 'Phone', 'https://tower.example', 1)",
    )
    .bind("aa".repeat(16))
    .bind(vec![7_u8; 32])
    .execute(&database.pool)
    .await
    .unwrap();
    let device = |byte: &str, hash: u8, label: &str| {
        (
            PairedDeviceId::parse(byte.repeat(16)).unwrap(),
            PairedDeviceValue {
                credential_hash: [hash; 32],
                label: label.to_owned(),
                origin: "https://gus.example".to_owned(),
                created_at: 1,
            },
        )
    };
    let devices = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT group_concat(label, ' ') FROM (SELECT label FROM paired_device ORDER BY label)",
        )
        .fetch_one(&database.pool)
        .await
        .unwrap()
    };

    let rehearsal = add_devices(
        &database,
        vec![device("bb", 8, "Tablet"), device("cc", 7, "Copy")],
        true,
    )
    .await;
    assert!(!rehearsal.committed);
    assert!(matches!(
        rehearsal.refused.as_slice(),
        [(
            WorkspaceRecordId::PairedDevice(_),
            ReplicaApplyRefusal::Clash(_)
        )]
    ));
    assert_eq!(devices().await, "Phone");

    let added = add_devices(&database, vec![device("bb", 8, "Tablet")], false).await;
    assert!(added.committed);
    assert_eq!(devices().await, "Phone Tablet");
    let machine: String = sqlx::query_scalar(
        "SELECT version_machine FROM replica_record WHERE kind = 'core.paired_device' AND key = ?1",
    )
    .bind("bb".repeat(16))
    .fetch_one(&database.pool)
    .await
    .unwrap();
    assert_eq!(machine, "tower", "this box stamps the device it added");
}
