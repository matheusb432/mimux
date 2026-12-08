use mimux_models::{connections::PairedDeviceId, workspace::PairedDevicePasscodeSecretsValue};

use super::ConnectionError;

pub struct SetDevicePasscode {
    pub device_id: PairedDeviceId,
    pub secrets: PairedDevicePasscodeSecretsValue,
    pub now_seconds: i64,
}

/// Replaces the device's passcode, which retires the unlock key that signed its earlier tokens.
#[cqrsy::command]
pub async fn execute(
    request: SetDevicePasscode,
    pool: &sqlx::SqlitePool,
) -> Result<(), ConnectionError> {
    let SetDevicePasscode {
        device_id,
        secrets,
        now_seconds,
    } = request;
    super::write_passcode(&device_id, Some(&secrets), now_seconds, pool).await
}
