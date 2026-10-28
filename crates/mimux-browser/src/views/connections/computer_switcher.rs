use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::request;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::connections::{ConnectionLabel, ConnectionOrigin, PairingCredential};
use mimux_wire::pb::{self, ErrorReason};

use super::{
    authentication_gate::ConnectionSession,
    computers::{self, ComputerChange, ComputerChangeError, ComputerSelection},
    pair_device,
};
use crate::shared::{
    grpc::RequestError,
    ui::{
        button::{Button, ButtonType, ButtonVariant},
        card::Card,
        dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
        eyebrow::Eyebrow,
        field_label::FieldLabel,
        icon_button::{IconButton, IconButtonTone, IconButtonVariant},
        lucide_icon::LucideIcon,
        text_input::{TextInput, TextInputSurface, TextInputType},
    },
};

const REVOKE_TIMEOUT_MS: u32 = 4_000;

/// Lists the computers this app can use and pairs another one from its address and code.
#[component]
pub(super) fn ComputerSwitcher() -> impl IntoView {
    let i18n = use_i18n();
    let selection = StoredValue::new(expect_context::<ComputerSelection>());
    let adding = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let computers = selection.with_value(|loaded| {
        loaded
            .computers()
            .cloned()
            .map(|origin| {
                let current = origin == loaded.selected;
                let preferred = origin == loaded.preferred;
                let replaces = (current && loaded.is_fallback())
                    .then(|| computers::computer_name(&loaded.preferred).to_owned());
                let saved = origin != loaded.page;
                view! { <ComputerRow selection origin current preferred replaces saved error /> }
            })
            .collect_view()
    });
    view! {
        <Eyebrow>{t_string!(i18n, connections.computers)}</Eyebrow>
        <Card>
            <div class="connection-section">
                <p class="connection-description">{t_string!(i18n, connections.computers_hint)}</p>
                {computers}
                <Show
                    when=move || adding.get()
                    fallback=move || {
                        view! {
                            <Button
                                variant=ButtonVariant::Secondary
                                on_click=Callback::new(move |()| adding.set(true))
                            >
                                {t_string!(i18n, connections.add_computer)}
                            </Button>
                        }
                    }
                >
                    <AddComputerForm selection error />
                </Show>
                {move || {
                    error
                        .get()
                        .map(|message| {
                            view! {
                                <p role="alert" class="connection-error">
                                    {message}
                                </p>
                            }
                        })
                }}
            </div>
        </Card>
    }
}

#[component]
fn ComputerRow(
    selection: StoredValue<ComputerSelection>,
    origin: ConnectionOrigin,
    current: bool,
    /// Chosen in Connections; the app returns to it when it starts and the computer answers.
    preferred: bool,
    /// The preferred computer this one stands in for while that one does not answer.
    replaces: Option<String>,
    /// Paired from this page rather than the page's own server, so it can be removed.
    saved: bool,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let session = expect_context::<ConnectionSession>();
    let name = computers::computer_name(&origin).to_owned();
    let address = origin.as_str().to_owned();
    let address_attribute = address.clone();
    let origin = StoredValue::new(origin);
    let switch = Callback::new(move |()| {
        error.set(None);
        let result = selection.with_value(|selection| {
            origin
                .with_value(|origin| computers::change(selection, ComputerChange::SwitchTo(origin)))
        });
        if let Err(failure) = result {
            error.set(Some(report_computer_change_error(
                i18n.get_locale(),
                failure,
            )));
        }
    });
    view! {
        <div
            class="connection-device"
            data-computer=address_attribute
            data-current=current.to_string()
        >
            <div class="connection-device-details">
                <p class="connection-heading">{name.clone()}</p>
                {current
                    .then(|| {
                        let status = match &replaces {
                            Some(preferred) => {
                                t_string!(
                                    i18n, connections.fallback_computer, computer = preferred.as_str()
                                )
                            }
                            None => t_string!(i18n, connections.current_computer).to_owned(),
                        };
                        view! {
                            <p class="connection-description">{status}</p>
                            <Show when=move || session.different_version.get()>
                                <p class="connection-error">
                                    {t_string!(i18n, connections.different_version)}
                                </p>
                            </Show>
                        }
                    })}
                {(preferred && !current)
                    .then(|| {
                        view! {
                            <p class="connection-description">
                                {t_string!(i18n, connections.preferred_computer)}
                            </p>
                        }
                    })}
                <p class="connection-description">{address}</p>
            </div>
            <div class="connection-device-actions">
                {(!current)
                    .then(|| {
                        view! {
                            <Button variant=ButtonVariant::Secondary on_click=switch>
                                {t_string!(i18n, connections.switch_computer)}
                            </Button>
                        }
                    })}
                {replaces
                    .is_some()
                    .then(|| {
                        view! {
                            <Button variant=ButtonVariant::Secondary on_click=switch>
                                {t_string!(i18n, connections.keep_computer)}
                            </Button>
                        }
                    })} {saved.then(|| view! { <RemoveComputer selection origin name error /> })}
            </div>
        </div>
    }
}

