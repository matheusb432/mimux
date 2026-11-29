use mimux_models::connections::{ConnectionLabel, ConnectionOrigin, PairedDevice, PairedDeviceId};
use thiserror::Error;

pub mod authenticate;
pub mod exchange_pairing;
pub mod get_pairing;
pub mod issue_pairing;
pub mod list_client_events;
pub mod list_devices;
pub mod record_client_events;
pub mod revoke_device;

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
    #[error("Connection storage is unavailable.")]
    Database(#[from] sqlx::Error),
    #[error("Stored connection settings are invalid.")]
    InvalidStoredValue(#[from] mimux_models::connections::ConnectionValueError),
    #[error("The system clock cannot issue a pairing code.")]
    Clock,
}

fn decode_device(row: (String, String, String, i64)) -> Result<PairedDevice, ConnectionError> {
    Ok(PairedDevice {
        id: PairedDeviceId::parse(row.0)?,
        label: ConnectionLabel::parse(row.1)?,
        origin: ConnectionOrigin::parse(&row.2)?,
        created_at: row.3,
    })
}
pub mod get_lan_configuration;
pub mod save_lan_configuration;
