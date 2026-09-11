use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb;

use super::{
    authentication_gate::{AuthenticationState, ConnectionSession, PairingForm},
    pairing_code::PairingCode,
};
use crate::shared::ui::{
    app_bar::AppBar,
    button::{Button, ButtonVariant},
    card::Card,
    eyebrow::Eyebrow,
    screen::Screen,
    screen_body::{ScreenBody, ScreenBodyPresentation},
    select::{Select, SelectOption},
    toggle::Toggle,
};

#[derive(Clone, Copy)]
struct ConnectionControls {
    client: StoredValue<MimuxClient>,
    refresh: RwSignal<u32>,
    devices_refresh: RwSignal<u32>,
    busy: RwSignal<bool>,
    error: RwSignal<Option<String>>,
    grant: RwSignal<Option<pb::IssuePairingCredentialResponse>>,
}

enum ConnectionAction {
    EnableLan,
    DisableLan,
    Pair(String),
    EnableTailscale,
    DisableTailscale,
    Revoke(String),
}

impl ConnectionControls {
    fn run(self, action: ConnectionAction) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.error.set(None);
        if matches!(action, ConnectionAction::Pair(_)) {
            self.grant.set(None);
        }
        let mut client = self.client.get_value().connections();
        spawn_local(async move {
            let result = perform_action(&mut client, action).await;
            if self.busy.is_disposed() {
                return;
            }
            self.busy.set(false);
            self.refresh.update(|value| *value = value.wrapping_add(1));
            self.devices_refresh
                .update(|value| *value = value.wrapping_add(1));
            match result {
                Ok(Some(grant)) => self.grant.set(Some(grant)),
                Ok(None) => {}
                Err(error) => self
                    .error
                    .set(Some(super::connection_error_message(&error))),
            }
        });
    }
}

