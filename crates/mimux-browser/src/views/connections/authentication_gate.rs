use std::{cell::Cell, rc::Rc};

use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use leptos_router::NavigateOptions;
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::{
    MachineName,
    connections::{
        ConnectionAuthentication, ConnectionAuthenticationAccess, ConnectionCredential,
        ConnectionLabel, ConnectionOrigin, PAIRING_URL_FRAGMENT_PARAMETER, PairedDeviceId,
        PairingCredential, PairingGrant, SETUP_URL_FRAGMENT_PARAMETER, WorkspaceGateway,
        build_identity::{BuildIdentity, BuildOrder},
        client_start::PageRestartReason,
        parse_pairing_url,
        wake_relay::WakeRelay,
    },
    sleep_hold::SleepHolds,
};
use mimux_ui_contracts::test_ids;
use mimux_wire::pb::ErrorReason;

mod install_before_pairing;

use install_before_pairing::InstallBeforePairing;

use super::{
    connection_status::AuthenticationState,
    contract_reload::{reload_for_contract, reload_reaches_new_client},
    device_credential,
    device_lock::{DeviceLock, LockAnswer},
    gateway::Gateway,
    gateway_choice::BOX_CHECK_TIMEOUT_MS,
    gateway_monitor::follow_gateway_reachability,
    page_start::{record_page_restart, report_page_start},
    pair_device,
    pasted_pairing::PastedPairing,
    version_notice::{self, VersionMismatch},
    workspace_boxes,
};
use crate::{
    shared::{
        app_shell,
        browser_storage::{BrowserStorageKey, local_storage},
        clipboard,
        deadline::{TimedOut, within},
        foreground::ForegroundContext,
        grpc::RequestError,
        snapshot_store::SnapshotStore,
        ui::{
            button::{Button, ButtonType, ButtonVariant},
            field_label::FieldLabel,
            lucide_icon::LucideIcon,
            text_input::{TextInput, TextInputSurface},
        },
        unsaved_changes::use_guarded_navigate,
        wire_contract::WireContractCheck,
    },
    views::files::upload_file::constraints::provide_reported_upload_limit,
};

const PAIRED_STORAGE_KEY: BrowserStorageKey<PairedMarker> = BrowserStorageKey::new("mimux.paired");
/// The server contract this tab last reloaded for, in session storage.
const CONTRACT_RELOAD_STORAGE_KEY: &str = "mimux.contractReload";

/// Presence of a previous pairing; the marker is not a credential.
struct PairedMarker;

impl std::str::FromStr for PairedMarker {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        (value == "true").then_some(Self).ok_or(())
    }
}

impl std::fmt::Display for PairedMarker {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("true")
    }
}

#[derive(Clone)]
struct PairingEntry {
    credential: String,
    setup: bool,
}

