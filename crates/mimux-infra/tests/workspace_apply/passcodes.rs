//! A device's passcode waits for its device, replaces or clears the one held here, and goes with
//! its device.

use super::*;

fn device() -> PairedDeviceId {
    PairedDeviceId::parse("ab".repeat(16)).unwrap()
}

fn device_record(sync_rev: u64, offset: i64) -> WorkspaceRecord {
    record(
        sync_rev,
        WorkspaceRecordId::PairedDevice(device()),
        version(offset),
        Some(WorkspaceRecordValue::PairedDevice(PairedDeviceValue {
            credential_hash: [7; 32],
            label: "Phone".to_owned(),
            origin: "https://tower.example".to_owned(),
            created_at: 1,
        })),
    )
}

fn passcode_record(
    sync_rev: u64,
    offset: i64,
    secrets: Option<PairedDevicePasscodeSecretsValue>,
) -> WorkspaceRecord {
    record(
        sync_rev,
        WorkspaceRecordId::PairedDevicePasscode(device()),
        version(offset),
        Some(WorkspaceRecordValue::PairedDevicePasscode(
            PairedDevicePasscodeValue {
                secrets,
                changed_at: offset,
            },
        )),
    )
}

fn secrets(byte: u8) -> PairedDevicePasscodeSecretsValue {
    PairedDevicePasscodeSecretsValue {
        passcode_salt: [byte; 16],
        passcode_hash: [byte; 32],
        unlock_key: [byte; 32],
    }
}

async fn held_passcode(database: &Database) -> Option<(Option<Vec<u8>>, i64)> {
    sqlx::query_as("SELECT unlock_key, changed_at FROM paired_device_passcode WHERE device_id = ?1")
        .bind(device().as_str())
        .fetch_optional(&database.pool)
        .await
        .unwrap()
}

fn passcode_changes(applied: &Applied) -> Vec<Option<PairedDeviceId>> {
    applied
        .applied
        .iter()
        .filter(|(kind, _)| *kind == WorkspaceRecordKind::PairedDevicePasscode)
        .map(|(_, effects)| effects.device_passcode_changed.clone())
        .collect()
}

#[tokio::test]
async fn a_passcode_waits_for_its_device_then_ends_its_sessions_as_it_applies() {
    let database = database().await;

    let parked = apply(&database, vec![passcode_record(1, 1, Some(secrets(3)))]).await;
    assert!(matches!(
        parked.parked.as_slice(),
        [(
            WorkspaceRecordId::PairedDevicePasscode(_),
            ReplicaApplyRefusal::MissingReference(_)
        )]
    ));
    assert_eq!(held_passcode(&database).await, None);

    let applied = apply(&database, vec![device_record(2, 2)]).await;
    assert_eq!(applied.parked, Vec::new());
    assert_eq!(passcode_changes(&applied), [Some(device())]);
    assert_eq!(held_passcode(&database).await, Some((Some(vec![3; 32]), 1)));
}

#[tokio::test]
async fn a_cleared_passcode_replaces_a_set_one_and_keeps_when_it_was_cleared() {
    let database = database().await;
    apply(
        &database,
        vec![device_record(1, 1), passcode_record(2, 2, Some(secrets(3)))],
    )
    .await;

    let cleared = apply(&database, vec![passcode_record(3, 3, None)]).await;

    assert_eq!(passcode_changes(&cleared), [Some(device())]);
    assert_eq!(held_passcode(&database).await, Some((None, 3)));
}

#[tokio::test]
async fn a_passcode_goes_with_its_device_or_with_its_own_tombstone() {
    let database = database().await;
    apply(
        &database,
        vec![device_record(1, 1), passcode_record(2, 2, Some(secrets(3)))],
    )
    .await;

    let removed = apply(
        &database,
        vec![record(
            3,
            WorkspaceRecordId::PairedDevicePasscode(device()),
            version(3),
            None,
        )],
    )
    .await;
    assert_eq!(passcode_changes(&removed), [Some(device())]);
    assert_eq!(held_passcode(&database).await, None);

    apply(&database, vec![passcode_record(4, 4, Some(secrets(5)))]).await;
    apply(
        &database,
        vec![record(
            5,
            WorkspaceRecordId::PairedDevice(device()),
            version(5),
            None,
        )],
    )
    .await;
    assert_eq!(held_passcode(&database).await, None);
}
