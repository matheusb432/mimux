use mimux_models::{connections::ConnectionOrigin, workspace::PairedDevicePasscodeSecretsValue};

use super::{ConnectionError, PAIRING_LIFETIME_SECONDS};

pub struct IssuePairing {
    pub credential_hash: [u8; 32],
    pub origin: ConnectionOrigin,
    /// The passcode the paired device takes, which the code keeps until it is exchanged.
    pub passcode: Option<PairedDevicePasscodeSecretsValue>,
    pub now_seconds: i64,
}

#[cqrsy::command]
pub async fn execute(
    request: IssuePairing,
    pool: &sqlx::SqlitePool,
) -> Result<i64, ConnectionError> {
    let expires_at = request
        .now_seconds
        .checked_add(PAIRING_LIFETIME_SECONDS)
        .ok_or(ConnectionError::Clock)?;
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("DELETE FROM pairing_grant WHERE expires_at <= ? OR (origin = ? AND paired_device_id IS NULL)")
        .bind(request.now_seconds)
        .bind(request.origin.as_str())
        .execute(&mut *transaction)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM pairing_grant")
        .fetch_one(&mut *transaction)
        .await?;
    if count >= 128 {
        return Err(ConnectionError::Capacity);
    }
    let passcode = request.passcode.as_ref();
    sqlx::query(
        "INSERT INTO pairing_grant \
             (credential_hash, origin, expires_at, passcode_salt, passcode_hash, unlock_key) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(request.credential_hash.as_slice())
    .bind(request.origin.as_str())
    .bind(expires_at)
    .bind(passcode.map(|secrets| secrets.passcode_salt.as_slice()))
    .bind(passcode.map(|secrets| secrets.passcode_hash.as_slice()))
    .bind(passcode.map(|secrets| secrets.unlock_key.as_slice()))
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(expires_at)
}