impl PairingEntry {
    /// The code a pairing link brought, which the install screen shows so the Home Screen app,
    /// whose storage is separate from the browser's, can pair with it; a setup link brings none.
    fn linked_code(&self) -> Option<PairingCredential> {
        (!self.setup)
            .then(|| PairingCredential::parse(self.credential.clone()).ok())
            .flatten()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ConnectionSession {
    pub state: RwSignal<AuthenticationState>,
    pub device_id: RwSignal<Option<PairedDeviceId>>,
    /// How the box the app calls differs from this client, while it was built from other
    /// protobuf definitions.
    pub version_mismatch: Signal<Option<VersionMismatch>>,
    /// What holds the box the app calls awake, as its last pairing check said.
    pub sleep_holds: Signal<SleepHolds>,
    pub initial_grant: RwSignal<Option<PairingGrant>>,
    pub refresh: RwSignal<u32>,
    /// A pairing check is running.
    pub checking: Signal<bool>,
    install_first: RwSignal<bool>,
    /// The code the page's pairing link brought, kept after the link leaves the address bar.
    linked_code: StoredValue<Option<PairingCredential>>,
    credential: RwSignal<String>,
    label: RwSignal<String>,
    pending: RwSignal<bool>,
    /// The last check's or pairing's failure, cleared when either starts again.
    pub error: RwSignal<Option<String>>,
    pair: Callback<(PairingCredential, ConnectionLabel)>,
}

impl ConnectionSession {
    /// Checks the pairing again, clearing the previous failure so its outcome reads as new.
    pub(super) fn retry(self) {
        self.error.try_set(None);
        self.refresh
            .try_update(|value| *value = value.wrapping_add(1));
    }
}

fn take_connection_entry() -> (Option<PairingEntry>, Option<PairingGrant>) {
    let Some(window) = web_sys::window() else {
        return (None, None);
    };
    let location = window.location();
    let fragment = location.hash().unwrap_or_default();
    let parameters = url::form_urlencoded::parse(fragment.trim_start_matches('#').as_bytes())
        .collect::<std::collections::HashMap<_, _>>();
    let entry = parameters
        .get(SETUP_URL_FRAGMENT_PARAMETER)
        .map(|credential| PairingEntry {
            credential: credential.to_string(),
            setup: true,
        })
        .or_else(|| {
            parameters
                .get(PAIRING_URL_FRAGMENT_PARAMETER)
                .map(|credential| PairingEntry {
                    credential: credential.to_string(),
                    setup: false,
                })
        });
    let grant = parameters
        .get("grant_url")
        .zip(parameters.get("grant_expires"))
        .and_then(|(url, expires)| {
            let (origin, credential) = parse_pairing_url(url).ok()?;
            Some(PairingGrant {
                origin,
                credential,
                expires_at_unix_seconds: expires.parse().ok()?,
            })
        });
    if entry.is_some() || grant.is_some() {
        let path = format!(
            "{}{}",
            location.pathname().unwrap_or_default(),
            location.search().unwrap_or_default()
        );
        if let Ok(history) = window.history() {
            let state = history.state().unwrap_or(wasm_bindgen::JsValue::NULL);
            let _ = history.replace_state_with_url(&state, "", Some(&path));
        }
    }
    (entry, grant)
}

/// The marker, or the device credential the app keeps, shows an earlier pairing.
fn paired_before() -> bool {
    device_credential::device_credential().is_some()
        || local_storage()
            .and_then(|storage| PAIRED_STORAGE_KEY.read(&storage).ok().flatten())
            .is_some()
}

fn remember_pairing(paired: bool) {
    if let Some(storage) = local_storage() {
        if paired {
            let _ = PAIRED_STORAGE_KEY.write(&storage, &PairedMarker);
        } else {
            let _ = PAIRED_STORAGE_KEY.remove(&storage);
        }
    }
}

type CheckedAuthentication = (u32, Result<AuthenticationCheck, RequestError>);

fn version_mismatch(
    authentication: LocalResource<CheckedAuthentication>,
) -> Signal<Option<VersionMismatch>> {
    let app = version_notice::app_build();
    Signal::derive(move || {
        authentication.with(|checked| match checked {
            Some((_, Ok(check))) => VersionMismatch::detect(
                mimux_wire::WIRE_CONTRACT,
                check.server_contract.as_deref(),
                app.clone(),
                check.server_build.clone(),
                check.origin.clone(),
            ),
            Some((_, Err(_))) | None => None,
        })
    })
}

fn gateway_sleep_holds(authentication: LocalResource<CheckedAuthentication>) -> Signal<SleepHolds> {
    Signal::derive(move || {
        authentication.with(|checked| match checked {
            Some((_, Ok(check))) => check.sleep_holds,
            Some((_, Err(_))) | None => SleepHolds::default(),
        })
    })
}

/// Reloads a page whose own server now speaks another wire contract, unless it runs an older build
/// than the app, at most once per contract, once the service worker holds the shell that server
/// serves. `reloading` holds while one
/// prepares, and a failed preparation leaves the next check to try again.
fn reload_for_checked_contract(
    calls_page_box: bool,
    result: &Result<AuthenticationCheck, RequestError>,
    reloading: &Rc<Cell<bool>>,
) {
    let (Some(window), Ok(check)) = (web_sys::window(), result) else {
        return;
    };
    let Some(server_contract) = check.server_contract.clone() else {
        return;
    };
    let storage = window.session_storage().ok().flatten();
    let reloaded_for = storage
        .as_ref()
        .and_then(|storage| storage.get_item(CONTRACT_RELOAD_STORAGE_KEY).ok().flatten());
    let server_order = match (&check.server_build, version_notice::app_build()) {
        (Some(server), Some(app)) => server.order_against(&app),
        _ => BuildOrder::Unordered,
    };
    if !reload_for_contract(
        calls_page_box,
        mimux_wire::WIRE_CONTRACT,
        &server_contract,
        server_order,
        reloaded_for.as_deref(),
    ) || reloading.get()
    {
        return;
    }
    // Without a record the guard cannot stop a loop, so a page without storage does not reload.
    let Some(storage) = storage else {
        return;
    };
    reloading.set(true);
    let reloading = Rc::clone(reloading);
    let page_box = check.origin.clone();
    spawn_local(async move {
        let reloads = reload_reaches_new_client(app_shell::cache_newest(&page_box).await)
            && storage
                .set_item(CONTRACT_RELOAD_STORAGE_KEY, &server_contract)
                .is_ok();
        if !reloads {
            reloading.set(false);
            return;
        }
        record_page_restart(PageRestartReason::ServerContractChanged);
        if window.location().reload().is_err() {
            reloading.set(false);
        }
    });
}

/// Reloads onto the client the box at `source` serves once the service worker holds it under the
/// page's own address, as the user asked; false when the worker could not fetch it in time or the
/// reload did not start.
pub(crate) async fn reload_onto_client_of(source: &ConnectionOrigin) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    if !reload_reaches_new_client(app_shell::cache_newest(source).await) {
        return false;
    }
    record_page_restart(PageRestartReason::ServerContractChanged);
    window.location().reload().is_ok()
}

/// Reports how this page started once its server recognizes the pairing, from within the gate.
pub(crate) fn report_page_start_once_paired() {
    let session = expect_context::<ConnectionSession>();
    let client = expect_context::<MimuxClient>();
    Effect::new(move || {
        if session.state.get() == AuthenticationState::Paired {
            report_page_start(&client);
        }
    });
}

/// Brings the app back after a pairing or an outage: a new pairing starts over from Home, and a
/// box that answers again refreshes every query and stream in place.
fn restore_application(previous: AuthenticationState) {
    match previous {
        AuthenticationState::Unpaired => {
            let Some(window) = web_sys::window() else {
                return;
            };
            record_page_restart(PageRestartReason::Paired);
            let _ = window.location().set_href("/");
        }
        AuthenticationState::Disconnected => {
            expect_context::<QueryClient>().invalidate_all_queries();
            expect_context::<ForegroundContext>().reconnect();
        }
        AuthenticationState::Checking | AuthenticationState::Paired => {}
    }
}

#[component]
pub(crate) fn AuthenticationGate(children: ChildrenFn) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let (entry, grant) = take_connection_entry();
    let entry = StoredValue::new(entry);
    let initial_grant = RwSignal::new(grant);
    let gateway = expect_context::<Gateway>();
    let remembered = paired_before();
    let install_first = RwSignal::new(!remembered && phone_browser());
    // A snapshot proves an earlier pairing too, so the app draws it while the check runs.
    let ready = RwSignal::new(remembered || expect_context::<SnapshotStore>().has_saved_data());
    let state = RwSignal::new(AuthenticationState::Checking);
    let device_id = RwSignal::new(None);
    let refresh = RwSignal::new(0_u32);
    let checked_generation = RwSignal::new(None);
    let linked_code = StoredValue::new(
        entry.with_value(|entry| entry.as_ref().and_then(PairingEntry::linked_code)),
    );
    let initial_credential = entry
        .get_value()
        .map_or_else(String::new, |entry| entry.credential);
    let credential = RwSignal::new(initial_credential);
    let label = RwSignal::new(t_string!(i18n, connections.my_phone).to_owned());
    let pending = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let navigate = use_guarded_navigate();
    let first_check = StoredValue::new(true);
    let upload_limit = provide_reported_upload_limit();
    let contract_reloading = Rc::new(Cell::new(false));
    let authentication = authentication_checks(client, gateway, refresh, entry);
    Effect::new(move || {
        let Some((generation, result)) = authentication.get() else {
            return;
        };
        if generation != refresh.get_untracked() {
            return;
        }
        checked_generation.set(Some(generation));
        // A setup link's pairing spent its code, so its credential is kept before a reload.
        learn_from_check(gateway, upload_limit, &result);
        reload_for_checked_contract(gateway.is_page_box(), &result, &contract_reloading);
        let first = first_check.get_value();
        first_check.set_value(false);
        match result.map(|check| check.device_id) {
            Ok(Some(device)) => {
                install_first.set(false);
                credential.set(String::new());
                device_id.set(Some(device));
                error.set(None);
                remember_pairing(true);
                entry.set_value(None);
                let previous = state.get_untracked();
                state.set(AuthenticationState::Paired);
                restore_application(previous);
            }
            Ok(None) => {
                device_id.set(None);
                error.set(None);
                remember_pairing(false);
                state.set(AuthenticationState::Unpaired);
                if first && (!remembered || entry.get_value().is_some()) {
                    navigate("/settings/connections", NavigateOptions::default());
                }
            }
            Err(failure) => {
                state.set(authentication_failed(&failure, gateway, entry, device_id));
                error.set(Some(super::report_connection_error(
                    "checking browser pairing failed",
                    i18n.get_locale(),
                    &failure,
                )));
            }
        }
        ready.set(true);
    });
    let pair = pairing_callback(gateway, entry, pending, error, refresh);
    let session = ConnectionSession {
        state,
        device_id,
        version_mismatch: version_mismatch(authentication),
        sleep_holds: gateway_sleep_holds(authentication),
        initial_grant,
        refresh,
        checking: Signal::derive(move || checked_generation.get() != Some(refresh.get())),
        install_first,
        linked_code,
        credential,
        label,
        pending,
        error,
        pair,
    };
    provide_context(session);
    let contract_check = wire_contract_check(checked_generation, refresh);
    contract_check.register();
    provide_context(contract_check);
    // A pairing link pairs with the page's box, so the app stays there.
    let at_launch = entry.with_value(Option::is_none);
    provide_context(follow_gateway_reachability(session, gateway, at_launch));
    view! {
        <Show when=move || ready.get() fallback=AuthenticationPending>
            {children()}
        </Show>
    }
}

