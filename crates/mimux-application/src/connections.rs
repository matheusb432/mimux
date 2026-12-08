use mimux_models::{
    connections::{ConnectionLabel, ConnectionOrigin, PairedDevice, PairedDeviceId},
    workspace::{PairedDevicePasscodeSecretsValue, PairedDevicePasscodeValue},
};
use thiserror::Error;

pub mod authenticate;
pub mod clear_device_passcode;
pub mod exchange_pairing;
pub mod get_device_passcode;
pub mod get_pairing;
pub mod issue_pairing;
pub mod list_client_events;
pub mod list_devices;
pub mod record_client_events;
pub mod revoke_device;
pub mod set_device_passcode;

pub const PAIRING_LIFETIME_SECONDS: i64 = 900;
pub const PAIRED_DEVICES_MAX: i64 = 128;

#[derive(Debug, Error)]
pub enum ConnectionError {
    #[error("The pairing code is invalid, expired, or already used. Generate a new code.")]
    InvalidPairing,
    #[error(
        "Remove an old paired device or wait for a pairing code to expire before trying again."
    )]
    Capacity,
    #[error("No paired device has this ID.")]
    DeviceNotFound,
    #[error("Connection storage is unavailable.")]
    Database(#[from] sqlx::Error),
    #[error("Stored connection settings are invalid.")]
    InvalidStoredValue(#[from] mimux_models::connections::ConnectionValueError),
    #[error("A stored device passcode is invalid.")]
    InvalidStoredPasscode,
    #[error("The system clock cannot issue a pairing code.")]
    Clock,
}

/// What this box holds of a device's passcode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DevicePasscodeState {
    /// No passcode record, as for a device that never had one or before one arrives from a peer.
    Absent,
    /// A passcode that was cleared at `at`.
    Cleared {
        at: jiff::Timestamp,
    },
    Set(PairedDevicePasscodeSecretsValue),
}

impl DevicePasscodeState {
    #[must_use]
    pub const fn is_set(&self) -> bool {
        matches!(self, Self::Set(_))
    }

    /// What the device's passcode row, if it has one, holds.
    fn from_row(row: Option<PairedDevicePasscodeValue>) -> Result<Self, ConnectionError> {
        Ok(match row {
            None => Self::Absent,
            Some(PairedDevicePasscodeValue {
                secrets: Some(secrets),
                ..
            }) => Self::Set(secrets),
            Some(PairedDevicePasscodeValue {
                secrets: None,
                changed_at,
            }) => Self::Cleared {
                at: jiff::Timestamp::from_second(changed_at)
                    .map_err(|_| ConnectionError::InvalidStoredPasscode)?,
            },
        })
    }
}

/// A `paired_device_passcode` row's salt, hash, unlock key, and change time.
pub(crate) type PasscodeRow = (Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>, i64);

/// Decodes a passcode row, which holds all three secrets while the passcode is set and none once
/// it was cleared.
pub(crate) fn decode_passcode_row(
    (salt, hash, unlock_key, changed_at): PasscodeRow,
) -> Result<PairedDevicePasscodeValue, ConnectionError> {
    let invalid = |_| ConnectionError::InvalidStoredPasscode;
    let secrets = match (salt, hash, unlock_key) {
        (None, None, None) => None,
        (Some(salt), Some(hash), Some(unlock_key)) => Some(PairedDevicePasscodeSecretsValue {
            passcode_salt: salt.try_into().map_err(invalid)?,
            passcode_hash: hash.try_into().map_err(invalid)?,
            unlock_key: unlock_key.try_into().map_err(invalid)?,
        }),
        _ => return Err(ConnectionError::InvalidStoredPasscode),
    };
    Ok(PairedDevicePasscodeValue {
        secrets,
        changed_at,
    })
}

/// Writes the device's passcode row, set with `secrets` or cleared without them.
async fn write_passcode(
    device_id: &PairedDeviceId,
    secrets: Option<&PairedDevicePasscodeSecretsValue>,
    now_seconds: i64,
    pool: &sqlx::SqlitePool,
) -> Result<(), ConnectionError> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    let device: Option<i64> = sqlx::query_scalar("SELECT 1 FROM paired_device WHERE device_id = ?")
        .bind(device_id.as_str())
        .fetch_optional(&mut *transaction)
        .await?;
    if device.is_none() {
        return Err(ConnectionError::DeviceNotFound);
    }
    sqlx::query(
        "INSERT INTO paired_device_passcode \
             (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
         VALUES (?, ?, ?, ?, ?) ON CONFLICT (device_id) DO UPDATE SET \
             passcode_salt = excluded.passcode_salt, passcode_hash = excluded.passcode_hash, \
             unlock_key = excluded.unlock_key, changed_at = excluded.changed_at",
    )
    .bind(device_id.as_str())
    .bind(secrets.map(|secrets| secrets.passcode_salt.as_slice()))
    .bind(secrets.map(|secrets| secrets.passcode_hash.as_slice()))
    .bind(secrets.map(|secrets| secrets.unlock_key.as_slice()))
    .bind(now_seconds)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(())
}

fn decode_device(
    row: (String, String, String, i64),
    passcode_required: bool,
) -> Result<PairedDevice, ConnectionError> {
    Ok(PairedDevice {
        id: PairedDeviceId::parse(row.0)?,
        label: ConnectionLabel::parse(row.1)?,
        origin: ConnectionOrigin::parse(&row.2)?,
        created_at: row.3,
        passcode_required,
    })
}
pub mod get_lan_configuration;
pub mod save_lan_configuration;
