//! The device credential the app sends every box as `Authorization: Bearer`. Pairing returns it,
//! the boxes of one workspace share the device it names, and the box that served the page also
//! keeps it as an `HttpOnly` cookie, which admits the app there when the bearer credential does
//! not.
//!
//! Apps paired before they kept one credential hold a cookie for the page's box and, for each
//! computer added by hand, a credential that computer issued. Calls fall back to those, and once
//! paired, the app adopts one that the page's box accepts or pairs that box again for one.

use std::{fmt, str::FromStr};

use futures_util::{
    FutureExt as _,
    future::{Either, LocalBoxFuture, Shared, select},
};
use gloo_timers::future::TimeoutFuture;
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
    streaming::stream_hold::{StreamHold, hold_streams},
    window_lock::{WindowLock, WindowLockMode},
};

const DEVICE_CREDENTIAL_STORAGE_KEY: BrowserStorageKey<StoredCredential> =
    BrowserStorageKey::new("mimux.device.credential");
/// Credentials computers added by hand issued this app, one per line after its origin.
const LEGACY_CREDENTIALS_STORAGE_KEY: BrowserStorageKey<LegacyCredentials> =
    BrowserStorageKey::new("mimux.computer.credentials");
const LEGACY_CREDENTIALS_MAX: usize = 8;
/// Takes the device credential's room in storage to learn whether it could be kept there.
const PROBE_STORAGE_KEY: BrowserStorageKey<StoredCredential> =
    BrowserStorageKey::new("mimux.device.credential.probe");

/// Held by the one window that obtains the app's device credential, from before it reads whether
/// another window kept one until it kept its own. A box revokes a pairing code as it issues the
/// next, so windows that pair at once fail each other.
const OBTAINING_LOCK: &str = "mimux.device.credential";
/// Shared by every window whose streams may ride on the pairing of the page's cookie.
const COOKIE_STREAMS_LOCK: &str = "mimux.cookie.streams";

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