/// Holds the application's geometry while the first pairing check of a new app runs.
#[component]
fn AuthenticationPending() -> impl IntoView {
    view! {
        <main id="app" data-testid="application-root" aria-busy="true">
            <crate::shared::ui::skeleton::SkeletonScreen />
        </main>
    }
}

/// Rechecks authentication on request; a check in flight already answers it.
fn wire_contract_check(
    checked_generation: RwSignal<Option<u32>>,
    refresh: RwSignal<u32>,
) -> WireContractCheck {
    WireContractCheck::new(Callback::new(move |()| {
        if checked_generation.get_untracked() == Some(refresh.get_untracked()) {
            refresh.update(|value| *value = value.wrapping_add(1));
        }
    }))
}

/// Forgets a pairing the box the app calls rejected, and the lock of a device it no longer
/// recognizes, and returns the state `failure` proves.
fn authentication_failed(
    failure: &RequestError,
    gateway: Gateway,
    entry: StoredValue<Option<PairingEntry>>,
    device_id: RwSignal<Option<PairedDeviceId>>,
) -> AuthenticationState {
    if *failure == RequestError::Unauthenticated
        || failure.has_api_reason(ErrorReason::PairingInvalid)
    {
        entry.set_value(None);
        device_id.set(None);
        remember_pairing(false);
        if let Some(lock) = use_context::<DeviceLock>() {
            lock.learn(&gateway.origin_untracked(), LockAnswer::Unpaired);
        }
        AuthenticationState::Unpaired
    } else {
        AuthenticationState::Disconnected
    }
}

