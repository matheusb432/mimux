use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::request;
use mimux_i18n::use_i18n;
use mimux_models::connections::{ConnectionOrigin, PairingCredential};
use mimux_wire::pb::{self, ErrorReason};

use super::computers::{self, ComputerSelection};
use crate::shared::{
    grpc::RequestError,
    ui::{
        button::{Button, ButtonType, ButtonVariant},
        card::Card,
        eyebrow::Eyebrow,
        field_label::FieldLabel,
        text_input::{TextInput, TextInputSurface, TextInputType},
    },
};

const PAIRING_TIMEOUT_MS: u32 = 8_000;

/// Lists the computers this app can use and pairs another one from its address and code.
#[component]
pub(super) fn ComputerSwitcher() -> impl IntoView {
    let i18n = use_i18n();
    let selection = StoredValue::new(expect_context::<ComputerSelection>());
    let adding = RwSignal::new(false);
    let computers = selection.with_value(|loaded| {
        loaded
            .computers()
            .cloned()
            .map(|origin| {
                let current = origin == loaded.selected;
                view! { <ComputerRow selection origin current /> }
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
                    <AddComputerForm selection />
                </Show>
            </div>
        </Card>
    }
}

#[component]
fn ComputerRow(
    selection: StoredValue<ComputerSelection>,
    origin: ConnectionOrigin,
    current: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let name = computers::computer_name(&origin).to_owned();
    let address = origin.as_str().to_owned();
    let address_attribute = address.clone();
    let switch = Callback::new(move |()| {
        selection.with_value(|selection| computers::switch_to(selection, &origin));
    });
    view! {
        <div
            class="connection-device"
            data-computer=address_attribute
            data-current=current.to_string()
        >
            <div class="connection-device-details">
                <p class="connection-heading">{name}</p>
                {current
                    .then(|| {
                        view! {
                            <p class="connection-description">
                                {t_string!(i18n, connections.current_computer)}
                            </p>
                        }
                    })}
                <p class="connection-description">{address}</p>
            </div>
            {(!current)
                .then(|| {
                    view! {
                        <Button variant=ButtonVariant::Secondary on_click=switch>
                            {t_string!(i18n, connections.switch_computer)}
                        </Button>
                    }
                })}
        </div>
    }
}

#[component]
fn AddComputerForm(selection: StoredValue<ComputerSelection>) -> impl IntoView {
    let i18n = use_i18n();
    let address = RwSignal::new(String::new());
    let code = RwSignal::new(String::new());
    let attempted = RwSignal::new(false);
    let pending = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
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
        let label = t_string!(i18n, connections.my_phone).to_owned();
        let locale = i18n.get_locale_untracked();
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = pair_computer(&origin, credential, label).await;
            if pending.is_disposed() {
                return;
            }
            match result {
                Ok(()) => {
                    selection.with_value(|selection| computers::switch_to(selection, &origin));
                }
                Err(failure) => {
                    pending.set(false);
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
                <div class="flex flex-col gap-1.5">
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
                <div class="flex flex-col gap-1.5">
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
        </form>
    }
}

/// Pairs this page with the computer at `origin`, which stores its credential as a cookie.
async fn pair_computer(
    origin: &ConnectionOrigin,
    credential: PairingCredential,
    label: String,
) -> Result<(), RequestError> {
    let client = computers::client_for(origin).map_err(|_| RequestError::Transport)?;
    let mut connections = client.connections();
    let operation = connections.pair_device(request(pb::PairDeviceRequest {
        credential: credential.expose().to_owned(),
        label,
    }));
    let timeout = gloo_timers::future::TimeoutFuture::new(PAIRING_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((result, _)) => {
            result.map(|_| ()).map_err(RequestError::from)
        }
        futures_util::future::Either::Right(_) => Err(RequestError::Timeout),
    }
}
