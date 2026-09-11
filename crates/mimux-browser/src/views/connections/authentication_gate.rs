use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::{use_location, use_navigate};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb;

use crate::shared::ui::{
    button::{Button, ButtonVariant},
    text_input::TextInput,
};

const PAIRED_STORAGE_KEY: &str = "mimux.paired";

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

#[derive(Clone, Copy)]
pub(super) struct ConnectionSession {
    pub state: RwSignal<AuthenticationState>,
    pub initial_grant: RwSignal<Option<pb::IssuePairingCredentialResponse>>,
    refresh: RwSignal<u32>,
    credential: RwSignal<String>,
    label: RwSignal<String>,
    pending: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    pair: Callback<()>,
}

fn take_connection_entry() -> (
    Option<PairingEntry>,
    Option<pb::IssuePairingCredentialResponse>,
) {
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
            parameters.get("pair").map(|credential| PairingEntry {
                credential: credential.to_string(),
                setup: false,
            })
        });
    let grant = parameters
        .get("grant_url")
        .zip(parameters.get("grant_expires"))
        .and_then(|(url, expires)| {
            let (origin, credential) = url.split_once("/#pair=")?;
            mimux_models::connections::ConnectionOrigin::parse(origin).ok()?;
            mimux_models::connections::PairingCredential::parse(credential.to_owned()).ok()?;
            Some(pb::IssuePairingCredentialResponse {
                url: url.to_string(),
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

fn paired_before() -> bool {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(PAIRED_STORAGE_KEY).ok().flatten())
        .as_deref()
        == Some("true")
}

fn remember_pairing(paired: bool) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        if paired {
            let _ = storage.set_item(PAIRED_STORAGE_KEY, "true");
        } else {
            let _ = storage.remove_item(PAIRED_STORAGE_KEY);
        }
    }
}

fn restore_application(previous: AuthenticationState) {
    let Some(window) = web_sys::window() else {
        return;
    };
    match previous {
        AuthenticationState::Unpaired => {
            let _ = window.location().set_href("/");
        }
        AuthenticationState::Disconnected => {
            let _ = window.location().reload();
        }
        AuthenticationState::Checking | AuthenticationState::Paired => {}
    }
}

#[component]
pub(crate) fn AuthenticationGate(children: ChildrenFn) -> impl IntoView {
    let client = expect_context::<MimuxClient>();
    let (entry, grant) = take_connection_entry();
    let entry = StoredValue::new(entry);
    let initial_grant = RwSignal::new(grant);
    let remembered = paired_before();
    let ready = RwSignal::new(remembered);
    let state = RwSignal::new(AuthenticationState::Checking);
    let refresh = RwSignal::new(0_u32);
    let credential = RwSignal::new(
        entry
            .get_value()
            .map_or_else(String::new, |entry| entry.credential),
    );
    let label = RwSignal::new("My phone".to_owned());
    let pending = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let navigate = use_navigate();
    let first_check = StoredValue::new(true);
    let authentication = LocalResource::new({
        let client = client.clone();
        move || {
            refresh.get();
            authenticate(client.connections(), entry.get_value())
        }
    });
    Effect::new(move || {
        let Some(result) = authentication.get() else {
            return;
        };
        let first = first_check.get_value();
        first_check.set_value(false);
        match result {
            Ok(true) => {
                remember_pairing(true);
                entry.set_value(None);
                let previous = state.get_untracked();
                state.set(AuthenticationState::Paired);
                restore_application(previous);
            }
            Ok(false) => {
                remember_pairing(false);
                state.set(AuthenticationState::Unpaired);
                if first && (!remembered || entry.get_value().is_some()) {
                    navigate(
                        "/settings/connections",
                        leptos_router::NavigateOptions::default(),
                    );
                }
            }
            Err(failure) => {
                let next = if failure.code() == tonic::Code::Unauthenticated {
                    entry.set_value(None);
                    AuthenticationState::Unpaired
                } else {
                    AuthenticationState::Disconnected
                };
                state.set(next);
                error.set(Some(super::connection_error_message(&failure)));
            }
        }
        ready.set(true);
    });
    let pair = pairing_callback(client, entry, credential, label, pending, error, refresh);
    provide_context(ConnectionSession {
        state,
        initial_grant,
        refresh,
        credential,
        label,
        pending,
        error,
        pair,
    });
    view! {
        <Show
            when=move || ready.get()
            fallback=|| {
                view! { <main id="app" data-testid="application-root" aria-busy="true"></main> }
            }
        >
            {children()}
        </Show>
    }
}

fn pairing_callback(
    client: MimuxClient,
    entry: StoredValue<Option<PairingEntry>>,
    credential: RwSignal<String>,
    label: RwSignal<String>,
    pending: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    refresh: RwSignal<u32>,
) -> Callback<()> {
    Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        let mut client = client.connections();
        let credential = credential.get_untracked().trim().to_owned();
        let label = label.get_untracked();
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let operation =
                client.pair_device(request(pb::PairDeviceRequest { credential, label }));
            let timeout = gloo_timers::future::TimeoutFuture::new(8_000);
            futures_util::pin_mut!(operation, timeout);
            let result = match futures_util::future::select(operation, timeout).await {
                futures_util::future::Either::Left((result, _)) => result,
                futures_util::future::Either::Right(_) => Err(tonic::Status::unavailable(
                    "The computer did not respond. Reconnect and try again.",
                )),
            };
            if pending.is_disposed() {
                return;
            }
            pending.set(false);
            match result {
                Ok(_) => {
                    entry.set_value(None);
                    refresh.update(|value| *value = value.wrapping_add(1));
                }
                Err(failure) => error.set(Some(super::connection_error_message(&failure))),
            }
        });
    })
}