/// Pairs with the page's box, whose pairing codes the app's own address names, and keeps the
/// device credential it returns for every box.
fn pairing_callback(
    gateway: Gateway,
    entry: StoredValue<Option<PairingEntry>>,
    pending: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    refresh: RwSignal<u32>,
) -> Callback<(PairingCredential, ConnectionLabel)> {
    let i18n = use_i18n();
    Callback::new(move |(credential, label)| {
        if pending.get_untracked() {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = match Gateway::client_for(&gateway.page()) {
                Ok(client) => pair_device::execute_for_credential(&client, credential, label).await,
                Err(_) => Err(RequestError::Transport),
            };
            if pending.is_disposed() {
                return;
            }
            pending.set(false);
            match result {
                Ok(credential) => {
                    keep_paired_credential(gateway, Some(&credential));
                    workspace_boxes::remember_last_gateway(&gateway.page());
                    entry.set_value(None);
                    refresh.update(|value| *value = value.wrapping_add(1));
                }
                Err(failure) => error.set(Some(super::report_connection_error(
                    "pairing this browser failed",
                    i18n.get_locale(),
                    &failure,
                ))),
            }
        });
    })
}

/// Keeps what a check of the box the app calls taught: its upload limit, the credential a setup
/// link's pairing returned, the box's name, its workspace's other boxes, its wake relay, and this
/// device's lock; a box that holds the device locked teaches only its wake relay.
fn learn_from_check(
    gateway: Gateway,
    upload_limit: crate::views::files::upload_file::constraints::UploadLimitReport,
    result: &Result<AuthenticationCheck, RequestError>,
) {
    upload_limit.report(
        result
            .as_ref()
            .ok()
            .and_then(|check| check.upload_size_bytes_max),
    );
    if let Ok(check) = result {
        keep_paired_credential(gateway, check.paired_credential.as_ref());
        gateway.learn_from_answer(
            &check.origin,
            check.lock,
            check.machine.as_ref(),
            &check.peers,
            check.wake_relay.as_ref(),
        );
        if let Some(lock) = use_context::<DeviceLock>() {
            lock.learn(&check.origin, check.lock);
        }
    }
}

