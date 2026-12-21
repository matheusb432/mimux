use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, request};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::connections::{
    ConnectionOrigin, HttpsConnectionOrigin, PairedDeviceId, PairingGrant, TailscaleAccess,
};
use mimux_wire::pb;

use super::{
    authentication_gate::{ConnectionSession, PairingForm},
    connection_log::ConnectionLog,
    connection_status::AuthenticationState,
    connections_tour,
    pairing_code::PairingCode,
    remote_ssh_hosts::RemoteSshHosts,
    secure_access_setup::SecureAccess,
    workspace_boxes_card::WorkspaceBoxesCard,
};
use crate::shared::{
    grpc::RequestError,
    ui::{
        app_bar::AppBar,
        badge::{Badge, BadgeTone},
        button::{Button, ButtonVariant},
        card::Card,
        dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
        eyebrow::Eyebrow,
        icon_button::{IconButton, IconButtonTone, IconButtonVariant},
        loading_ping::LoadingPing,
        lucide_icon::LucideIcon,
        screen::Screen,
        screen_body::{ScreenBody, ScreenBodyPresentation},
        toggle::Toggle,
    },
};

#[derive(Clone, Copy)]
struct ConnectionControls {
    session: ConnectionSession,
    locale: Signal<Locale>,
    client: StoredValue<MimuxClient>,
    refresh: RwSignal<u32>,
    devices_refresh: RwSignal<u32>,
    pending: RwSignal<Option<ConnectionAction>>,
    error: RwSignal<Option<String>>,
    grant: RwSignal<Option<PairingGrant>>,
}

#[derive(Clone, PartialEq, Eq)]
enum ConnectionAction {
    Pair(HttpsConnectionOrigin),
    EnableTailscale,
    DisableTailscale,
    Revoke(PairedDeviceId),
}

impl ConnectionAction {
    const fn changes_network_access(&self) -> bool {
        matches!(self, Self::EnableTailscale | Self::DisableTailscale)
    }
}

impl ConnectionControls {
    fn busy(self) -> Signal<bool> {
        Signal::derive(move || self.pending.with(Option::is_some))
    }

    fn run(self, action: ConnectionAction) {
        let locale = self.locale.get_untracked();
        if self.pending.with_untracked(Option::is_some) {
            return;
        }
        self.pending.set(Some(action.clone()));
        self.error.set(None);
        let mut client = self.client.get_value().connections();
        spawn_local(async move {
            let result = perform_action(&mut client, action.clone())
                .await
                .map_err(RequestError::from)
                .and_then(|grant| {
                    grant
                        .map(PairingGrant::try_from)
                        .transpose()
                        .map_err(|_| RequestError::InvalidResponse)
                });
            if self.pending.is_disposed() {
                return;
            }
            self.pending.set(None);
            match result {
                Ok(Some(grant)) => self.grant.set(Some(grant)),
                Ok(None) => self.refresh_after(&action),
                Err(error) => self.fail(&action, locale, &error),
            }
        });
    }

    fn fail(self, action: &ConnectionAction, locale: Locale, error: &RequestError) {
        self.error.set(Some(super::report_connection_error(
            "changing connections failed",
            locale,
            error,
        )));
        if action.changes_network_access() {
            // A failed change can still apply partially; show the resulting state.
            self.refresh.update(|value| *value = value.wrapping_add(1));
        }
    }

    fn refresh_after(self, action: &ConnectionAction) {
        if let ConnectionAction::Revoke(device_id) = action {
            self.devices_refresh
                .update(|value| *value = value.wrapping_add(1));
            if self.session.device_id.get_untracked().as_ref() == Some(device_id) {
                self.session
                    .refresh
                    .update(|value| *value = value.wrapping_add(1));
            }
        } else {
            self.grant.set(None);
            self.refresh.update(|value| *value = value.wrapping_add(1));
        }
    }
}

#[component]
pub(crate) fn ConnectionsView(on_back: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let session = expect_context::<ConnectionSession>();
    let controls = ConnectionControls {
        session,
        locale: Signal::derive(move || i18n.get_locale()),
        client: StoredValue::new(expect_context::<MimuxClient>()),
        refresh: RwSignal::new(0),
        devices_refresh: RwSignal::new(0),
        pending: RwSignal::new(None),
        error: RwSignal::new(None),
        grant: RwSignal::new(session.initial_grant.get_untracked()),
    };
    session.initial_grant.set(None);
    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, connections.title)
                on_back
                guide=Signal::derive(move || {
                    (session.state.get() == AuthenticationState::Paired)
                        .then_some(connections_tour::CONNECTIONS_TOUR)
                })
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <WorkspaceBoxesCard />
                <Show
                    when=move || session.state.get() == AuthenticationState::Paired
                    fallback=move || {
                        view! {
                            <Show when=move || session.state.get() != AuthenticationState::Checking>
                                <PairingForm />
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
                    <RemoteSshHosts />
                    <ConnectionSettings controls />
                    <PairedBrowsers controls />
                    <ConnectionLog />
                </Show>
            </ScreenBody>
        </Screen>
    }
}