async fn authenticate(
    mut client: pb::connection_service_client::ConnectionServiceClient<
        mimux_client::ClientTransport,
    >,
    entry: Option<PairingEntry>,
) -> Result<bool, tonic::Status> {
    let operation = async {
        let authenticated = client
            .get_connection_authentication(request(pb::GetConnectionAuthenticationRequest {}))
            .await?
            .into_inner()
            .authenticated;
        if !authenticated && let Some(entry) = entry.filter(|entry| entry.setup) {
            client
                .pair_device(request(pb::PairDeviceRequest {
                    credential: entry.credential,
                    label: "Local browser".to_owned(),
                }))
                .await?;
            return Ok(true);
        }
        Ok(authenticated)
    };
    let timeout = gloo_timers::future::TimeoutFuture::new(4_000);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((result, _)) => result,
        futures_util::future::Either::Right(_) => {
            Err(tonic::Status::unavailable("The computer is disconnected."))
        }
    }
}

#[component]
pub(crate) fn ConnectionNotice() -> impl IntoView {
    let session = expect_context::<ConnectionSession>();
    let location = use_location();
    view! {
        <Show when=move || {
            location.pathname.get() != "/settings/connections"
                && matches!(
                    session.state.get(),
                    AuthenticationState::Unpaired | AuthenticationState::Disconnected
                )
        }>
            <aside class="connection-notice" role="status">
                <span>
                    {move || {
                        if session.state.get() == AuthenticationState::Unpaired {
                            "Pair this browser to connect."
                        } else {
                            "Your computer is disconnected"
                        }
                    }}
                </span>
                <a href="/settings/connections" class="underline">
                    "Connections"
                </a>
                <button
                    type="button"
                    class="underline"
                    on:click=move |_| {
                        session.refresh.update(|value| *value = value.wrapping_add(1));
                    }
                >
                    "Reconnect"
                </button>
            </aside>
        </Show>
    }
}

#[component]
pub(super) fn PairingForm() -> impl IntoView {
    let session = expect_context::<ConnectionSession>();
    let install_first = RwSignal::new(phone_browser());
    view! {
        <div class="connection-section">
            <Show when=move || {
                install_first.get() && session.state.get() == AuthenticationState::Unpaired
            }>
                <div data-testid="install-before-pairing" class="connection-section">
                    <h1 class="connection-heading">"Add Mimux to your Home Screen first"</h1>
                    <p class="connection-description">
                        "Open Mimux from its Home Screen icon, then enter the pairing code. This avoids pairing twice."
                    </p>
                    <ol class="connection-install-steps">
                        <li>
                            "On iPhone, open Share, choose Add to Home Screen, and keep Open as Web App enabled."
                        </li>
                        <li>
                            "On Android, open the browser menu and choose Install app or Add to Home screen."
                        </li>
                        <li>"Launch Mimux from the new icon and enter your code."</li>
                    </ol>
                    <Button
                        variant=ButtonVariant::Secondary
                        on_click=Callback::new(move |()| install_first.set(false))
                    >
                        "Continue in browser"
                    </Button>
                </div>
            </Show>
            <Show when=move || {
                !install_first.get() || session.state.get() != AuthenticationState::Unpaired
            }>
                <h1 class="connection-heading">
                    {move || {
                        if session.state.get() == AuthenticationState::Disconnected {
                            "Your computer is disconnected"
                        } else {
                            "Connect to your computer"
                        }
                    }}
                </h1>
                <Show when=move || session.state.get() == AuthenticationState::Unpaired>
                    <p class="connection-description">
                        "Run mimux connect on your computer, or choose Pair a device in Connections. Enter the six-digit code here."
                    </p>
                    <p class="connection-description">
                        "This browser will have access to your computer's terminals and files."
                    </p>
                    <label class="connection-description" for="pairing-code-input">
                        "Pairing code"
                    </label>
                    <TextInput
                        id="pairing-code-input"
                        value=session.credential
                        on_input=Callback::new(move |value| session.credential.set(value))
                        placeholder="000000"
                        aria_label="Pairing code"
                        max_length=6
                        input_mode="numeric"
                        autocomplete="one-time-code"
                    />
                    <label class="connection-description" for="pairing-browser-name">
                        "Browser name"
                    </label>
                    <TextInput
                        id="pairing-browser-name"
                        value=session.label
                        on_input=Callback::new(move |value| session.label.set(value))
                        placeholder="My phone"
                        aria_label="Browser name"
                        max_length=80
                    />
                    <Button on_click=session.pair loading=session.pending test_id="pair-confirm">
                        "Pair browser"
                    </Button>
                </Show>
                <Show when=move || session.state.get() == AuthenticationState::Disconnected>
                    <p class="connection-description">
                        "Bring your computer online to use terminals and files. Your browser settings remain available."
                    </p>
                    <Button on_click=Callback::new(move |()| {
                        session.refresh.update(|value| *value = value.wrapping_add(1));
                    })>"Reconnect"</Button>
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
    !standalone && narrow_touch
}