/// Keeps the credential a pairing returned for every box, and sends it from now on.
fn keep_paired_credential(gateway: Gateway, credential: Option<&ConnectionCredential>) {
    let Some(credential) = credential else {
        return;
    };
    match device_credential::store_device_credential(credential) {
        Ok(()) => gateway.refresh_credential(),
        Err(error) => {
            crate::shared::error::log_error("keeping the device credential failed", error);
        }
    }
}

type AuthenticationChecks = LocalResource<(u32, Result<AuthenticationCheck, RequestError>)>;

/// Checks this app's pairing with the box it calls whenever `refresh` changes.
fn authentication_checks(
    client: MimuxClient,
    gateway: Gateway,
    refresh: RwSignal<u32>,
    entry: StoredValue<Option<PairingEntry>>,
) -> AuthenticationChecks {
    LocalResource::new(move || {
        let generation = refresh.get();
        let origin = gateway.origin_untracked();
        let authentication = authenticate(client.clone(), origin, entry.get_value());
        async move { (generation, authentication.await) }
    })
}

#[derive(Clone)]
struct AuthenticationCheck {
    /// The box that answered.
    origin: ConnectionOrigin,
    device_id: Option<PairedDeviceId>,
    /// Absent from servers that predate reporting it.
    server_contract: Option<String>,
    server_build: Option<BuildIdentity>,
    upload_size_bytes_max: Option<u64>,
    machine: Option<MachineName>,
    peers: Vec<WorkspaceGateway>,
    /// What holds the answering box's sleep off.
    sleep_holds: SleepHolds,
    wake_relay: Option<WakeRelay>,
    /// What the box said about this device's lock.
    lock: LockAnswer,
    /// The credential a setup link's pairing returned.
    paired_credential: Option<ConnectionCredential>,
}

