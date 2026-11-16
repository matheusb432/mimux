//! The connection status's presentation: a tone-colored mark in the app bar and the details it
//! opens, which the gallery renders without a server.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};

use super::connection_status::{ConnectionStatus, ConnectionStatusTone, RetryOutcome};
use crate::shared::ui::{
    button::{Button, ButtonVariant},
    dialog::{DialogModal, DialogRoot},
    status_mark::{StatusMark, StatusMarkTone},
};

const STATUS_MARK_TEST_ID: &str = "connection-status";

/// Shows `status` in the app bar while it is not hidden, saying it to assistive technology and
/// as its tooltip, and opens its details on tap.
#[component]
pub(crate) fn ConnectionStatusMark(
    #[prop(into)] status: Signal<ConnectionStatus>,
    #[prop(into)] showing_saved_data: Signal<bool>,
    on_open: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Show when=move || status.with(|status| status.tone().is_some())>
            <StatusMark
                tone=Signal::derive(move || status.with(mark_tone))
                icon=Signal::derive(move || status.with(status_icon))
                label=Signal::derive(move || {
                    let locale = i18n.get_locale();
                    status
                        .with(|status| {
                            let label = status_label(locale, status);
                            match status_detail(locale, status, showing_saved_data.get()) {
                                Some(detail) => format!("{label} · {detail}"),
                                None => label,
                            }
                        })
                })
                state=Signal::derive(move || status.with(ConnectionStatus::as_str))
                test_id=STATUS_MARK_TEST_ID
                on_open
            />
        </Show>
    }
}

/// What the details offer besides closing.
#[derive(Clone, Copy)]
pub(crate) struct ConnectionStatusActions {
    pub(crate) retry: Callback<()>,
    pub(crate) connections: Callback<()>,
    pub(crate) dismiss: Callback<()>,
}

