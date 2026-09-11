use mimux_models::connections::PairedDeviceId;

use super::ConnectionError;

#[cqrsy::command]
pub async fn execute(
    device_id: PairedDeviceId,
    pool: &sqlx::SqlitePool,
) -> Result<(), ConnectionError> {
    sqlx::query("DELETE FROM paired_device WHERE device_id = ?")
        .bind(device_id.as_str())
        .execute(pool)
        .await?;
    Ok(())
}