/// Checks this app's pairing within a reachability check's deadline, pairing it first through a
/// setup link's code.
async fn authenticate(
    client: MimuxClient,
    origin: ConnectionOrigin,
    entry: Option<PairingEntry>,
) -> Result<AuthenticationCheck, RequestError> {
    let operation = async {
        let authentication = client.connection_authentication().await?;
        let ConnectionAuthentication {
            access,
            wire_contract,
            upload_size_bytes_max,
            server_build,
        } = authentication;
        let mut check = AuthenticationCheck {
            origin,
            device_id: None,
            server_contract: wire_contract,
            server_build,
            upload_size_bytes_max,
            machine: None,
            peers: Vec::new(),
            sleep_holds: SleepHolds::default(),
            wake_relay: None,
            lock: LockAnswer::from_access(&access),
            paired_credential: None,
        };
        match access {
            ConnectionAuthenticationAccess::Authenticated {
                device,
                machine,
                workspace_peers,
                sleep_holds,
                wake_relay,
                lock: _,
            } => {
                check.device_id = Some(device.ok_or(RequestError::InvalidResponse)?);
                check.machine = machine;
                check.peers = workspace_peers;
                check.sleep_holds = sleep_holds;
                check.wake_relay = wake_relay;
            }
            ConnectionAuthenticationAccess::Locked {
                device,
                machine,
                wake_relay,
            } => {
                check.device_id = Some(device);
                check.machine = Some(machine);
                check.wake_relay = wake_relay;
            }
            ConnectionAuthenticationAccess::Unauthenticated => {
                let Some(entry) = entry.filter(|entry| entry.setup) else {
                    return Ok(check);
                };
                let credential = PairingCredential::parse(entry.credential)
                    .map_err(|_| RequestError::InvalidResponse)?;
                let label = ConnectionLabel::parse("Local browser".to_owned())
                    .map_err(|_| RequestError::InvalidResponse)?;
                let paired =
                    pair_device::execute_for_credential(&client, credential, label).await?;
                check.paired_credential = Some(paired);
                let authentication = client.connection_authentication().await?;
                if let ConnectionAuthenticationAccess::Authenticated {
                    device, machine, ..
                } = authentication.access
                {
                    check.device_id = device;
                    check.machine = machine;
                }
            }
        }
        Ok(check)
    };
    match within(BOX_CHECK_TIMEOUT_MS, operation).await {
        Ok(result) => result,
        Err(TimedOut) => Err(RequestError::Timeout),
    }
}

#[component]
pub(super) fn PairingForm() -> impl IntoView {
    let i18n = use_i18n();
    let session = expect_context::<ConnectionSession>();
    let install_first = session.install_first;
    view! {
        <div
            class="connection-section"
            data-testid=test_ids::CONNECTION_STATUS.value()
            data-connection-state=move || session.state.get().as_str()
        >
            <Show when=move || {
                install_first.get() && session.state.get() == AuthenticationState::Unpaired
            }>
                <InstallBeforePairing session />
            </Show>
            <Show when=move || {
                !install_first.get() || session.state.get() != AuthenticationState::Unpaired
            }>
                <h2 class="connection-title">
                    {move || {
                        if session.state.get() == AuthenticationState::Disconnected {
                            t_string!(i18n, connections.disconnected)
                        } else {
                            t_string!(i18n, connections.connect_computer)
                        }
                    }}
                </h2>
                <Show when=move || session.state.get() == AuthenticationState::Unpaired>
                    <p class="connection-description">
                        {t_string!(i18n, connections.pairing_instructions)}
                    </p>
                    <p class="connection-description">
                        {t_string!(i18n, connections.browser_access)}
                    </p>
                    <PairingFields session />
                </Show>
                <Show when=move || session.state.get() == AuthenticationState::Disconnected>
                    <p class="connection-description">
                        {t_string!(i18n, connections.offline_hint)}
                    </p>
                    <Button
                        loading=session.checking
                        on_click=Callback::new(move |()| session.retry())
                    >
                        {t_string!(i18n, connections.reconnect)}
                    </Button>
                    {move || {
                        session
                            .error
                            .get()
                            .map(|message| {
                                view! {
                                    <p role="alert" class="connection-error">
                                        {message}
                                    </p>
                                }
                            })
                    }}
                </Show>
            </Show>
        </div>
    }
}

