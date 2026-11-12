use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_client::{MimuxClient, request};
use mimux_i18n::use_i18n;
use mimux_models::connections::{
    ConnectionLabel, PAIRING_URL_FRAGMENT_PARAMETER, PairedDeviceId, PairingCredential,
    PairingGrant, client_start::PageRestartReason, parse_pairing_url,
};
use mimux_ui_contracts::test_ids;
use mimux_wire::pb::{self, ErrorReason};

use super::{
    computer_launch::LaunchReachability,
    computer_monitor::follow_computer_reachability,
    computers::ComputerSelection,
    contract_reload::reload_for_contract,
    page_start::{record_page_restart, report_page_start},
    pair_device,
};
use crate::{
    shared::{
        browser_storage::{BrowserStorageKey, local_storage},
        grpc::RequestError,
        ui::{
            button::{Button, ButtonType, ButtonVariant},
            field_label::FieldLabel,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AuthenticationState {
    Checking,
    Paired,
    Unpaired,
    Disconnected,
}

impl AuthenticationState {
    /// Names the state for browser tests, independent of the displayed copy.
    const fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Paired => "paired",
            Self::Unpaired => "unpaired",
            Self::Disconnected => "disconnected",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ConnectionSession {
    pub state: RwSignal<AuthenticationState>,
    pub device_id: RwSignal<Option<PairedDeviceId>>,
    /// The computer was built from other protobuf definitions than this client.
    pub different_version: Signal<bool>,
    pub initial_grant: RwSignal<Option<PairingGrant>>,
    pub refresh: RwSignal<u32>,
    checking: Signal<bool>,
    install_first: RwSignal<bool>,
    credential: RwSignal<String>,
    label: RwSignal<String>,
    pending: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    pair: Callback<(PairingCredential, ConnectionLabel)>,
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
        .get("setup")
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
            let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
        }
    }
    (entry, grant)
}

/// Saved computers were paired before they were saved; the marker covers the page's server.
fn paired_before(computer: &ComputerSelection) -> bool {
    !computer.is_page_computer()
        || local_storage()
            .and_then(|storage| PAIRED_STORAGE_KEY.read(&storage).ok().flatten())
            .is_some()
}

fn remember_pairing(computer: &ComputerSelection, paired: bool) {
    if !computer.is_page_computer() {
        return;
    }
    if let Some(storage) = local_storage() {
        if paired {
            let _ = PAIRED_STORAGE_KEY.write(&storage, &PairedMarker);
        } else {
            let _ = PAIRED_STORAGE_KEY.remove(&storage);
        }
    }
}

type CheckedAuthentication = (u32, Result<AuthenticationCheck, RequestError>);

fn reports_other_contract(authentication: LocalResource<CheckedAuthentication>) -> Signal<bool> {
    Signal::derive(move || {
        authentication.with(|checked| {
            matches!(checked, Some((_, Ok(check))) if check.server_contract != mimux_wire::WIRE_CONTRACT)
        })
    })
}

/// Reloads a page whose own server now speaks another wire contract, at most once per contract.
fn reload_for_checked_contract(
    computer: &ComputerSelection,
    result: &Result<AuthenticationCheck, RequestError>,
) -> bool {
    let (Some(window), Ok(check)) = (web_sys::window(), result) else {
        return false;
    };
    let server_contract = check.server_contract.as_str();
    let storage = window.session_storage().ok().flatten();
    let reloaded_for = storage
        .as_ref()
        .and_then(|storage| storage.get_item(CONTRACT_RELOAD_STORAGE_KEY).ok().flatten());
    if !reload_for_contract(
        computer.is_page_computer(),
        mimux_wire::WIRE_CONTRACT,
        server_contract,
        reloaded_for.as_deref(),
    ) {
        return false;
    }
    // Without a record the guard cannot stop a loop, so a page without storage does not reload.
    let Some(storage) = storage else {
        return false;
    };
    if storage
        .set_item(CONTRACT_RELOAD_STORAGE_KEY, server_contract)
        .is_err()
    {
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

fn restore_application(previous: AuthenticationState) {
    let Some(window) = web_sys::window() else {
        return;
    };
    match previous {
        AuthenticationState::Unpaired => {
            record_page_restart(PageRestartReason::Paired);
            let _ = window.location().set_href("/");
        }
        AuthenticationState::Disconnected => {
            record_page_restart(PageRestartReason::ConnectionRestored);
            let _ = window.location().reload();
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
    let computer = StoredValue::new(expect_context::<ComputerSelection>());
    let remembered = computer.with_value(paired_before);
    let install_first = RwSignal::new(!remembered && phone_browser());
    let ready = RwSignal::new(remembered);
    let state = RwSignal::new(AuthenticationState::Checking);
    let device_id = RwSignal::new(None);
    let refresh = RwSignal::new(0_u32);
    let checked_generation = RwSignal::new(None);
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
    let authentication = authentication_checks(client.clone(), refresh, entry);
    Effect::new(move || {
        let Some((generation, result)) = authentication.get() else {
            return;
        };
        if generation != refresh.get_untracked() {
            return;
        }
        checked_generation.set(Some(generation));
        if computer.with_value(|computer| reload_for_checked_contract(computer, &result)) {
            return;
        }
        let first = first_check.get_value();
        first_check.set_value(false);
        upload_limit.report(
            result
                .as_ref()
                .ok()
                .and_then(|check| check.upload_size_bytes_max),
        );
        match result.map(|check| check.device_id) {
            Ok(Some(device)) => {
                install_first.set(false);
                credential.set(String::new());
                device_id.set(Some(device));
                error.set(None);
                computer.with_value(|computer| remember_pairing(computer, true));
                entry.set_value(None);
                let previous = state.get_untracked();
                state.set(AuthenticationState::Paired);
                restore_application(previous);
            }
            Ok(None) => {
                device_id.set(None);
                error.set(None);
                computer.with_value(|computer| remember_pairing(computer, false));
                state.set(AuthenticationState::Unpaired);
                if first && (!remembered || entry.get_value().is_some()) {
                    navigate("/settings/connections", NavigateOptions::default());
                }
            }
            Err(failure) => {
                state.set(computer.with_value(|computer| {
                    authentication_failed(&failure, computer, entry, device_id)
                }));
                error.set(Some(super::report_connection_error(
                    "checking browser pairing failed",
                    i18n.get_locale(),
                    &failure,
                )));
            }
        }
        ready.set(true);
    });
    let pair = pairing_callback(client, entry, pending, error, refresh);
    let session = ConnectionSession {
        state,
        device_id,
        different_version: reports_other_contract(authentication),
        initial_grant,
        refresh,
        checking: Signal::derive(move || checked_generation.get() != Some(refresh.get())),
        install_first,
        credential,
        label,
        pending,
        error,
        pair,
    };
    provide_context(session);
    provide_context(wire_contract_check(checked_generation, refresh));
    provide_context(follow_computer_reachability(session));
    view! {
        <Show when=move || ready.get() fallback=AuthenticationPending>
            {children()}
        </Show>
    }
}

#[component]
fn AuthenticationPending() -> impl IntoView {
    view! { <main id="app" data-testid="application-root" aria-busy="true"></main> }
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

/// Forgets a pairing the server rejected and returns the state `failure` proves.
fn authentication_failed(
    failure: &RequestError,
    computer: &ComputerSelection,
    entry: StoredValue<Option<PairingEntry>>,
    device_id: RwSignal<Option<PairedDeviceId>>,
) -> AuthenticationState {
    if *failure == RequestError::Unauthenticated
        || failure.has_api_reason(ErrorReason::PairingInvalid)
    {
        entry.set_value(None);
        device_id.set(None);
        remember_pairing(computer, false);
        AuthenticationState::Unpaired
    } else {
        AuthenticationState::Disconnected
    }
}

fn pairing_callback(
    client: MimuxClient,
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
        let client = client.clone();
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = pair_device::execute(&client, credential, label).await;
            if pending.is_disposed() {
                return;
            }
            pending.set(false);
            match result {
                Ok(()) => {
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

type AuthenticationChecks = LocalResource<(u32, Result<AuthenticationCheck, RequestError>)>;

/// Checks this app's pairing whenever `refresh` changes, starting from the launch check's answer.
fn authentication_checks(
    client: MimuxClient,
    refresh: RwSignal<u32>,
    entry: StoredValue<Option<PairingEntry>>,
) -> AuthenticationChecks {
    let launch_answer = StoredValue::new(
        use_context::<LaunchReachability>().and_then(|launch| launch.authentication),
    );
    LocalResource::new(move || {
        let generation = refresh.get();
        let launch_answer = launch_answer.try_update_value(Option::take).flatten();
        let authentication = authenticate(client.connections(), entry.get_value(), launch_answer);
        async move { (generation, authentication.await) }
    })
}

#[derive(Clone)]
struct AuthenticationCheck {
    device_id: Option<PairedDeviceId>,
    server_contract: String,
    upload_size_bytes_max: Option<u64>,
}

/// Checks this app's pairing, starting from `launch_answer` when the launch check already asked.
async fn authenticate(
    mut client: pb::connection_service_client::ConnectionServiceClient<
        mimux_client::ClientTransport,
    >,
    entry: Option<PairingEntry>,
    launch_answer: Option<pb::GetConnectionAuthenticationResponse>,
) -> Result<AuthenticationCheck, RequestError> {
    let operation = async {
        let authentication = match launch_answer {
            Some(answer) => answer,
            None => client
                .get_connection_authentication(request(pb::GetConnectionAuthenticationRequest {}))
                .await?
                .into_inner(),
        };
        let upload_size_bytes_max = authentication.upload_size_bytes_max;
        let server_contract = authentication.wire_contract;
        let device_id = if authentication.authenticated {
            authentication
                .device_id
                .ok_or(RequestError::InvalidResponse)?
        } else if let Some(entry) = entry.filter(|entry| entry.setup) {
            client
                .pair_device(request(pb::PairDeviceRequest {
                    credential: entry.credential,
                    label: "Local browser".to_owned(),
                }))
                .await?
                .into_inner()
                .device_id
        } else {
            return Ok(AuthenticationCheck {
                device_id: None,
                server_contract,
                upload_size_bytes_max,
            });
        };
        let device_id =
            PairedDeviceId::parse(device_id).map_err(|_| RequestError::InvalidResponse)?;
        Ok(AuthenticationCheck {
            device_id: Some(device_id),
            server_contract,
            upload_size_bytes_max,
        })
    };
    let timeout = gloo_timers::future::TimeoutFuture::new(4_000);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => Err(RequestError::Timeout),
    }
}

#[component]
pub(crate) fn ConnectionNotice() -> impl IntoView {
    let i18n = use_i18n();
    let session = expect_context::<ConnectionSession>();
    let location = use_location();
    let navigate = use_guarded_navigate();
    let open_connections = Callback::new(move |()| {
        navigate(
            "/settings/connections",
            leptos_router::NavigateOptions::default(),
        );
    });
    let selection = expect_context::<ComputerSelection>();
    let unanswering_computer = StoredValue::new(
        selection
            .has_alternatives()
            .then(|| super::computers::computer_name(&selection.selected).to_owned()),
    );
    let different_version = move || {
        location.pathname.get() != "/settings/connections"
            && session.state.get() == AuthenticationState::Paired
            && session.different_version.get()
    };
    view! {
        <Show when=different_version>
            <aside class="connection-notice" role="status" data-connection-version="different">
                <span>{t_string!(i18n, connections.different_version_notice)}</span>
            </aside>
        </Show>
        <Show when=move || {
            location.pathname.get() != "/settings/connections"
                && matches!(
                    session.state.get(),
                    AuthenticationState::Unpaired | AuthenticationState::Disconnected
                )
        }>
            <aside
                class="connection-notice"
                role="status"
                data-connection-state=move || session.state.get().as_str()
            >
                <span>
                    {move || {
                        if session.state.get() == AuthenticationState::Unpaired {
                            t_string!(i18n, connections.pair_notice).to_owned()
                        } else {
                            unanswering_computer
                                .with_value(|computer| match computer {
                                    Some(computer) => {
                                        t_string!(
                                            i18n, connections.computer_not_answering, computer = computer.as_str()
                                        )
                                    }
                                    None => t_string!(i18n, connections.disconnected).to_owned(),
                                })
                        }
                    }}
                </span>
                <button
                    type="button"
                    class="connection-notice-action"
                    on:click=move |_| open_connections.run(())
                >
                    {t_string!(i18n, connections.title)}
                </button>
                <button
                    type="button"
                    class="connection-notice-action"
                    disabled=move || session.checking.get()
                    aria-busy=move || session.checking.get().to_string()
                    on:click=move |_| {
                        session.refresh.update(|value| *value = value.wrapping_add(1));
                    }
                >
                    {t_string!(i18n, connections.reconnect)}
                </button>
            </aside>
        </Show>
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
                <div data-testid="install-before-pairing" class="connection-install">
                    <h2 class="connection-title">{t_string!(i18n, connections.install_title)}</h2>
                    <p class="connection-description">
                        {t_string!(i18n, connections.install_hint)}
                    </p>
                    <InstallationGuide />
                    <Button
                        variant=ButtonVariant::Secondary
                        on_click=Callback::new(move |()| install_first.set(false))
                    >
                        {t_string!(i18n, connections.continue_browser)}
                    </Button>
                </div>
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
                    <Show when=move || {
                        web_sys::window().is_some_and(|window| !window.is_secure_context())
                    }>
                        <p class="connection-description">
                            {t_string!(i18n, connections.lan_hint)}
                        </p>
                    </Show>
                    <PairingFields session />
                </Show>
                <Show when=move || session.state.get() == AuthenticationState::Disconnected>
                    <p class="connection-description">
                        {t_string!(i18n, connections.offline_hint)}
                    </p>
                    <Button
                        loading=session.checking
                        on_click=Callback::new(move |()| {
                            session.refresh.update(|value| *value = value.wrapping_add(1));
                        })
                    >
                        {t_string!(i18n, connections.reconnect)}
                    </Button>
                </Show>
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
                    <TextInput
                        id="pairing-code-input"
                        name="pairing-code"
                        value=session.credential
                        on_input=Callback::new(move |value| {
                            session.credential.set(value);
                            session.error.set(None);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallPlatform {
    Apple,
    Android,
    Other,
}

impl InstallPlatform {
    fn from_browser(user_agent: &str, touch_points: i32) -> Self {
        if user_agent.contains("iPhone")
            || user_agent.contains("iPad")
            || user_agent.contains("iPod")
            || (user_agent.contains("Macintosh") && touch_points > 1)
        {
            Self::Apple
        } else if user_agent.contains("Android") {
            Self::Android
        } else {
            Self::Other
        }
    }
}

#[component]
fn InstallationGuide() -> impl IntoView {
    let i18n = use_i18n();
    let platform = web_sys::window().map_or(InstallPlatform::Other, |window| {
        let navigator = window.navigator();
        InstallPlatform::from_browser(
            &navigator.user_agent().unwrap_or_default(),
            navigator.max_touch_points(),
        )
    });
    view! {
        <InstallPlatformSteps platform />
        <details>
            <summary class="connection-details-toggle">
                {t_string!(i18n, connections.other_device)}
            </summary>
            {(platform != InstallPlatform::Apple)
                .then(|| {
                    view! {
                        <h3 class="connection-heading">
                            {t_string!(i18n, connections.apple_devices)}
                        </h3>
                        <InstallPlatformSteps platform=InstallPlatform::Apple />
                    }
                })}
            {(platform != InstallPlatform::Android)
                .then(|| {
                    view! {
                        <h3 class="connection-heading">"Android"</h3>
                        <InstallPlatformSteps platform=InstallPlatform::Android />
                    }
                })}
        </details>
    }
}

#[component]
fn InstallPlatformSteps(platform: InstallPlatform) -> impl IntoView {
    let i18n = use_i18n();
    let instruction = match platform {
        InstallPlatform::Apple => {
            t_string!(i18n, connections.install_apple)
        }
        InstallPlatform::Android => {
            t_string!(i18n, connections.install_android)
        }
        InstallPlatform::Other => {
            t_string!(i18n, connections.install_other)
        }
    };
    view! {
        <ol class="connection-install-steps">
            <li>{instruction}</li>
            <li>{t_string!(i18n, connections.install_open)}</li>
        </ol>
    }
}

#[cfg(test)]
mod tests {
    use super::InstallPlatform;

    #[test]
    fn installation_instructions_follow_the_device() {
        for agent in ["Mozilla iPhone", "Mozilla iPad", "Mozilla iPod"] {
            assert_eq!(
                InstallPlatform::from_browser(agent, 1),
                InstallPlatform::Apple
            );
        }
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Macintosh", 5),
            InstallPlatform::Apple
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Macintosh", 0),
            InstallPlatform::Other
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Android", 5),
            InstallPlatform::Android
        );
        assert_eq!(
            InstallPlatform::from_browser("Mozilla Linux", 0),
            InstallPlatform::Other
        );
    }
}
