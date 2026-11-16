//! The device credential the app sends every box as `Authorization: Bearer`. Pairing returns it,
//! the boxes of one workspace share the device it names, and the box that served the page also
//! keeps it as an `HttpOnly` cookie, which admits the app there when the bearer credential does
//! not.
//!
//! Apps paired before they kept one credential hold a cookie for the page's box and, for each
//! computer added by hand, a credential that computer issued. Calls fall back to those, and once
//! paired, the app adopts one that the page's box accepts or pairs that box again for one.

use std::{fmt, str::FromStr};

use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_models::connections::{
    ConnectionCredential, ConnectionLabel, ConnectionOrigin, PairedDeviceId, PairingCredential,
};
use mimux_wire::pb;

use super::{
    authentication_gate::ConnectionSession, connection_status::AuthenticationState,
    gateway::Gateway, gateway_checks::check_box, pair_device,
};
use crate::shared::{
    browser_storage::{BrowserStorageKey, local_storage},
    error::{log_error, opaque_diagnostic},
    grpc::RequestError,
};

const DEVICE_CREDENTIAL_STORAGE_KEY: BrowserStorageKey<StoredCredential> =
    BrowserStorageKey::new("mimux.device.credential");
/// Credentials computers added by hand issued this app, one per line after its origin.
const LEGACY_CREDENTIALS_STORAGE_KEY: BrowserStorageKey<LegacyCredentials> =
    BrowserStorageKey::new("mimux.computer.credentials");
const LEGACY_CREDENTIALS_MAX: usize = 8;

struct StoredCredential(ConnectionCredential);

impl FromStr for StoredCredential {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        ConnectionCredential::parse(value.to_owned())
            .map(Self)
            .map_err(|_| ())
    }
}

impl fmt::Display for StoredCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0.expose())
    }
}

#[derive(Default)]
struct LegacyCredentials(Vec<(ConnectionOrigin, ConnectionCredential)>);

impl FromStr for LegacyCredentials {
    type Err = !;

    /// Repairs stored text by skipping invalid lines.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            value
                .lines()
                .filter_map(|line| {
                    let (origin, credential) = line.split_once(' ')?;
                    Some((
                        ConnectionOrigin::parse(origin).ok()?,
                        ConnectionCredential::parse(credential.to_owned()).ok()?,
                    ))
                })
                .take(LEGACY_CREDENTIALS_MAX)
                .collect(),
        ))
    }
}

impl fmt::Display for LegacyCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, (origin, credential)) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            write!(formatter, "{} {}", origin.as_str(), credential.expose())?;
        }
        Ok(())
    }
}

/// The credential the app sends every box, when it keeps one.
pub(crate) fn device_credential() -> Option<ConnectionCredential> {
    let storage = local_storage()?;
    DEVICE_CREDENTIAL_STORAGE_KEY
        .read(&storage)
        .ok()
        .flatten()
        .map(|stored| stored.0)
}

fn legacy_credentials() -> Vec<(ConnectionOrigin, ConnectionCredential)> {
    local_storage()
        .and_then(|storage| LEGACY_CREDENTIALS_STORAGE_KEY.read(&storage).ok().flatten())
        .unwrap_or_default()
        .0
}

/// The credential the app sends the box at `origin`: its device credential, or one the box
/// issued it before the app kept one; without either, the box's cookie alone.
pub(crate) fn credential_for(origin: &ConnectionOrigin) -> Option<ConnectionCredential> {
    choose_credential(device_credential(), legacy_credentials(), origin)
}

fn choose_credential(
    device: Option<ConnectionCredential>,
    legacy: Vec<(ConnectionOrigin, ConnectionCredential)>,
    origin: &ConnectionOrigin,
) -> Option<ConnectionCredential> {
    device.or_else(|| {
        legacy
            .into_iter()
            .find(|(issued_by, _)| issued_by == origin)
            .map(|(_, credential)| credential)
    })
}