#[component]
fn PairingFields(session: ConnectionSession) -> impl IntoView {
    let i18n = use_i18n();
    let attempted = RwSignal::new(false);
    let credential = Signal::derive(move || {
        PairingCredential::parse(session.credential.get().trim().to_owned()).ok()
    });
    let label = Signal::derive(move || ConnectionLabel::parse(session.label.get()).ok());
    let credential_error = Signal::derive(move || {
        (attempted.get() && credential.with(Option::is_none))
            .then(|| t_string!(i18n, connections.code_error).to_owned())
    });
    let label_error = Signal::derive(move || {
        (attempted.get() && label.with(Option::is_none))
            .then(|| t_string!(i18n, connections.name_error).to_owned())
    });
    let paste_notice = RwSignal::new(None::<PasteNotice>);
    let paste_message = move || {
        paste_notice.with(|notice| {
            notice.as_ref().map(|notice| match notice {
                PasteNotice::NoCode => t_string!(i18n, connections.paste_no_code).to_owned(),
                PasteNotice::OtherOrigin(origin) => {
                    t_string!(
                        i18n,
                        connections.paste_other_origin,
                        origin = origin.as_str()
                    )
                }
                PasteNotice::Unreadable => t_string!(i18n, connections.paste_unreadable).to_owned(),
            })
        })
    };
    let paste = paste_and_pair(session, attempted, label, paste_notice);
    view! {
        <form
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                if session.pending.get_untracked() {
                    return;
                }
                attempted.set(true);
                if let (Some(credential), Some(label)) = (
                    credential.get_untracked(),
                    label.get_untracked(),
                ) {
                    session.pair.run((credential, label));
                }
            }
        >
            <fieldset class="ui-form-panel" disabled=move || session.pending.get()>
                <div class="connection-field">
                    <FieldLabel
                        for_id="pairing-code-input"
                        label=t_string!(i18n, connections.code)
                        hint=t_string!(i18n, connections.code_hint)
                    />
                    <div class="connection-code-entry">
                        <TextInput
                            id="pairing-code-input"
                            name="pairing-code"
                            value=session.credential
                            on_input=Callback::new(move |value| {
                                session.credential.set(value);
                                session.error.set(None);
                                paste_notice.set(None);
                            })
                            placeholder="000000"
                            aria_label=t_string!(i18n, connections.code)
                            max_length=6
                            input_mode="numeric"
                            autocomplete="one-time-code"
                            required=true
                            surface=TextInputSurface::Raised
                            error=credential_error
                        />
                        {clipboard::clipboard_read_supported()
                            .then(|| {
                                view! {
                                    <Button
                                        variant=ButtonVariant::Secondary
                                        on_click=paste
                                        test_id="pairing-paste-code"
                                    >
                                        <LucideIcon icon=icondata::LuClipboardPaste size=16 />
                                        {t_string!(i18n, connections.paste_code)}
                                    </Button>
                                }
                            })}
                        {move || {
                            session
                                .error
                                .get()
                                .map(|message| {
                                    view! {
                                        <p role="alert" class="connection-code-notice">
                                            {message}
                                        </p>
                                    }
                                })
                        }}
                        {move || {
                            paste_message()
                                .map(|message| {
                                    view! {
                                        <p
                                            role="alert"
                                            class="connection-code-notice"
                                            data-testid="pairing-paste-notice"
                                        >
                                            {message}
                                        </p>
                                    }
                                })
                        }}
                    </div>
                </div>
                <div class="connection-field">
                    <FieldLabel
                        for_id="pairing-browser-name"
                        label=t_string!(i18n, connections.browser_name)
                        hint=t_string!(i18n, connections.browser_name_hint)
                    />
                    <TextInput
                        id="pairing-browser-name"
                        name="browser-name"
                        value=session.label
                        on_input=Callback::new(move |value| {
                            session.label.set(value);
                            session.error.set(None);
                        })
                        placeholder=t_string!(i18n, connections.my_phone)
                        aria_label=t_string!(i18n, connections.browser_name)
                        max_length=80
                        required=true
                        surface=TextInputSurface::Raised
                        error=label_error
                    />
                </div>
                <Button
                    button_type=ButtonType::Submit
                    loading=session.pending
                    test_id="pair-confirm"
                >
                    {t_string!(i18n, connections.pair_browser)}
                </Button>
            </fieldset>
        </form>
    }
}

