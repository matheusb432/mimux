use mimux_models::connections::PairedDeviceId;

use super::{ConnectionError, DevicePasscodeState};

#[cqrsy::query]
pub async fn execute(
    device_id: &PairedDeviceId,
    pool: &sqlx::SqlitePool,
) -> Result<DevicePasscodeState, ConnectionError> {
    let row = sqlx::query_as::<_, super::PasscodeRow>(
        "SELECT passcode_salt, passcode_hash, unlock_key, changed_at \
         FROM paired_device_passcode WHERE device_id = ?",
    )
    .bind(device_id.as_str())
    .fetch_optional(pool)
    .await?;
    DevicePasscodeState::from_row(row.map(super::decode_passcode_row).transpose()?)
}