/// Fails when the browser would not keep a device credential, as with blocked or full storage.
fn probe_storage() -> Result<(), DeviceCredentialError> {
    let storage = local_storage().ok_or(DeviceCredentialError::StorageUnavailable)?;
    PROBE_STORAGE_KEY
        .write(
            &storage,
            &StoredCredential(ConnectionCredential::from_bytes([0; 32])),
        )
        .and_then(|()| PROBE_STORAGE_KEY.remove(&storage))
        .map_err(|error| DeviceCredentialError::Storage(opaque_diagnostic(&error)))
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DeviceCredentialError {
    #[error("browser storage is unavailable")]
    StorageUnavailable,
    #[error("storing the device credential failed")]
    Storage(#[source] anyhow::Error),
    #[error("the page's box handed out no device credential in time")]
    TimedOut,
    #[error(transparent)]
    Request(#[from] RequestError),
}

/// Bounds how long streams wait, from the app's start, for its pairing check and then for the app
/// to obtain its device credential.
const STREAM_HOLD_TIMEOUT_MS: u32 = 10_000;

/// What the app does about its device credential now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CredentialAdoption {
    /// Nothing shows yet whether the app obtains a credential, and streams could ride on the
    /// pairing of the page's cookie, so they wait.
    Wait,
    /// Streams open with what the app sends now.
    AdmitStreams,
    /// The app obtains a credential, and streams held until now open once it did.
    Adopt,
}

/// The box the app calls, by what could admit the app there.
#[derive(Clone, Copy, Debug)]
enum CalledBox {
    /// Admits the app by its cookie, also when it rejects an older credential the app sends it.
    Page,
    /// Admits the app only by the older credential the app sends it.
    OtherWithCredential,
    /// Does not admit the app, which may move to the page's box.
    OtherWithoutCredential,
}

impl CalledBox {
    fn read(gateway: Gateway) -> Self {
        let origin = gateway.origin();
        if origin == gateway.page() {
            Self::Page
        } else if credential_for(&origin).is_some() {
            Self::OtherWithCredential
        } else {
            Self::OtherWithoutCredential
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct AdoptionFacts {
    state: AuthenticationState,
    keeps_credential: bool,
    calls: CalledBox,
    /// Streams waited for as long as they may, so they ride on the cookie's pairing, which the app
    /// leaves alone until its next start.
    hold_expired: bool,
}

impl AdoptionFacts {
    fn read(gateway: Gateway, state: AuthenticationState, hold_expired: bool) -> Self {
        Self {
            state,
            keeps_credential: device_credential().is_some(),
            calls: CalledBox::read(gateway),
            hold_expired,
        }
    }
}

impl CredentialAdoption {
    fn decide(facts: AdoptionFacts) -> Self {
        if facts.keeps_credential || facts.hold_expired {
            return Self::AdmitStreams;
        }
        match facts.state {
            AuthenticationState::Paired => Self::Adopt,
            AuthenticationState::Unpaired => Self::AdmitStreams,
            AuthenticationState::Checking | AuthenticationState::Disconnected => {
                match facts.calls {
                    CalledBox::Page | CalledBox::OtherWithoutCredential => Self::Wait,
                    CalledBox::OtherWithCredential => Self::AdmitStreams,
                }
            }
        }
    }
}

/// Keeps streams from opening until it is dropped, for at most the hold's timeout.
struct BoundedHold {
    _hold: StreamHold,
    expired: Shared<LocalBoxFuture<'static, ()>>,
}

impl BoundedHold {
    fn new(expired: impl Future<Output = ()> + 'static) -> Self {
        Self {
            _hold: hold_streams(),
            expired: expired.boxed_local().shared(),
        }
    }
}

/// Once the app is paired and keeps no device credential, obtains one the page's box accepts,
/// so every box of the workspace recognizes the app. Streams that could ride on the pairing of the
/// page's cookie open only then, since obtaining the credential may revoke that pairing, which
/// would end them; once they waited for too long, they open and the app starts no pairing until
/// its next start.
pub(crate) fn adopt_device_credential_once_paired() {
    let session = expect_context::<ConnectionSession>();
    let gateway = expect_context::<Gateway>();
    let started = StoredValue::new(false);
    let hold_expired = RwSignal::new(false);
    let hold = StoredValue::new_local(hold_streams_at_start(gateway));
    let cookie_streams = StoredValue::new_local(claim_cookie_streams_at_start(gateway));
    follow_expiry(hold, hold_expired);
    follow_cookie_streams(gateway, hold, cookie_streams);
    Effect::new(move || {
        if started.get_value() {
            return;
        }
        let adoption = CredentialAdoption::decide(AdoptionFacts::read(
            gateway,
            session.state.get(),
            hold_expired.get(),
        ));
        match adoption {
            CredentialAdoption::Wait => {}
            CredentialAdoption::AdmitStreams => {
                let waiting = take_hold(hold);
                if waiting.is_some() && device_credential().is_some() {
                    // Another window kept it while this one waited.
                    gateway.refresh_credential();
                }
                release_unused_cookie_streams(waiting.is_some(), cookie_streams);
            }
            CredentialAdoption::Adopt => {
                started.set_value(true);
                spawn_local(adopt_and_report(gateway, take_hold(hold), cookie_streams));
            }
        }
    });
}

type HoldSlot = StoredValue<Option<BoundedHold>, LocalStorage>;

/// Holds streams that wait while the pairing check runs.
fn hold_streams_at_start(gateway: Gateway) -> Option<BoundedHold> {
    let facts = untrack(|| AdoptionFacts::read(gateway, AuthenticationState::Checking, false));
    (CredentialAdoption::decide(facts) == CredentialAdoption::Wait)
        .then(|| BoundedHold::new(TimeoutFuture::new(STREAM_HOLD_TIMEOUT_MS)))
}

/// Marks the hold expired once its time passed, unless streams were admitted or an adoption took
/// the hold meanwhile.
fn follow_expiry(hold: HoldSlot, hold_expired: RwSignal<bool>) {
    let Some(expired) = hold.with_value(|hold| hold.as_ref().map(|hold| hold.expired.clone()))
    else {
        return;
    };
    spawn_local(async move {
        expired.await;
        if hold.try_with_value(Option::is_some) == Some(true) {
            hold_expired.try_set(true);
        }
    });
}

/// What this window's streams may take from the pairing of the page's cookie.
struct CookieStreams {
    /// Absent once none of them rides on it.
    share: Option<WindowLock>,
    /// Whether the app called the page's box since its start, where streams ride on the cookie and
    /// outlast a move to another box.
    called_page_box: bool,
}

type CookieStreamsSlot = StoredValue<CookieStreams, LocalStorage>;

/// Claims a share before any stream could open on the cookie; a window that keeps a credential
/// sends that instead.
fn claim_cookie_streams_at_start(gateway: Gateway) -> CookieStreams {
    CookieStreams {
        share: device_credential()
            .is_none()
            .then(|| WindowLock::request(COOKIE_STREAMS_LOCK, WindowLockMode::Shared)),
        called_page_box: gateway.is_page_box(),
    }
}

fn release_cookie_streams(cookie_streams: CookieStreamsSlot) {
    drop(cookie_streams.try_update_value(|streams| streams.share.take()));
}

/// Gives up the share once the app keeps a credential and opened no stream on the cookie before;
/// `held` says whether streams still wait.
fn release_unused_cookie_streams(held: bool, cookie_streams: CookieStreamsSlot) {
    let called_page_box = cookie_streams.try_with_value(|streams| streams.called_page_box);
    if device_credential().is_some()
        && called_page_box.is_some_and(|called| !may_ride_on_cookie(called, held))
    {
        release_cookie_streams(cookie_streams);
    }
}

const fn may_ride_on_cookie(called_page_box: bool, held: bool) -> bool {
    called_page_box && !held
}

/// Gives up the share when another window keeps the credential, which changes the storage the
/// windows share, and follows whether the app calls the page's box.
fn follow_cookie_streams(gateway: Gateway, hold: HoldSlot, cookie_streams: CookieStreamsSlot) {
    let stored = Trigger::new();
    let _ =
        leptos_use_event_listener::use_event_listener(window(), leptos::ev::storage, move |_| {
            stored.notify();
        });
    Effect::new(move || {
        stored.track();
        if gateway.origin() == gateway.page() {
            cookie_streams.update_value(|streams| streams.called_page_box = true);
        }
        release_unused_cookie_streams(hold.with_value(Option::is_some), cookie_streams);
    });
}

async fn adopt_and_report(
    gateway: Gateway,
    hold: Option<BoundedHold>,
    cookie_streams: CookieStreamsSlot,
) {
    if let Err(error) = adopt_device_credential(gateway, hold, cookie_streams).await {
        log_error("obtaining this app's device credential failed", error);
    }
}

fn take_hold(hold: HoldSlot) -> Option<BoundedHold> {
    hold.try_update_value(Option::take).flatten()
}

/// Obtains the app's device credential, lets the streams `hold` holds open under it, and revokes
/// the pairing the cookie named when no open stream may ride on it. Calls carry the credential
/// before that revocation, which ends what the cookie's pairing opened, so app frames and previews
/// reopen under the new pairing instead of expiring.
async fn adopt_device_credential(
    gateway: Gateway,
    hold: Option<BoundedHold>,
    cookie_streams: CookieStreamsSlot,
) -> Result<(), DeviceCredentialError> {
    let preparing = Box::pin(prepare_adoption(gateway));
    let prepared = match &hold {
        Some(hold) => before_expiry(preparing, hold.expired.clone()).await,
        None => preparing.await,
    };
    let PreparedPairing {
        client,
        cookie_device,
        label,
        code,
        obtaining,
    } = match prepared? {
        PreparedAdoption::Pair(prepared) => *prepared,
        PreparedAdoption::Unpaired => return Ok(()),
        PreparedAdoption::Kept => {
            if CookiePairing::after(hold.as_ref(), || gateway.is_page_box())
                == CookiePairing::Replaced
            {
                release_cookie_streams(cookie_streams);
            }
            return Ok(());
        }
    };
    let cookie_pairing = pair_to_the_end(
        Box::pin(pair_device::execute_unattended(&client, code, label)),
        hold,
        |credential| {
            store_device_credential(credential)?;
            gateway.refresh_credential();
            Ok(())
        },
        || gateway.is_page_box(),
    )
    .await?;
    drop(obtaining);
    match cookie_pairing {
        CookiePairing::MayCarryStreams => Ok(()),
        CookiePairing::Replaced => {
            release_cookie_streams(cookie_streams);
            revoke_unused_pairing(&client, &cookie_device).await
        }
    }
}

/// Revokes the pairing the cookie named once no window's streams may ride on it: a window still
/// waiting for a credential finds the kept one within the bound, and one whose streams opened on
/// the cookie leaves the pairing in place past it.
async fn revoke_unused_pairing(
    client: &MimuxClient,
    cookie_device: &PairedDeviceId,
) -> Result<(), DeviceCredentialError> {
    let unused = WindowLock::request(COOKIE_STREAMS_LOCK, WindowLockMode::Exclusive);
    if !settled_in_time(&unused).await {
        return Ok(());
    }
    client
        .connections()
        .revoke_paired_device(request(pb::RevokePairedDeviceRequest {
            device_id: cookie_device.as_str().to_owned(),
        }))
        .await
        .map_err(RequestError::from)?;
    Ok(())
}

/// Whether `lock` settled while a window's held streams could still wait for it. A window that the
/// browser grants no lock proceeds as if alone.
async fn settled_in_time(lock: &WindowLock) -> bool {
    let settled = lock.settled();
    let timeout = TimeoutFuture::new(STREAM_HOLD_TIMEOUT_MS);
    futures_util::pin_mut!(settled);
    matches!(select(settled, timeout).await, Either::Left(_))
}

/// Abandons `preparing` once the streams that wait for it waited for too long.
async fn before_expiry<T>(
    preparing: impl Future<Output = Result<T, DeviceCredentialError>>,
    expired: impl Future<Output = ()>,
) -> Result<T, DeviceCredentialError> {
    futures_util::pin_mut!(preparing, expired);
    match select(preparing, expired).await {
        Either::Left((prepared, _)) => prepared,
        Either::Right(_) => Err(DeviceCredentialError::TimedOut),
    }
}

/// The pairing the page's cookie named, once the app keeps another.
#[derive(Debug, Eq, PartialEq)]
enum CookiePairing {
    /// No open stream rides on it.
    Replaced,
    /// Streams to the page's box opened before the app kept its own credential.
    MayCarryStreams,
}

impl CookiePairing {
    /// What became of it once the app keeps a credential, with the hold streams still wait on.
    fn after(hold: Option<&BoundedHold>, calls_page_box: impl FnOnce() -> bool) -> Self {
        if hold.is_some() || !calls_page_box() {
            Self::Replaced
        } else {
            Self::MayCarryStreams
        }
    }
}

/// Keeps the credential `pairing` returns, however late, since the box pairs the app even when
/// the app stops waiting; streams `hold` holds open at its expiry meanwhile.
async fn pair_to_the_end<T, E: Into<DeviceCredentialError>>(
    pairing: impl Future<Output = Result<T, E>> + Unpin,
    hold: Option<BoundedHold>,
    keep: impl FnOnce(&T) -> Result<(), DeviceCredentialError>,
    calls_page_box: impl FnOnce() -> bool,
) -> Result<CookiePairing, DeviceCredentialError> {
    let (paired, hold) = match hold {
        None => (pairing.await, None),
        Some(hold) => match select(pairing, hold.expired.clone()).await {
            Either::Left((paired, _)) => (paired, Some(hold)),
            Either::Right(((), pairing)) => {
                drop(hold);
                (pairing.await, None)
            }
        },
    };
    keep(&paired.map_err(Into::into)?)?;
    Ok(CookiePairing::after(hold.as_ref(), calls_page_box))
}

/// How the app obtains its credential.
enum PreparedAdoption {
    /// It keeps one now, which another window or a computer gave it.
    Kept,
    /// No pairing admits it to the page's box.
    Unpaired,
    Pair(Box<PreparedPairing>),
}

/// What pairing the page's box again takes.
struct PreparedPairing {
    /// Keeps other windows from pairing until this one kept its credential.
    obtaining: WindowLock,
    /// Calls the page's box with its cookie.
    client: MimuxClient,
    cookie_device: PairedDeviceId,
    label: ConnectionLabel,
    code: PairingCredential,
}

/// Waits for other windows to obtain a credential and adopts theirs, or one a computer issued this
/// app earlier when the page's box accepts it, as once both joined one workspace it does, and
/// otherwise prepares to pair the page's box again through its cookie.
async fn prepare_adoption(gateway: Gateway) -> Result<PreparedAdoption, DeviceCredentialError> {
    let obtaining = WindowLock::request(OBTAINING_LOCK, WindowLockMode::Exclusive);
    if !settled_in_time(&obtaining).await {
        return Err(DeviceCredentialError::TimedOut);
    }
    if device_credential().is_some() {
        gateway.refresh_credential();
        return Ok(PreparedAdoption::Kept);
    }
    probe_storage()?;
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
            return Ok(PreparedAdoption::Kept);
        }
    }
    let client = super::gateway::Gateway::client_for(page).map_err(|_| RequestError::Transport)?;
    let Some(cookie_device) = check_box(&client)
        .await
        .answer
        .filter(|answer| answer.paired)
        .and_then(|answer| answer.device)
    else {
        return Ok(PreparedAdoption::Unpaired);
    };
    let label = device_label(&client, &cookie_device).await?;
    let code = issue_pairing_code(&client, page).await?;
    Ok(PreparedAdoption::Pair(Box::new(PreparedPairing {
        obtaining,
        client,
        cookie_device,
        label,
        code,
    })))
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
        Ok(MimuxClient::connect_grpc_web_with_bearer_alone(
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
            passcode: None,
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
    fn streams_wait_only_while_a_cookie_about_to_be_replaced_could_carry_them() {
        use CredentialAdoption::{AdmitStreams, Adopt, Wait};
        let facts = AdoptionFacts {
            state: AuthenticationState::Checking,
            keeps_credential: false,
            calls: CalledBox::Page,
            hold_expired: false,
        };
        let decide = |facts: AdoptionFacts| {
            [
                AuthenticationState::Checking,
                AuthenticationState::Disconnected,
                AuthenticationState::Paired,
                AuthenticationState::Unpaired,
            ]
            .map(|state| CredentialAdoption::decide(AdoptionFacts { state, ..facts }))
        };
        assert_eq!(decide(facts), [Wait, Wait, Adopt, AdmitStreams]);
        assert_eq!(
            decide(AdoptionFacts {
                calls: CalledBox::OtherWithoutCredential,
                ..facts
            }),
            [Wait, Wait, Adopt, AdmitStreams],
            "the app may move to the page's box"
        );
        assert_eq!(
            decide(AdoptionFacts {
                calls: CalledBox::OtherWithCredential,
                ..facts
            }),
            [AdmitStreams, AdmitStreams, Adopt, AdmitStreams],
            "no other box admits the app by the cookie"
        );
        assert_eq!(
            decide(AdoptionFacts {
                keeps_credential: true,
                ..facts
            }),
            [AdmitStreams; 4]
        );
        assert_eq!(
            decide(AdoptionFacts {
                hold_expired: true,
                ..facts
            }),
            [AdmitStreams; 4],
            "streams that waited too long keep the cookie's pairing"
        );
    }

    #[test]
    fn a_window_rides_on_the_cookie_once_it_opens_streams_to_the_pages_box() {
        assert!(may_ride_on_cookie(true, false));
        assert!(!may_ride_on_cookie(true, true), "its streams still wait");
        assert!(
            !may_ride_on_cookie(false, false),
            "it calls another box with that box's credential"
        );
    }

    #[test]
    fn preparing_to_pair_ends_with_the_hold() {
        use std::future::{pending, ready};

        let timed_out = before_expiry(pending::<Result<(), _>>(), ready(())).now_or_never();
        assert!(matches!(
            timed_out,
            Some(Err(DeviceCredentialError::TimedOut))
        ));
        let prepared = before_expiry(ready(Ok(7)), ready(())).now_or_never();
        assert!(matches!(prepared, Some(Ok(7))));
    }

    #[test]
    fn a_pairing_that_ends_after_the_hold_is_kept_and_leaves_the_cookies_pairing() {
        use crate::shared::streaming::stream_hold::held_streams_released;

        let (finish, pairing) = futures_channel::oneshot::channel::<u32>();
        let pairing = pairing.map(|paired| paired.map_err(|_| RequestError::Transport));
        let hold = BoundedHold::new(std::future::ready(()));
        let kept = std::cell::Cell::new(None);
        let mut ended = Box::pin(pair_to_the_end(
            pairing,
            Some(hold),
            |credential| {
                kept.set(Some(*credential));
                Ok(())
            },
            || true,
        ));

        assert!((&mut ended).now_or_never().is_none());
        assert!(
            held_streams_released().is_none(),
            "streams open at the limit"
        );
        finish.send(7).unwrap();
        assert!(matches!(
            ended.now_or_never(),
            Some(Ok(CookiePairing::MayCarryStreams))
        ));
        assert_eq!(kept.get(), Some(7));
    }

    #[test]
    fn the_cookies_pairing_is_replaced_only_while_no_stream_rides_on_it() {
        let end = |hold, calls_page_box| {
            pair_to_the_end(
                std::future::ready(Ok::<_, RequestError>(7)),
                hold,
                |_| Ok(()),
                || calls_page_box,
            )
            .now_or_never()
            .unwrap()
            .unwrap()
        };
        let held = || Some(BoundedHold::new(std::future::pending()));
        assert_eq!(end(held(), true), CookiePairing::Replaced);
        assert_eq!(end(None, false), CookiePairing::Replaced);
        assert_eq!(end(None, true), CookiePairing::MayCarryStreams);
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