/// Keeps `credential` as the one the app sends every box, which replaces the credentials
/// computers issued it before.
pub(crate) fn store_device_credential(
    credential: &ConnectionCredential,
) -> Result<(), DeviceCredentialError> {
    let storage = local_storage().ok_or(DeviceCredentialError::StorageUnavailable)?;
    DEVICE_CREDENTIAL_STORAGE_KEY
        .write(&storage, &StoredCredential(credential.clone()))
        .map_err(|error| DeviceCredentialError::Storage(opaque_diagnostic(&error)))?;
    let _ = LEGACY_CREDENTIALS_STORAGE_KEY.remove(&storage);
    Ok(())
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DeviceCredentialError {
    #[error("browser storage is unavailable")]
    StorageUnavailable,
    #[error("storing the device credential failed")]
    Storage(#[source] anyhow::Error),
    #[error(transparent)]
    Request(#[from] RequestError),
}

/// Once the app is paired and keeps no device credential, obtains one the page's box accepts,
/// so every box of the workspace recognizes the app.
pub(crate) fn adopt_device_credential_once_paired() {
    let session = expect_context::<ConnectionSession>();
    let gateway = expect_context::<Gateway>();
    let started = StoredValue::new(false);
    Effect::new(move || {
        if session.state.get() != AuthenticationState::Paired
            || started.get_value()
            || device_credential().is_some()
        {
            return;
        }
        started.set_value(true);
        spawn_local(async move {
            if let Err(error) = adopt_device_credential(gateway).await {
                log_error("obtaining this app's device credential failed", error);
            }
        });
    });
}

/// Adopts a credential a computer issued this app earlier when the page's box accepts it, as
/// once both joined one workspace it does, and otherwise pairs the page's box again through its
/// cookie for a credential and revokes the pairing that cookie named. Calls carry the adopted
/// credential before that revocation, which ends what the cookie's pairing opened, so app frames
/// and previews reopen under the new pairing instead of expiring.
async fn adopt_device_credential(gateway: Gateway) -> Result<(), DeviceCredentialError> {
    let page = &gateway.page();
    for (_, credential) in legacy_credentials() {
        let client = bearer_client(page, &credential)?;
        if check_box(&client)
            .await
            .answer
            .is_some_and(|answer| answer.paired)
        {
            store_device_credential(&credential)?;
            gateway.refresh_credential();
            return Ok(());
        }
    }
    let client = super::gateway::Gateway::client_for(page).map_err(|_| RequestError::Transport)?;
    let Some(cookie_device) = check_box(&client)
        .await
        .answer
        .filter(|answer| answer.paired)
        .and_then(|answer| answer.device)
    else {
        return Ok(());
    };
    let label = device_label(&client, &cookie_device).await?;
    let code = issue_pairing_code(&client, page).await?;
    let credential = pair_device::execute_for_credential(&client, code, label).await?;
    store_device_credential(&credential)?;
    gateway.refresh_credential();
    client
        .connections()
        .revoke_paired_device(request(pb::RevokePairedDeviceRequest {
            device_id: cookie_device.as_str().to_owned(),
        }))
        .await
        .map_err(RequestError::from)?;
    Ok(())
}

#[cfg_attr(
    target_arch = "wasm32",
    expect(
        clippy::unnecessary_wraps,
        reason = "only the native host channel can fail"
    )
)]
fn bearer_client(
    origin: &ConnectionOrigin,
    credential: &ConnectionCredential,
) -> Result<MimuxClient, DeviceCredentialError> {
    #[cfg(target_arch = "wasm32")]
    {
        Ok(MimuxClient::connect_grpc_web_with_bearer(
            origin.as_str().to_owned(),
            credential,
        ))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = credential;
        MimuxClient::connect_lazy(origin.as_str().to_owned())
            .map_err(|_| RequestError::Transport.into())
    }
}

/// The name the app's current pairing carries, which the new one keeps.
async fn device_label(
    client: &MimuxClient,
    device: &PairedDeviceId,
) -> Result<ConnectionLabel, DeviceCredentialError> {
    let devices = client
        .connections()
        .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
        .await
        .map_err(RequestError::from)?
        .into_inner()
        .devices;
    let label = devices
        .into_iter()
        .find(|paired| paired.device_id == device.as_str())
        .map(|paired| paired.label)
        .ok_or(RequestError::InvalidResponse)?;
    ConnectionLabel::parse(label).map_err(|_| RequestError::InvalidResponse.into())
}

async fn issue_pairing_code(
    client: &MimuxClient,
    origin: &ConnectionOrigin,
) -> Result<PairingCredential, DeviceCredentialError> {
    let code = client
        .connections()
        .issue_pairing_credential(request(pb::IssuePairingCredentialRequest {
            origin: origin.as_str().to_owned(),
        }))
        .await
        .map_err(RequestError::from)?
        .into_inner()
        .credential;
    PairingCredential::parse(code).map_err(|_| RequestError::InvalidResponse.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(name: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{name}.example.ts.net")).unwrap()
    }

    fn credential(digit: char) -> ConnectionCredential {
        ConnectionCredential::parse(digit.to_string().repeat(64)).unwrap()
    }

    #[test]
    fn the_device_credential_goes_to_every_box_and_older_credentials_to_their_computer() {
        let legacy = vec![(origin("gus"), credential('2'))];
        let sent = |device, origin: &ConnectionOrigin| {
            choose_credential(device, legacy.clone(), origin)
                .map(|credential| credential.expose().to_owned())
        };
        assert_eq!(sent(None, &origin("gus")), Some("2".repeat(64)));
        assert_eq!(sent(None, &origin("tower")), None, "the cookie alone");
        for box_origin in [origin("gus"), origin("tower")] {
            assert_eq!(
                sent(Some(credential('1')), &box_origin),
                Some("1".repeat(64))
            );
        }
    }

    #[test]
    fn stored_legacy_credentials_skip_invalid_lines() {
        let stored = format!(
            "{} {}\nnot a line\nnot-an-origin {}",
            origin("gus").as_str(),
            "2".repeat(64),
            "3".repeat(64)
        );
        let Ok(read) = stored.parse::<LegacyCredentials>();
        assert_eq!(read.0.len(), 1);
        assert_eq!(
            read.to_string(),
            format!("{} {}", origin("gus").as_str(), "2".repeat(64))
        );
    }
}
