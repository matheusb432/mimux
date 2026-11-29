//! The connection log in Connections: what this device recorded about its connections and errors
//! over the last day, as the box it calls keeps it, read when the user opens it.

use std::time::Duration;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{client_event_text, use_i18n};
use mimux_models::{
    RemoteHostTime,
    connections::client_event::{ClientEventTime, StoredClientEvent, summary::ClientEventTally},
};
use wasm_bindgen::JsCast as _;

use super::authentication_gate::ConnectionSession;
use crate::shared::{
    client_events,
    device_time::device_time,
    grpc::RequestError,
    ui::{
        button::{Button, ButtonVariant},
        card::Card,
        eyebrow::Eyebrow,
        loading_ping::LoadingPing,
    },
};

const LOG_WINDOW: Duration = Duration::from_hours(24);
/// Bounds the events the log lists; its counts cover every event of the window.
const LOG_EVENTS_SHOWN_MAX: usize = 50;

/// What one reading of the log found.
#[derive(Clone)]
struct LogReading {
    tally: ClientEventTally,
    /// The latest events first.
    latest: Vec<StoredClientEvent>,
}

#[component]
pub(super) fn ConnectionLog() -> impl IntoView {
    let i18n = use_i18n();
    let session = expect_context::<ConnectionSession>();
    let client = StoredValue::new(expect_context::<MimuxClient>());
    let open = RwSignal::new(false);
    let refresh = RwSignal::new(0_u32);
    let unsent = RwSignal::new(0_usize);
    let reading = LocalResource::new(move || {
        let shown = open.get();
        refresh.track();
        let device = session.device_id.get();
        let client = client.get_value();
        async move {
            if !shown {
                return None;
            }
            unsent.try_set(client_events::pending_count());
            let since = unix_now().saturating_sub(LOG_WINDOW);
            Some(
                client
                    .list_client_events_since(since, device.as_ref())
                    .await
                    .map(|listing| LogReading {
                        tally: ClientEventTally::from_events(
                            listing.events.iter().map(|stored| &stored.event),
                        ),
                        latest: listing
                            .events
                            .into_iter()
                            .take(LOG_EVENTS_SHOWN_MAX)
                            .collect(),
                    })
                    .map_err(RequestError::from),
            )
        }
    });
    view! {
        <Eyebrow>{t_string!(i18n, connections.log)}</Eyebrow>
        <Card attr:data-testid=mimux_ui_contracts::test_ids::CONNECTION_LOG.value()>
            <section class="connection-section">
                <p class="connection-description">{t_string!(i18n, connections.log_hint)}</p>
                <details
                    class="connection-setup"
                    on:toggle=move |event| {
                        let details = event
                            .target()
                            .and_then(|target| target.dyn_into::<web_sys::Element>().ok());
                        open.set(details.is_some_and(|details| details.has_attribute("open")));
                    }
                >
                    <summary class="connection-setup-toggle">
                        {t_string!(i18n, connections.log_show)}
                    </summary>
                    <div class="connection-setup-content">
                        {move || match reading.get().flatten() {
                            None => {
                                view! {
                                    <LoadingPing label=t_string!(i18n, connections.log_loading) />
                                }
                                    .into_any()
                            }
                            Some(Err(error)) => {
                                view! {
                                    <p role="alert" class="connection-error">
                                        {super::report_connection_error(
                                            "reading the connection log failed",
                                            i18n.get_locale(),
                                            &error,
                                        )}
                                    </p>
                                }
                                    .into_any()
                            }
                            Some(Ok(reading)) => view! { <LogContent reading unsent /> }.into_any(),
                        }}
                        <Button
                            variant=ButtonVariant::Secondary
                            on_click=Callback::new(move |()| {
                                refresh.update(|value| *value = value.wrapping_add(1));
                            })
                        >
                            {t_string!(i18n, connections.log_refresh)}
                        </Button>
                    </div>
                </details>
            </section>
        </Card>
    }
}

#[component]
fn LogContent(reading: LogReading, unsent: RwSignal<usize>) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let tally = reading.tally;
    let counts = [
        (
            t_string!(i18n, connections.log_opened),
            tally.sessions_opened,
        ),
        (
            t_string!(i18n, connections.log_lost_in_use),
            tally.sessions_lost_visible,
        ),
        (
            t_string!(i18n, connections.log_lost_away),
            tally.sessions_lost_hidden,
        ),
        (
            t_string!(i18n, connections.log_failed),
            tally
                .open_failures_at_bootstrap
                .saturating_add(tally.open_failures_at_handshake),
        ),
        (t_string!(i18n, connections.log_moves), tally.gateway_moves),
        (t_string!(i18n, connections.log_errors), tally.errors),
        (t_string!(i18n, connections.log_crashes), tally.panics),
    ];
    let time = device_time(locale);
    let events = reading
        .latest
        .into_iter()
        .map(|stored| {
            let at = time(RemoteHostTime::from_unix_millis(
                stored.event.occurred_at.unix_millis(),
            ));
            let at = match at.date {
                Some(date) => format!("{date} {}", at.time),
                None => at.time,
            };
            view! {
                <li class="connection-log-event">
                    <span class="connection-log-time">{at}</span>
                    {stored
                        .event
                        .gateway
                        .map(|gateway| {
                            view! { <span class="connection-log-box">{gateway.to_string()}</span> }
                        })}
                    <span class="connection-log-text">
                        {client_event_text(locale, &stored.event.kind)}
                    </span>
                </li>
            }
        })
        .collect_view();
    let empty = tally.events == 0;
    view! {
        <dl class="connection-log-counts">
            {counts
                .into_iter()
                .map(|(label, count)| {
                    view! {
                        <div class="connection-log-count">
                            <dt>{label}</dt>
                            <dd>{count}</dd>
                        </div>
                    }
                })
                .collect_view()}
        </dl>
        {move || {
            let count = unsent.get();
            (count > 0)
                .then(|| {
                    view! {
                        <p class="connection-description">
                            {t_string!(i18n, connections.log_unsent, count = count)}
                        </p>
                    }
                })
        }}
        {empty
            .then(|| {
                view! {
                    <p class="connection-description">{t_string!(i18n, connections.log_empty)}</p>
                }
            })}
        <ol class="connection-log-events">{events}</ol>
    }
}

fn unix_now() -> ClientEventTime {
    ClientEventTime::from_unix_millis(
        num_traits::ToPrimitive::to_i64(&js_sys::Date::now()).unwrap_or_default(),
    )
}
