use mimux_models::connections::PairedDevice;

use super::ConnectionError;

pub struct ListDevices;

#[cqrsy::query]
pub async fn execute(
    _: ListDevices,
    pool: &sqlx::SqlitePool,
) -> Result<Vec<PairedDevice>, ConnectionError> {
    sqlx::query_as::<_, (String, String, String, i64)>("SELECT device_id, label, origin, created_at FROM paired_device ORDER BY created_at, device_id LIMIT 128")
        .fetch_all(pool).await?.into_iter().map(super::decode_device).collect()
}
