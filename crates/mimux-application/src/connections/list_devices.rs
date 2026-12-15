use mimux_models::connections::{PairedDevice, StoredDeviceOrigin};

use super::ConnectionError;

pub struct ListDevices;

#[cqrsy::query]
pub async fn execute(
    _: ListDevices,
    pool: &sqlx::SqlitePool,
) -> Result<Vec<PairedDevice<StoredDeviceOrigin>>, ConnectionError> {
    sqlx::query_as::<_, (String, String, String, i64, bool)>(
        "SELECT device.device_id, device.label, device.origin, device.created_at, \
             passcode.passcode_salt IS NOT NULL \
         FROM paired_device AS device \
         LEFT JOIN paired_device_passcode AS passcode ON passcode.device_id = device.device_id \
         ORDER BY device.created_at, device.device_id LIMIT 128",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|(id, label, origin, created_at, passcode_required)| {
        super::decode_device(
            id,
            label,
            StoredDeviceOrigin::parse(&origin)?,
            created_at,
            passcode_required,
        )
    })
    .collect()
}