#[component]
fn ConnectionSettings(controls: ConnectionControls) -> impl IntoView {
    let i18n = use_i18n();
    let status = LocalResource::new(move || {
        controls.refresh.get();
        let mut client = controls.client.get_value().connections();
        async move {
            let status = client
                .get_connection_status(request(pb::GetConnectionStatusRequest {}))
                .await
                .map_err(RequestError::from)?
                .into_inner();
            let local_origin = ConnectionOrigin::parse(&status.local_origin)
                .map_err(|_| RequestError::InvalidResponse)?;
            let tailscale = client
                .get_tailscale_access(request(pb::GetTailscaleAccessRequest {}))
                .await
                .map_err(RequestError::from)?
                .into_inner()
                .access
                .and_then(|access| TailscaleAccess::try_from(access).ok())
                .ok_or(RequestError::InvalidResponse)?;
            Ok::<_, RequestError>(ConnectionSnapshot {
                local_origin,
                tailscale,
            })
        }
    });
    view! {
        {move || match status.get() {
            Some(Ok(snapshot)) => {
                view! { <ConnectionSettingsLoaded snapshot controls /> }.into_any()
            }
            Some(Err(error)) => {
                view! {
                    <p role="alert" class="connection-error">
                        {super::report_connection_error(
                            "loading connections failed",
                            i18n.get_locale(),
                            &error,
                        )}
                    </p>
                }
                    .into_any()
            }
            None => view! { <LoadingPing label=t_string!(i18n, connections.loading) /> }.into_any(),
        }}
    }
}

/// Connection state loaded together for one settings render.
#[derive(Clone)]
struct ConnectionSnapshot {
    local_origin: ConnectionOrigin,
    tailscale: TailscaleAccess,
}

#[component]
fn ConnectionSettingsLoaded(
    snapshot: ConnectionSnapshot,
    controls: ConnectionControls,
) -> impl IntoView {
    let i18n = use_i18n();
    let ConnectionSnapshot {
        local_origin,
        tailscale,
    } = snapshot;
    let secure_access = SecureAccess::from(tailscale);
    view! {
        <PairDeviceCard secure_access=secure_access.clone() controls />
        <Eyebrow>{t_string!(i18n, connections.network_access)}</Eyebrow>
        <NetworkAccessCard secure_access local_origin controls />
    }
}

#[component]
fn PairDeviceCard(secure_access: SecureAccess, controls: ConnectionControls) -> impl IntoView {
    let i18n = use_i18n();
    let enabled = matches!(secure_access, SecureAccess::Enabled(_));
    view! {
        <Card attr:data-tour=connections_tour::PAIR_ANCHOR.value()>
            <div class="connection-section">
                <div>
                    <h2 class="connection-heading">
                        {t_string!(i18n, connections.connect_device)}
                    </h2>
                    <p class="connection-description">
                        {if enabled {
                            t_string!(i18n, connections.pair_description)
                        } else {
                            t_string!(i18n, connections.setup_description)
                        }}
                    </p>
                </div>
                <PairingAction secure_access controls />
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
    }
}

#[component]
fn NetworkAccessCard(
    secure_access: SecureAccess,
    local_origin: ConnectionOrigin,
    controls: ConnectionControls,
) -> impl IntoView {
    let enabled = matches!(secure_access, SecureAccess::Enabled(_));
    view! {
        <Card attr:data-tour=connections_tour::NETWORK_ANCHOR.value()>
            <TailscaleAccessRow enabled toggleable=secure_access.can_toggle() controls />
            <TechnicalDetails local_origin secure_access />
        </Card>
    }
}

