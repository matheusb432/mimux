use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{Locale as _, t_string, td_string};
use mimux_client::{MimuxClient, request};
use mimux_i18n::use_i18n;
use mimux_models::{RemoteHostListing, RemoteHostSessions};
use mimux_wire::pb::RefreshRemoteHostsRequest;
use num_traits::ToPrimitive as _;

use crate::{
    shared::{
        grpc::RequestError,
        ui::{
            button::{Button, ButtonVariant},
            card::Card,
            eyebrow::Eyebrow,
        },
    },
    views::{
        agents::agents_feed::AgentsContext,
        terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    },
};

#[component]
pub(super) fn RemoteSshHosts() -> impl IntoView {
    let i18n = use_i18n();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    view! {
        <Show when=move || !available.remote_hosts().is_empty()>
            <Card>
                <section class="connection-section">
                    <Eyebrow>{t_string!(i18n, connections.remote_hosts)}</Eyebrow>
                    <p class="connection-description">
                        {t_string!(i18n, connections.remote_hosts_hint)}
                    </p>
                    <For
                        each=move || available.remote_hosts()
                        key=|host| host.host.clone()
                        let:host
                    >
                        <RemoteSshHost host=Signal::derive(move || {
                            available
                                .remote_hosts()
                                .into_iter()
                                .find(|current| current.host == host.host)
                        }) />
                    </For>
                </section>
            </Card>
        </Show>
    }
}

#[component]
fn RemoteSshHost(host: Signal<Option<RemoteHostSessions>>) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let agents = expect_context::<AgentsContext>();
    let agent_diagnostic = Memo::new(move |_| {
        let host = host.with(|host| host.as_ref().map(|host| host.host.clone()))?;
        agents.host_unreachable_reason(&host)
    });
    let pending = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let retry = Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        pending.set(true);
        error.set(None);
        let client = client.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result = client
                .terminal_sessions()
                .refresh_remote_hosts(request(RefreshRemoteHostsRequest {}))
                .await;
            pending.try_set(false);
            if let Err(request_error) = result {
                let message = super::report_connection_error(
                    "retrying remote hosts failed",
                    locale,
                    &RequestError::from(request_error),
                );
                error.try_set(Some(message));
            }
        });
    });
    view! {
        <div class="connection-remote-host">
            <h3 class="connection-heading">
                {move || host.get().map(|host| host.host.to_string())}
            </h3>
            <p class="connection-description" role="status">
                {move || {
                    host.get()
                        .map(|host| match host.listing {
                            RemoteHostListing::Running(_) => {
                                t_string!(i18n, connections.host_available).to_owned()
                            }
                            RemoteHostListing::Pending => {
                                t_string!(i18n, connections.host_checking).to_owned()
                            }
                            RemoteHostListing::Unreachable { .. } => {
                                t_string!(i18n, connections.host_offline).to_owned()
                            }
                        })
                }}
            </p>
            // The server refreshes a running host's last contact without publishing it.
            <Show when=move || {
                host.with(|host| {
                    host.as_ref()
                        .is_some_and(|host| !matches!(host.listing, RemoteHostListing::Running(_)))
                })
            }>
                <p class="connection-description">
                    {move || {
                        host.get()
                            .map(|host| {
                                host.connection
                                    .last_seen()
                                    .map_or_else(
                                        || t_string!(i18n, connections.host_never_seen).to_owned(),
                                        |seen| {
                                            let timestamp = js_sys::Date::new(
                                                &wasm_bindgen::JsValue::from_f64(
                                                    seen.unix_millis().to_f64().unwrap_or_default(),
                                                ),
                                            );
                                            let seen = timestamp
                                                .to_locale_string(
                                                    i18n.get_locale().as_str(),
                                                    &js_sys::Object::new(),
                                                )
                                                .as_string()
                                                .unwrap_or_default();
                                            td_string!(
                                                i18n.get_locale(), connections.host_last_seen, time = seen
                                            )
                                                .to_owned()
                                        },
                                    )
                            })
                    }}
                </p>
            </Show>
            <div class="connection-actions">
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=Signal::derive(move || pending.get())
                    on_click=retry
                >
                    {move || t_string!(i18n, connections.host_retry)}
                </Button>
            </div>
            <Show when=move || agent_diagnostic.with(Option::is_some)>
                <p class="connection-description">
                    {t_string!(i18n, connections.host_agents_unavailable)}
                </p>
            </Show>
            {move || {
                let reason = host
                    .get()
                    .and_then(|host| match host.listing {
                        RemoteHostListing::Unreachable { reason, .. } => Some(reason),
                        _ => None,
                    });
                let agent_reason = agent_diagnostic.get();
                (reason.is_some() || agent_reason.is_some())
                    .then(|| {
                        view! {
                            <details>
                                <summary class="connection-details-toggle">
                                    {t_string!(i18n, connections.host_diagnostics)}
                                </summary>
                                {reason
                                    .map(|reason| {
                                        view! { <p class="connection-address">{reason}</p> }
                                    })}
                                {agent_reason
                                    .map(|reason| {
                                        view! { <p class="connection-address">{reason}</p> }
                                    })}
                            </details>
                        }
                    })
            }}
            {move || {
                error
                    .get()
                    .map(|message| {
                        view! {
                            <p class="connection-error" role="alert">
                                {message}
                            </p>
                        }
                    })
            }}
        </div>
    }
}