/// Explains `status` and offers what the user can do about it, with a retry whose pending state
/// and outcome stay visible.
#[component]
pub(crate) fn ConnectionStatusDetails(
    open: RwSignal<bool>,
    #[prop(into)] status: Signal<ConnectionStatus>,
    #[prop(into)] showing_saved_data: Signal<bool>,
    #[prop(into)] retry: Signal<RetryOutcome>,
    /// The last check's failure, which a retry clears when it starts.
    #[prop(into)]
    error: Signal<Option<String>>,
    actions: ConnectionStatusActions,
) -> impl IntoView {
    let i18n = use_i18n();
    let connected = move || retry.get() == RetryOutcome::Connected;
    let title = Signal::derive(move || {
        if connected() {
            return t_string!(i18n, connections.status_connected).to_owned();
        }
        status.with(|status| status_label(i18n.get_locale(), status))
    });
    view! {
        <DialogRoot open>
            <DialogModal title description=String::new() close_label=t_string!(i18n, common.close)>
                <div
                    class="connection-status-details"
                    data-tone=move || status.with(|status| tone_name(status.tone()))
                >
                    <p class="connection-description">
                        {move || {
                            if connected() {
                                t_string!(i18n, connections.status_connected_description).to_owned()
                            } else {
                                status.with(|status| status_description(i18n.get_locale(), status))
                            }
                        }}
                    </p>
                    <Show when=move || showing_saved_data.get() && !connected()>
                        <p class="connection-status-saved">
                            <strong>{t_string!(i18n, connections.status_saved_data)}</strong>
                            " · "
                            {t_string!(i18n, connections.status_saved_data_description)}
                        </p>
                    </Show>
                    <RetryOutcomeLine retry error />
                    <div class="connection-status-actions">
                        <StatusActions status retry actions />
                    </div>
                </div>
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn RetryOutcomeLine(retry: Signal<RetryOutcome>, error: Signal<Option<String>>) -> impl IntoView {
    let i18n = use_i18n();
    move || match retry.get() {
        RetryOutcome::Idle => error
            .get()
            .map(|error| {
                view! {
                    <p role="alert" class="connection-error">
                        {error}
                    </p>
                }
            })
            .into_any(),
        RetryOutcome::Pending { .. } => view! {
            <p role="status" class="connection-status-outcome" data-outcome="pending">
                {t_string!(i18n, connections.status_checking)}
            </p>
        }
        .into_any(),
        RetryOutcome::Failed { attempts } => view! {
            <p role="alert" class="connection-status-outcome" data-outcome="failed">
                {t_string!(i18n, connections.status_still_silent, count = attempts)}
                {error.get().map(|error| view! { <span>{error}</span> })}
            </p>
        }
        .into_any(),
        RetryOutcome::Connected => view! {
            <p role="status" class="connection-status-outcome" data-outcome="connected">
                {t_string!(i18n, connections.status_connected)}
            </p>
        }
        .into_any(),
    }
}

#[component]
fn StatusActions(
    status: Signal<ConnectionStatus>,
    retry: Signal<RetryOutcome>,
    actions: ConnectionStatusActions,
) -> impl IntoView {
    let i18n = use_i18n();
    let retrying = Signal::derive(move || retry.get().is_pending());
    move || {
        let connected = retry.get() == RetryOutcome::Connected;
        let retry_button = (status.with(ConnectionStatus::offers_retry) && !connected).then(|| {
            view! {
                <Button loading=retrying on_click=actions.retry test_id="connection-status-retry">
                    {t_string!(i18n, common.retry)}
                </Button>
            }
        });
        let dismiss_button = status.with(ConnectionStatus::dismissible).then(|| {
            view! {
                <Button variant=ButtonVariant::Secondary on_click=actions.dismiss>
                    {t_string!(i18n, connections.dismiss_notice)}
                </Button>
            }
        });
        view! {
            {retry_button}
            {dismiss_button}
            <Button variant=ButtonVariant::Secondary on_click=actions.connections>
                {t_string!(i18n, connections.title)}
            </Button>
        }
    }
}

const fn mark_tone(status: &ConnectionStatus) -> StatusMarkTone {
    match status.tone() {
        Some(ConnectionStatusTone::Info) => StatusMarkTone::Info,
        Some(ConnectionStatusTone::Warning) => StatusMarkTone::Warning,
        Some(ConnectionStatusTone::Danger) => StatusMarkTone::Danger,
        Some(ConnectionStatusTone::Progress) | None => StatusMarkTone::Progress,
    }
}

const fn tone_name(tone: Option<ConnectionStatusTone>) -> &'static str {
    match tone {
        Some(ConnectionStatusTone::Progress) | None => "progress",
        Some(ConnectionStatusTone::Info) => "info",
        Some(ConnectionStatusTone::Warning) => "warning",
        Some(ConnectionStatusTone::Danger) => "danger",
    }
}

fn status_icon(status: &ConnectionStatus) -> icondata::Icon {
    match status {
        ConnectionStatus::Hidden
        | ConnectionStatus::Connecting { .. }
        | ConnectionStatus::Reconnecting { .. } => icondata::LuRefreshCw,
        ConnectionStatus::MovedFrom { .. } => icondata::LuArrowLeftRight,
        ConnectionStatus::NothingAnswers => icondata::LuWifiOff,
        ConnectionStatus::Unpaired => icondata::LuLink,
        ConnectionStatus::DifferentVersion => icondata::LuTriangleAlert,
    }
}

fn status_label(locale: Locale, status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Hidden => String::new(),
        ConnectionStatus::Connecting { gateway } => {
            td_string!(
                locale,
                connections.status_connecting,
                computer = gateway.as_str()
            )
        }
        ConnectionStatus::Reconnecting { gateway } => {
            td_string!(
                locale,
                connections.status_reconnecting,
                computer = gateway.as_str()
            )
        }
        ConnectionStatus::MovedFrom { off, using } => td_string!(
            locale,
            connections.status_moved_from,
            off = off.as_str(),
            using = using.as_str()
        ),
        ConnectionStatus::NothingAnswers => {
            td_string!(locale, connections.status_nothing_answers).to_owned()
        }
        ConnectionStatus::Unpaired => td_string!(locale, connections.status_unpaired).to_owned(),
        ConnectionStatus::DifferentVersion => {
            td_string!(locale, connections.status_different_version).to_owned()
        }
    }
}

/// What else is true beside the status, or that the shown data is saved.
fn status_detail(
    locale: Locale,
    status: &ConnectionStatus,
    showing_saved_data: bool,
) -> Option<String> {
    let detail = match status {
        ConnectionStatus::NothingAnswers => {
            Some(td_string!(locale, connections.status_nothing_answers_detail).to_owned())
        }
        _ => None,
    };
    if showing_saved_data {
        let saved = td_string!(locale, connections.status_saved_data);
        return Some(
            detail.map_or_else(|| saved.to_owned(), |detail| format!("{saved} · {detail}")),
        );
    }
    detail
}

fn status_description(locale: Locale, status: &ConnectionStatus) -> String {
    match status {
        ConnectionStatus::Hidden => String::new(),
        ConnectionStatus::Connecting { gateway } => td_string!(
            locale,
            connections.status_connecting_description,
            computer = gateway.as_str()
        ),
        ConnectionStatus::Reconnecting { gateway } => td_string!(
            locale,
            connections.status_reconnecting_description,
            computer = gateway.as_str()
        ),
        ConnectionStatus::MovedFrom { off, using } => td_string!(
            locale,
            connections.status_moved_from_description,
            off = off.as_str(),
            using = using.as_str()
        ),
        ConnectionStatus::NothingAnswers => {
            td_string!(locale, connections.status_nothing_answers_description).to_owned()
        }
        ConnectionStatus::Unpaired => td_string!(locale, connections.pair_notice).to_owned(),
        ConnectionStatus::DifferentVersion => {
            td_string!(locale, connections.different_version_notice).to_owned()
        }
    }
}