#[component]
fn TailscaleAccessRow(
    enabled: bool,
    toggleable: bool,
    controls: ConnectionControls,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div class="connection-setting-row">
            <div>
                <h2 class="connection-heading">"Tailscale HTTPS"</h2>
                <p class="connection-description">
                    {if toggleable {
                        t_string!(i18n, connections.tailscale_hint)
                    } else {
                        t_string!(i18n, connections.tailscale_setup_hint)
                    }}
                </p>
            </div>
            <Toggle
                checked=Signal::derive(move || enabled)
                aria_label="Tailscale HTTPS"
                disabled=Signal::derive(move || {
                    !toggleable || controls.pending.with(Option::is_some)
                })
                aria_busy=Signal::derive(move || {
                    controls
                        .pending
                        .with(|action| {
                            matches!(
                                action,
                                Some(
                                    ConnectionAction::EnableTailscale
                                    | ConnectionAction::DisableTailscale,
                                )
                            )
                        })
                })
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
    }
}

#[component]
fn TechnicalDetails(local_origin: ConnectionOrigin, secure_access: SecureAccess) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <details class="connection-section">
            <summary class="connection-details-toggle">
                {t_string!(i18n, connections.technical_details)}
            </summary>
            <p class="connection-description">
                {t_string!(i18n, connections.this_computer, origin = local_origin.as_str())}
            </p>
            {match secure_access {
                SecureAccess::Enabled(origin) => {
                    view! { <p class="connection-address">{origin.as_str().to_owned()}</p> }
                        .into_any()
                }
                SecureAccess::NeedsSetup { diagnostic, .. } => {
                    view! { <p class="connection-description">{diagnostic}</p> }.into_any()
                }
                SecureAccess::Available => ().into_any(),
            }}
        </details>
    }
}

#[component]
fn PairingAction(secure_access: SecureAccess, controls: ConnectionControls) -> impl IntoView {
    let i18n = use_i18n();
    match secure_access {
        SecureAccess::Enabled(origin) => {
            let address = origin.as_str().to_owned();
            let pairing = view! {
                <Show when=move || controls.grant.with(Option::is_none)>
                    <p class="connection-address">{address.clone()}</p>
                </Show>
                <p class="connection-description">{t_string!(i18n, connections.https_hint)}</p>
                <div class="connection-actions">
                    <Button
                        loading=Signal::derive(move || {
                            controls
                                .pending
                                .with(|action| matches!(action, Some(ConnectionAction::Pair(_))))
                        })
                        disabled=controls.busy()
                        test_id="create-pairing-code"
                        on_click=Callback::new(move |()| {
                            controls.run(ConnectionAction::Pair(origin.clone()));
                        })
                    >
                        {t_string!(i18n, connections.pair_device)}
                    </Button>
                </div>
            };
            pairing.into_any()
        }
        SecureAccess::Available => view! {
            <Button
                loading=controls.busy()
                disabled=controls.busy()
                on_click=Callback::new(move |()| {
                    controls.run(ConnectionAction::EnableTailscale);
                })
            >
                {t_string!(i18n, connections.enable_secure_access)}
            </Button>
        }
        .into_any(),
        SecureAccess::NeedsSetup { setup, .. } => view! {
            <p class="connection-description">{setup.summary(i18n.get_locale())}</p>
            <details class="connection-setup">
                <summary class="connection-setup-toggle">
                    {t_string!(i18n, connections.setup_secure_access)}
                </summary>
                <div class="connection-setup-content">
                    <ol class="connection-install-steps">
                        <li>{setup.instruction(i18n.get_locale())}</li>
                        <li>{t_string!(i18n, connections.setup_phone)}</li>
                        <li>{t_string!(i18n, connections.setup_return)}</li>
                    </ol>
                    <Button
                        variant=ButtonVariant::Secondary
                        disabled=controls.busy()
                        on_click=Callback::new(move |()| {
                            controls.refresh.update(|value| *value = value.wrapping_add(1));
                        })
                    >
                        {t_string!(i18n, connections.check_again)}
                    </Button>
                </div>
            </details>
        }
        .into_any(),
    }
}

async fn perform_action(
    client: &mut pb::connection_service_client::ConnectionServiceClient<
        mimux_client::ClientTransport,
    >,
    action: ConnectionAction,
) -> Result<Option<pb::IssuePairingCredentialResponse>, tonic::Status> {
    match action {
        ConnectionAction::Pair(origin) => {
            let grant = client
                .issue_pairing_credential(request(pb::IssuePairingCredentialRequest {
                    origin: origin.as_str().to_owned(),
                    passcode: None,
                }))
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
                .revoke_paired_device(request(pb::RevokePairedDeviceRequest {
                    device_id: device_id.as_str().to_owned(),
                }))
                .await?;
        }
    }
    Ok::<_, tonic::Status>(None)
}

