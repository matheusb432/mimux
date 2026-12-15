use mimux_models::connections::{ConnectionOrigin, PairedDevice, StoredDeviceOrigin};

use super::{ConnectionError, DevicePasscodeState};

/// The device a credential belongs to, with what this box holds of its passcode.
#[derive(Debug)]
pub struct AuthenticatedPairedDevice {
    pub device: PairedDevice,
    pub passcode: DevicePasscodeState,
}

type Row = (
    String,
    String,
    String,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i64>,
);

#[cqrsy::query]
pub async fn execute(
    credential_hash: [u8; 32],
    pool: &sqlx::SqlitePool,
) -> Result<Option<AuthenticatedPairedDevice>, ConnectionError> {
    let Some(row) = sqlx::query_as::<_, Row>(
        "SELECT device.device_id, device.label, device.origin, device.created_at, \
             passcode.passcode_salt, passcode.passcode_hash, passcode.unlock_key, \
             passcode.changed_at \
         FROM paired_device AS device \
         LEFT JOIN paired_device_passcode AS passcode ON passcode.device_id = device.device_id \
         WHERE device.credential_hash = ?",
    )
    .bind(credential_hash.as_slice())
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let (id, label, origin, created_at, salt, hash, unlock_key, changed_at) = row;
    // A peer can bring a remote HTTP pairing back through workspace replication.
    let Ok(origin) = ConnectionOrigin::try_from(StoredDeviceOrigin::parse(&origin)?) else {
        return Ok(None);
    };
    let passcode = DevicePasscodeState::from_row(
        changed_at
            .map(|changed_at| super::decode_passcode_row((salt, hash, unlock_key, changed_at)))
            .transpose()?,
    )?;
    Ok(Some(AuthenticatedPairedDevice {
        device: super::decode_device(id, label, origin, created_at, passcode.is_set())?,
        passcode,
    }))
}
