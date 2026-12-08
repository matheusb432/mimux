use mimux_models::connections::{ConnectionLabel, ConnectionOrigin, PairedDeviceId};

use super::{ConnectionError, PAIRED_DEVICES_MAX};

pub struct ExchangePairing {
    pub credential_hash: [u8; 32],
    /// The address the code was issued for, which the exchange must reach.
    pub grant_origin: ConnectionOrigin,
    /// The page that receives the device credential; it may call from another origin.
    pub device_origin: ConnectionOrigin,
    pub device_id: PairedDeviceId,
    pub device_hash: [u8; 32],
    pub label: ConnectionLabel,
    pub now_seconds: i64,
}

/// Pairs the device, with the passcode its code was issued with, so its first request already
/// finds it locked.
#[cqrsy::command]
pub async fn execute(
    request: ExchangePairing,
    pool: &sqlx::SqlitePool,
) -> Result<PairedDeviceId, ConnectionError> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM paired_device")
        .fetch_one(&mut *transaction)
        .await?;
    if count >= PAIRED_DEVICES_MAX {
        return Err(ConnectionError::Capacity);
    }
    let consumed = sqlx::query_as::<_, (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>)>(
        "UPDATE pairing_grant SET paired_device_id = ?, paired_device_label = ? \
         WHERE credential_hash = ? AND origin = ? AND expires_at > ? AND paired_device_id IS NULL \
         RETURNING passcode_salt, passcode_hash, unlock_key",
    )
    .bind(request.device_id.as_str())
    .bind(request.label.as_str())
    .bind(request.credential_hash.as_slice())
    .bind(request.grant_origin.as_str())
    .bind(request.now_seconds)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((passcode_salt, passcode_hash, unlock_key)) = consumed else {
        return Err(ConnectionError::InvalidPairing);
    };
    sqlx::query("INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(request.device_id.as_str()).bind(request.device_hash.as_slice()).bind(request.label.as_str())
        .bind(request.device_origin.as_str()).bind(request.now_seconds).execute(&mut *transaction).await?;
    if passcode_salt.is_some() {
        sqlx::query(
            "INSERT INTO paired_device_passcode \
                 (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(request.device_id.as_str())
        .bind(passcode_salt)
        .bind(passcode_hash)
        .bind(unlock_key)
        .bind(request.now_seconds)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(request.device_id)
}
