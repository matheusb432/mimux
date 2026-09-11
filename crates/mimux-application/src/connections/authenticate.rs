use mimux_models::connections::PairedDevice;

use super::ConnectionError;

#[cqrsy::query]
pub async fn execute(
    credential_hash: [u8; 32],
    pool: &sqlx::SqlitePool,
) -> Result<Option<PairedDevice>, ConnectionError> {
    sqlx::query_as::<_, (String, String, String, i64)>(
        "SELECT device_id, label, origin, created_at FROM paired_device WHERE credential_hash = ?",
    )
    .bind(credential_hash.as_slice())
    .fetch_optional(pool)
    .await?
    .map(super::decode_device)
    .transpose()
}