/// Revokes this app's pairing on a saved computer when it is reachable, then forgets it.
#[component]
fn RemoveComputer(
    selection: StoredValue<ComputerSelection>,
    origin: StoredValue<ConnectionOrigin>,
    name: String,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let open = RwSignal::new(false);
    let pending = RwSignal::new(false);
    let trigger_id = format!("remove-computer-{name}");
    let remove = Callback::new(move |()| {
        open.set(false);
        pending.set(true);
        error.set(None);
        let locale = i18n.get_locale_untracked();
        let selection = selection.get_value();
        let origin = origin.get_value();
        spawn_local(async move {
            revoke_this_device(&origin).await;
            if pending.is_disposed() {
                return;
            }
            let result = computers::change(&selection, ComputerChange::Forget(&origin));
            pending.set(false);
            if let Err(failure) = result {
                error.set(Some(report_computer_change_error(locale, failure)));
            }
        });
    });
    view! {
        <IconButton
            tone=IconButtonTone::Danger
            aria_label=t_string!(i18n, connections.remove_computer)
            aria_busy=pending
            disabled=pending
            test_id=trigger_id.clone()
            on_click=Callback::new(move |()| open.set(true))
        >
            <LucideIcon icon=icondata::LuTrash2 size=20 />
        </IconButton>
        <ConfirmationDialog open trigger_test_id=trigger_id>
            <ConfirmationDialogContent
                title=t_string!(i18n, connections.remove_computer_title, computer = name.clone())
                description=t_string!(
                    i18n, connections.remove_computer_description, computer = name.clone()
                )
                close_label=t_string!(i18n, connections.remove_computer_close)
            >
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        tone=IconButtonTone::Danger
                        aria_label=t_string!(i18n, connections.remove_computer)
                        on_click=remove
                    >
                        <LucideIcon icon=icondata::LuTrash2 size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}

/// Removes this app's device from the computer at `origin`; an unreachable computer keeps it.
async fn revoke_this_device(origin: &ConnectionOrigin) {
    let Some(client) = computers::client_for(origin).ok() else {
        return;
    };
    let mut connections = client.connections();
    let operation = async {
        let device_id = connections
            .get_connection_authentication(request(pb::GetConnectionAuthenticationRequest {}))
            .await?
            .into_inner()
            .device_id;
        if let Some(device_id) = device_id {
            connections
                .revoke_paired_device(request(pb::RevokePairedDeviceRequest { device_id }))
                .await?;
        }
        Ok::<_, tonic::Status>(())
    };
    let timeout = gloo_timers::future::TimeoutFuture::new(REVOKE_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    if let futures_util::future::Either::Left((Err(error), _)) =
        futures_util::future::select(operation, timeout).await
    {
        crate::shared::error::log_error("revoking this app on a removed computer failed", error);
    }
}

#[component]
fn AddComputerForm(
    selection: StoredValue<ComputerSelection>,
    error: RwSignal<Option<String>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let address = RwSignal::new(String::new());
    let code = RwSignal::new(String::new());
    let attempted = RwSignal::new(false);
    let pending = RwSignal::new(false);
    let paired_origin = StoredValue::new(None::<ConnectionOrigin>);
    let origin = Memo::new(move |_| computers::parse_computer_address(&address.get()));
    let credential =
        Signal::derive(move || PairingCredential::parse(code.get().trim().to_owned()).ok());
    let address_error = Signal::derive(move || {
        (attempted.get() && origin.with(Option::is_none))
            .then(|| t_string!(i18n, connections.computer_address_error).to_owned())
    });
    let code_error = Signal::derive(move || {
        (attempted.get() && credential.with(Option::is_none))
            .then(|| t_string!(i18n, connections.code_error).to_owned())
    });
    let submit = move || {
        attempted.set(true);
        let (Some(origin), Some(credential)) = (origin.get_untracked(), credential.get_untracked())
        else {
            return;
        };
        let Ok(label) = ConnectionLabel::parse(t_string!(i18n, connections.my_phone).to_owned())
        else {
            error.set(Some(t_string!(i18n, connections.name_error).to_owned()));
            return;
        };
        let already_paired = paired_origin.with_value(|paired| paired.as_ref() == Some(&origin));
        let locale = i18n.get_locale_untracked();
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = if already_paired {
                Ok(())
            } else {
                match computers::client_for(&origin) {
                    Ok(client) => pair_device::execute(&client, credential, label).await,
                    Err(_) => Err(RequestError::Transport),
                }
            };
            if pending.is_disposed() {
                return;
            }
            pending.set(false);
            match result {
                Ok(()) => {
                    paired_origin.set_value(Some(origin.clone()));
                    let result = selection.with_value(|selection| {
                        computers::change(selection, ComputerChange::SwitchTo(&origin))
                    });
                    if let Err(failure) = result {
                        error.set(Some(report_computer_change_error(locale, failure)));
                    }
                }
                Err(failure) => {
                    error.set(Some(
                        if failure.has_api_reason(ErrorReason::PairingOriginRequired) {
                            t_string!(i18n, connections.computer_other_site).to_owned()
                        } else {
                            super::report_connection_error(
                                "pairing another computer failed",
                                locale,
                                &failure,
                            )
                        },
                    ));
                }
            }
        });
    };
    view! {
        <form
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                if !pending.get_untracked() {
                    submit();
                }
            }
        >
            <fieldset class="ui-form-panel" disabled=move || pending.get()>
                <div class="connection-field">
                    <FieldLabel
                        for_id="computer-address-input"
                        label=t_string!(i18n, connections.computer_address)
                        hint=t_string!(i18n, connections.computer_address_hint)
                    />
                    <TextInput
                        id="computer-address-input"
                        name="computer-address"
                        value=address
                        on_input=Callback::new(move |value| {
                            address.set(value);
                            error.set(None);
                        })
                        placeholder="https://laptop.your-tailnet.ts.net"
                        aria_label=t_string!(i18n, connections.computer_address)
                        input_type=TextInputType::Url
                        required=true
                        surface=TextInputSurface::Raised
                        error=address_error
                    />
                </div>
                <div class="connection-field">
                    <FieldLabel
                        for_id="computer-code-input"
                        label=t_string!(i18n, connections.code)
                        hint=t_string!(i18n, connections.code_hint)
                    />
                    <TextInput
                        id="computer-code-input"
                        name="computer-code"
                        value=code
                        on_input=Callback::new(move |value| {
                            code.set(value);
                            error.set(None);
                        })
                        placeholder="000000"
                        aria_label=t_string!(i18n, connections.code)
                        max_length=6
                        input_mode="numeric"
                        autocomplete="one-time-code"
                        required=true
                        surface=TextInputSurface::Raised
                        error=code_error
                    />
                </div>
                <Button button_type=ButtonType::Submit loading=pending>
                    {t_string!(i18n, connections.add_computer_confirm)}
                </Button>
            </fieldset>
        </form>
    }
}

pub(super) fn report_computer_change_error(locale: Locale, error: ComputerChangeError) -> String {
    let message = match &error {
        ComputerChangeError::StorageUnavailable | ComputerChangeError::Storage(_) => {
            td_string!(locale, connections.computer_save_failed)
        }
        ComputerChangeError::Navigation(_) => {
            td_string!(locale, connections.computer_reload_failed)
        }
    };
    crate::shared::error::log_error("changing saved computers failed", error);
    message.to_owned()
}