/// Why a paste did not pair, shown under the code field until the user types.
#[derive(Clone, Debug)]
enum PasteNotice {
    NoCode,
    /// The pasted link pairs with this other box, not the one that served the app.
    OtherOrigin(ConnectionOrigin),
    /// The browser refused or did not finish the clipboard read.
    Unreadable,
}

/// Reads the clipboard within the tap's user activation, which iOS requires, and pairs with a
/// code it finds for the page's box.
fn paste_and_pair(
    session: ConnectionSession,
    attempted: RwSignal<bool>,
    label: Signal<Option<ConnectionLabel>>,
    paste_notice: RwSignal<Option<PasteNotice>>,
) -> Callback<()> {
    let gateway = expect_context::<Gateway>();
    Callback::new(move |()| {
        if session.pending.get_untracked() {
            return;
        }
        let request = clipboard::request_clipboard_read();
        paste_notice.set(None);
        spawn_local(async move {
            let text = match request {
                Ok(request) => request.resolve().await,
                Err(error) => Err(error),
            };
            if paste_notice.is_disposed() {
                return;
            }
            let pasted = match text {
                Ok(text) => PastedPairing::from_text(&text, &gateway.page()),
                Err(error) => {
                    crate::shared::error::log_error("reading the pairing code failed", error);
                    paste_notice.set(Some(PasteNotice::Unreadable));
                    return;
                }
            };
            let Some(code) = pasted_code(pasted, paste_notice) else {
                return;
            };
            session.credential.set(code.expose().to_owned());
            session.error.set(None);
            attempted.set(true);
            if let Some(label) = label.get_untracked() {
                session.pair.run((code, label));
            }
        });
    })
}

/// The code a paste found, or none after saying why under the code field.
fn pasted_code(
    pasted: PastedPairing,
    paste_notice: RwSignal<Option<PasteNotice>>,
) -> Option<PairingCredential> {
    let notice = match pasted {
        PastedPairing::Code(code) => return Some(code),
        PastedPairing::OtherOrigin(origin) => PasteNotice::OtherOrigin(origin),
        PastedPairing::NoCode => PasteNotice::NoCode,
    };
    paste_notice.set(Some(notice));
    None
}

fn phone_browser() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let standalone = window
        .match_media("(display-mode: standalone)")
        .ok()
        .flatten()
        .is_some_and(|media| media.matches());
    let narrow_touch = window
        .match_media("(max-width: 767px) and (pointer: coarse)")
        .ok()
        .flatten()
        .is_some_and(|media| media.matches());
    window.is_secure_context() && !standalone && narrow_touch
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::PairingCredential;

    use super::PairingEntry;

    fn entry(credential: &str, setup: bool) -> PairingEntry {
        PairingEntry {
            credential: credential.to_owned(),
            setup,
        }
    }

    #[test]
    fn only_a_pairing_links_code_reaches_the_install_screen() {
        let linked = entry("123456", false).linked_code();

        assert_eq!(
            linked.as_ref().map(PairingCredential::expose),
            Some("123456")
        );
        assert!(entry("123456", true).linked_code().is_none());
        assert!(entry("12345x", false).linked_code().is_none());
    }
}