#[component]
fn PairedBrowsers(controls: ConnectionControls) -> impl IntoView {
    let i18n = use_i18n();
    let devices = LocalResource::new(move || {
        controls.devices_refresh.get();
        let mut client = controls.client.get_value().connections();
        async move {
            client
                .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
                .await
                .map_err(RequestError::from)?
                .into_inner()
                .devices
                .into_iter()
                .map(|device| {
                    PairedDeviceId::parse(device.device_id.clone())
                        .map(|id| (id, device))
                        .map_err(|_| RequestError::InvalidResponse)
                })
                .collect::<Result<Vec<_>, _>>()
        }
    });
    view! {
        <Eyebrow>{t_string!(i18n, connections.paired_devices)}</Eyebrow>
        <Card attr:data-tour=connections_tour::DEVICES_ANCHOR.value()>
            <div class="connection-section">
                <p class="connection-description">
                    {t_string!(i18n, connections.paired_devices_hint)}
                </p>
                {move || match devices.get() {
                    Some(Ok(devices)) if devices.is_empty() => {
                        view! {
                            <p class="connection-description">
                                {t_string!(i18n, connections.no_devices)}
                            </p>
                        }
                            .into_any()
                    }
                    Some(Ok(devices)) => {
                        devices
                            .into_iter()
                            .map(|(id, device)| view! { <PairedBrowser controls id device /> })
                            .collect_view()
                            .into_any()
                    }
                    Some(Err(error)) => {
                        view! {
                            <p role="alert" class="connection-error">
                                {super::report_connection_error(
                                    "loading paired devices failed",
                                    i18n.get_locale(),
                                    &error,
                                )}
                            </p>
                        }
                            .into_any()
                    }
                    None => {
                        view! { <LoadingPing label=t_string!(i18n, connections.loading_devices) /> }
                            .into_any()
                    }
                }}
            </div>
        </Card>
    }
}

#[component]
fn PairedBrowser(
    controls: ConnectionControls,
    id: PairedDeviceId,
    device: pb::PairedDevice,
) -> impl IntoView {
    let i18n = use_i18n();
    let current = controls.session.device_id.get_untracked().as_ref() == Some(&id);
    let passcode_required = device.passcode_required;
    let trigger_id = format!("revoke-device-{}", id.as_str());
    let id = StoredValue::new(id);
    let open = RwSignal::new(false);
    let pending = Signal::derive(move || {
        controls.pending.with(|action| {
            matches!(action, Some(ConnectionAction::Revoke(device)) if *device == id.get_value())
        })
    });
    let description = if current {
        t_string!(i18n, connections.revoke_current).to_owned()
    } else {
        t_string!(
            i18n,
            connections.revoke_description,
            device = device.label.clone()
        )
    };
    view! {
        <div class="connection-device">
            <div class="connection-device-details">
                <p class="connection-heading">{device.label}</p>
                {passcode_required
                    .then(|| {
                        view! {
                            <span
                                class="connection-device-passcode"
                                data-testid=mimux_ui_contracts::test_ids::PAIRED_DEVICE_PASSCODE
                                    .value()
                            >
                                <Badge tone=BadgeTone::Accent>
                                    <LucideIcon icon=icondata::LuLock size=12 />
                                    <span>{t_string!(i18n, connections.passcode_device)}</span>
                                </Badge>
                            </span>
                        }
                    })}
                {current
                    .then(|| {
                        view! {
                            <p class="connection-description">
                                {t_string!(i18n, connections.this_browser)}
                            </p>
                        }
                    })}
                <p class="connection-description">{device.origin}</p>
            </div>
            <Button
                variant=ButtonVariant::Secondary
                loading=pending
                disabled=controls.busy()
                test_id=trigger_id.clone()
                on_click=Callback::new(move |()| open.set(true))
            >
                {t_string!(i18n, connections.revoke)}
            </Button>
        </div>
        <ConfirmationDialog open trigger_test_id=trigger_id>
            <ConfirmationDialogContent
                title=t_string!(i18n, connections.revoke_title)
                description=description.clone()
                close_label=t_string!(i18n, connections.revoke_close)
            >
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        tone=IconButtonTone::Danger
                        aria_label=t_string!(i18n, connections.revoke_confirm)
                        disabled=controls.busy()
                        on_click=Callback::new(move |()| {
                            open.set(false);
                            controls.run(ConnectionAction::Revoke(id.get_value()));
                        })
                    >
                        <LucideIcon icon=icondata::LuUnplug size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}
