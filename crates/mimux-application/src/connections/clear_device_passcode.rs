use mimux_models::connections::PairedDeviceId;

use super::ConnectionError;

pub struct ClearDevicePasscode {
    pub device_id: PairedDeviceId,
    pub now_seconds: i64,
}

/// Clears the device's passcode, keeping a record of when, which replicates as such.
#[cqrsy::command]
pub async fn execute(
    request: ClearDevicePasscode,
    pool: &sqlx::SqlitePool,
) -> Result<(), ConnectionError> {
    super::write_passcode(&request.device_id, None, request.now_seconds, pool).await
}
