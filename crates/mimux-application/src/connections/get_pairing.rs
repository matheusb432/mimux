use mimux_models::connections::{ConnectionLabel, PairedDeviceId};

use super::ConnectionError;

pub struct GetPairing {
    pub credential_hash: [u8; 32],
    pub now_seconds: i64,
}

pub enum PairingState {
    Pending {
        expires_at: i64,
    },
    Paired {
        device_id: PairedDeviceId,
        label: ConnectionLabel,
    },
    Expired,
    Unavailable,
}

#[cqrsy::query]
pub async fn execute(
    request: GetPairing,
    pool: &sqlx::SqlitePool,
) -> Result<PairingState, ConnectionError> {
    let row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT expires_at, paired_device_id, paired_device_label FROM pairing_grant WHERE credential_hash = ?",
    )
    .bind(request.credential_hash.as_slice())
    .fetch_optional(pool)
    .await?;
    match row {
        Some((_, Some(device_id), Some(label))) => Ok(PairingState::Paired {
            device_id: PairedDeviceId::parse(device_id)?,
            label: ConnectionLabel::parse(&label)?,
        }),
        Some((expires_at, _, _)) if expires_at <= request.now_seconds => Ok(PairingState::Expired),
        Some((expires_at, _, _)) => Ok(PairingState::Pending { expires_at }),
        None => Ok(PairingState::Unavailable),
    }
}