#[component]
pub(crate) fn ConnectionsView(on_back: Callback<()>) -> impl IntoView {
    let session = expect_context::<ConnectionSession>();
    let controls = ConnectionControls {
        client: StoredValue::new(expect_context::<MimuxClient>()),
        refresh: RwSignal::new(0),
        devices_refresh: RwSignal::new(0),
        busy: RwSignal::new(false),
        error: RwSignal::new(None),
        grant: RwSignal::new(session.initial_grant.get_untracked()),
    };
    session.initial_grant.set(None);
    view! {
        <Screen>
            <AppBar title="Connections" on_back />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Show
                    when=move || session.state.get() == AuthenticationState::Paired
                    fallback=move || {
                        view! {
                            <Show when=move || session.state.get() != AuthenticationState::Checking>
                                <Card>
                                    <PairingForm />
                                </Card>
                            </Show>
                        }
                    }
                >
                    {move || {
                        controls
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
                    <ConnectionSettings controls />
                    <PairedBrowsers controls />
                </Show>
            </ScreenBody>
        </Screen>
    }
}

#[component]
fn ConnectionSettings(controls: ConnectionControls) -> impl IntoView {
    let selected = RwSignal::new(String::new());
    let status = LocalResource::new(move || {
        controls.refresh.get();
        let mut client = controls.client.get_value().connections();
        async move {
            let status = client
                .get_connection_status(request(pb::GetConnectionStatusRequest {}))
                .await?
                .into_inner();
            let tailscale = client
                .get_tailscale_access(request(pb::GetTailscaleAccessRequest {}))
                .await?
                .into_inner();
            Ok::<_, tonic::Status>((status, tailscale))
        }
    });
    view! {
        {move || match status.get() {
            Some(Ok((status, tailscale))) => {
                view! { <ConnectionSettingsLoaded status tailscale controls selected /> }.into_any()
            }
            Some(Err(error)) => {
                view! {
                    <p role="alert" class="connection-error">
                        {super::connection_error_message(&error)}
                    </p>
                }
                    .into_any()
            }
            None => {
                view! { <p class="connection-description">"Loading connections..."</p> }.into_any()
            }
        }}
    }
}

#[component]
fn ConnectionSettingsLoaded(
    status: pb::GetConnectionStatusResponse,
    tailscale: pb::GetTailscaleAccessResponse,
    controls: ConnectionControls,
    selected: RwSignal<String>,
) -> impl IntoView {
    let lan = status.lan.unwrap_or_default();
    let lan_enabled = lan.enabled;
    let https = match &tailscale.state {
        Some(pb::get_tailscale_access_response::State::HttpsOrigin(origin)) => Some(origin.clone()),
        _ => None,
    };
    let https_enabled = https.is_some();
    let https_available = https_enabled
        || matches!(
            tailscale.state,
            Some(pb::get_tailscale_access_response::State::Available(true))
        );
    let mut addresses = Vec::new();
    if let Some(origin) = &https {
        addresses.push((origin.clone(), format!("Anywhere · {origin}")));
    }
    if lan_enabled {
        addresses.extend(
            lan.ip_origins
                .iter()
                .map(|origin| (origin.clone(), format!("Same network · {origin}"))),
        );
    }
    let choices = StoredValue::new(addresses);
    let address = Signal::derive(move || {
        choices.with_value(|choices| {
            choices
                .iter()
                .find(|(origin, _)| origin == &selected.get())
                .or_else(|| choices.first())
                .map_or_else(String::new, |(origin, _)| origin.clone())
        })
    });
    let options = Signal::derive(move || {
        choices.with_value(|choices| {
            choices
                .iter()
                .map(|(origin, label)| SelectOption::new(origin.clone(), label.clone(), false))
                .collect()
        })
    });
    let tailscale_note = match tailscale.state {
        Some(
            pb::get_tailscale_access_response::State::Conflict(reason)
            | pb::get_tailscale_access_response::State::Unavailable(reason),
        ) => reason,
        _ if https_enabled => "Connect from other networks using Tailscale.".to_owned(),
        _ => "Use Tailscale for a secure connection away from home.".to_owned(),
    };
    view! {
        <Card>
            <div class="connection-section">
                <div class="connection-pair-header">
                    <div>
                        <h1 class="connection-heading">"Connect a device"</h1>
                        <p class="connection-description">
                            "Create a code for another phone or browser."
                        </p>
                    </div>
                    <Button
                        loading=controls.busy
                        disabled=Signal::derive(move || address.get().is_empty())
                        test_id="create-pairing-code"
                        on_click=Callback::new(move |()| {
                            controls.run(ConnectionAction::Pair(address.get_untracked()));
                        })
                    >
                        "Pair a device"
                    </Button>
                </div>
                <Show
                    when=move || !address.get().is_empty()
                    fallback=|| {
                        view! {
                            <p class="connection-description">
                                "Turn on network access below to pair a device."
                            </p>
                        }
                    }
                >
                    <label class="connection-description" for="pairing-address">
                        "Connection address"
                    </label>
                    <Select
                        id="pairing-address"
                        options
                        selected_value=address
                        aria_label="Connection address"
                        disabled=controls.busy
                        on_change=Callback::new(move |value| selected.set(value))
                    />
                </Show>
                {move || {
                    controls
                        .grant
                        .get()
                        .map(|grant| {
                            view! {
                                <PairingCode
                                    grant
                                    on_paired=Callback::new(move |()| {
                                        controls
                                            .devices_refresh
                                            .update(|value| *value = value.wrapping_add(1));
                                    })
                                />
                            }
                        })
                }}
            </div>
        </Card>
        <Eyebrow>"Network access"</Eyebrow>
        <Card>
            <div class="connection-setting-row">
                <div>
                    <h2 class="connection-heading">"Local network"</h2>
                    <p class="connection-description">
                        "Connect through the same Wi-Fi or router."
                    </p>
                </div>
                <Toggle
                    checked=Signal::derive(move || lan_enabled)
                    aria_label="Local network access"
                    aria_busy=controls.busy
                    on_change=Callback::new(move |enabled| {
                        controls
                            .run(
                                if enabled {
                                    ConnectionAction::EnableLan
                                } else {
                                    ConnectionAction::DisableLan
                                },
                            );
                    })
                />
            </div>
            <div class="connection-setting-row">
                <div>
                    <h2 class="connection-heading">"Tailscale HTTPS"</h2>
                    <p class="connection-description">{tailscale_note}</p>
                </div>
                <Toggle
                    checked=Signal::derive(move || https_enabled)
                    aria_label="Tailscale HTTPS"
                    disabled=Signal::derive(move || !https_available)
                    aria_busy=controls.busy
                    on_change=Callback::new(move |enabled| {
                        controls
                            .run(
                                if enabled {
                                    ConnectionAction::EnableTailscale
                                } else {
                                    ConnectionAction::DisableTailscale
                                },
                            );
                    })
                />
            </div>
            <details class="connection-section">
                <summary class="connection-description">"Addresses and troubleshooting"</summary>
                <p class="connection-description">
                    {format!("This computer: {}", status.local_origin)}
                </p>
                {choices
                    .get_value()
                    .into_iter()
                    .map(|(origin, _)| view! { <p class="connection-address">{origin}</p> })
                    .collect_view()}
                {lan.error.map(|error| view! { <p class="connection-error">{error}</p> })}
                <p class="connection-description">
                    "Local HTTP is unencrypted. If an address does not load, check the computer's firewall and your router's device isolation settings."
                </p>
            </details>
        </Card>
    }
}

async fn perform_action(
    client: &mut pb::connection_service_client::ConnectionServiceClient<
        mimux_client::ClientTransport,
    >,
    action: ConnectionAction,
) -> Result<Option<pb::IssuePairingCredentialResponse>, tonic::Status> {
    match action {
        ConnectionAction::EnableLan => {
            client
                .enable_lan_access(request(pb::EnableLanAccessRequest { port: None }))
                .await?;
        }
        ConnectionAction::DisableLan => {
            client
                .disable_lan_access(request(pb::DisableLanAccessRequest {}))
                .await?;
        }
        ConnectionAction::Pair(origin) => {
            let grant = client
                .issue_pairing_credential(request(pb::IssuePairingCredentialRequest { origin }))
                .await?
                .into_inner();
            return Ok(Some(grant));
        }
        ConnectionAction::EnableTailscale => {
            client
                .enable_tailscale_access(request(pb::EnableTailscaleAccessRequest {}))
                .await?;
        }
        ConnectionAction::DisableTailscale => {
            client
                .disable_tailscale_access(request(pb::DisableTailscaleAccessRequest {}))
                .await?;
        }
        ConnectionAction::Revoke(device_id) => {
            client
                .revoke_paired_device(request(pb::RevokePairedDeviceRequest { device_id }))
                .await?;
        }
    }
    Ok::<_, tonic::Status>(None)
}

#[component]
fn PairedBrowsers(controls: ConnectionControls) -> impl IntoView {
    let devices = LocalResource::new(move || {
        controls.devices_refresh.get();
        let mut client = controls.client.get_value().connections();
        async move {
            client
                .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
                .await
                .map(|response| response.into_inner().devices)
        }
    });
    view! {
        <Eyebrow>"Paired devices"</Eyebrow>
        <Card>
            <div class="connection-section">
                <p class="connection-description">
                    "Devices with access to your terminals and files."
                </p>
                {move || match devices.get() {
                    Some(Ok(devices)) if devices.is_empty() => {
                        view! { <p class="connection-description">"No browsers are paired."</p> }
                            .into_any()
                    }
                    Some(Ok(devices)) => {
                        devices
                            .into_iter()
                            .map(|device| {
                                let id = device.device_id;
                                view! {
                                    <div class="connection-device">
                                        <div>
                                            <p>{device.label}</p>
                                            <p class="connection-description">{device.origin}</p>
                                        </div>
                                        <Button
                                            variant=ButtonVariant::Danger
                                            loading=controls.busy
                                            on_click=Callback::new(move |()| {
                                                controls.run(ConnectionAction::Revoke(id.clone()));
                                            })
                                        >
                                            "Revoke"
                                        </Button>
                                    </div>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }
                    Some(Err(error)) => {
                        view! {
                            <p class="connection-error">
                                {super::connection_error_message(&error)}
                            </p>
                        }
                            .into_any()
                    }
                    None => {
                        view! { <p class="connection-description">"Loading paired browsers..."</p> }
                            .into_any()
                    }
                }}
            </div>
        </Card>
    }
}
