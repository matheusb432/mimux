use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, request};
use mimux_i18n::{
    host_last_reached_message, host_unavailable_state, host_unavailable_state_dates_outage,
    host_woke_message, use_i18n,
};
use mimux_models::{RemoteHostListing, RemoteHostSessions};
use mimux_wire::pb::RefreshRemoteHostsRequest;

use crate::{
    shared::{
        device_time::device_time,
        grpc::RequestError,
        ui::{
            button::{Button, ButtonVariant},
            card::Card,
            eyebrow::Eyebrow,
        },
    },
    views::{
        agents::agents_feed::AgentsContext, connections::host_wake_action::HostWakeAction,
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
                        .map(|host| match host.unavailable() {
                            Some(unavailable) => {
                                let locale = i18n.get_locale();
                                host_unavailable_state(locale, &unavailable, device_time(locale))
                            }
                            None if matches!(host.listing, RemoteHostListing::Running(_)) => {
                                t_string!(i18n, connections.host_available).to_owned()
                            }
                            None => t_string!(i18n, connections.host_checking).to_owned(),
                        })
                }}
            </p>
            // The server refreshes a running host's last contact without publishing it, and a
            // state that dates the outage leaves out the time it would repeat.
            <Show when=move || {
                host.with(|host| {
                    host.as_ref()
                        .is_some_and(|host| {
                            !matches!(host.listing, RemoteHostListing::Running(_))
                                && !host
                                    .unavailable()
                                    .is_some_and(|unavailable| {
                                        host_unavailable_state_dates_outage(&unavailable)
                                    })
                        })
                })
            }>
                <p class="connection-description">
                    {move || {
                        host.get()
                            .map(|host| {
                                let locale = i18n.get_locale();
                                let last_reached = host
                                    .connection
                                    .last_answered()
                                    .map(device_time(locale));
                                host_last_reached_message(locale, last_reached.as_ref())
                                    .unwrap_or_else(|| {
                                        t_string!(i18n, connections.host_never_seen).to_owned()
                                    })
                            })
                    }}
                </p>
            </Show>
            {move || {
                host.get()
                    .and_then(|host| woke_after_sleep(&host))
                    .map(|(woke_at, asleep_for)| {
                        let locale = i18n.get_locale();
                        let woke = device_time(locale)(woke_at);
                        view! {
                            <p class="connection-description">
                                {host_woke_message(locale, &woke, asleep_for)}
                            </p>
                        }
                    })
            }}
            <HostWakeAction
                host=Signal::derive(move || {
                    host.with(|host| host.as_ref().map(|host| host.host.clone()))
                })
                variant=ButtonVariant::Secondary
            />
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

/// When a host that answers woke from the last sleep it announced, and how long it slept.
fn woke_after_sleep(
    host: &RemoteHostSessions,
) -> Option<(mimux_models::RemoteHostTime, std::time::Duration)> {
    if !matches!(host.listing, RemoteHostListing::Running(_)) {
        return None;
    }
    let sleep = host.connection.last_sleep()?;
    Some((sleep.woke_at()?, sleep.asleep_for()?))
}
