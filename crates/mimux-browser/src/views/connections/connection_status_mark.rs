//! The connection status's presentation: a tone-colored mark in the app bar and the details it
//! opens.

use leptos::prelude::*;
use leptos_i18n::{Locale as _, t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::connections::build_identity::BuildIdentity;
use num_traits::ToPrimitive as _;

use super::{
    connection_status::{ConnectionStatus, ConnectionStatusTone, RetryOutcome},
    version_notice::{VersionMismatch, VersionRemedy},
};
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
    /// Reloads onto the newer client the computer that served the app now serves.
    pub(crate) update_app: Callback<()>,
}

/// Where an update of the app the user asked for stands; a successful one reloads the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppUpdate {
    #[default]
    Idle,
    Updating,
    Failed,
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
    #[prop(into)] app_update: Signal<AppUpdate>,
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
                    {move || {
                        status
                            .with(|status| match status {
                                ConnectionStatus::DifferentVersion { computer, mismatch, .. } => {
                                    Some(
                                        view! {
                                            <VersionComparison
                                                computer=computer.clone()
                                                mismatch=mismatch.clone()
                                            />
                                        },
                                    )
                                }
                                _ => None,
                            })
                    }}
                    <AppUpdateFailure status app_update />
                    <RetryOutcomeLine retry error />
                    <div class="connection-status-actions">
                        <StatusActions status retry app_update actions />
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

/// The app's build beside the computer's, each by when its commit was made and the commit.
#[component]
fn VersionComparison(computer: String, mismatch: VersionMismatch) -> impl IntoView {
    let i18n = use_i18n();
    let computer_is_newer = mismatch.remedy.computer_is_newer();
    let app_is_newer = mismatch.remedy == VersionRemedy::UpdateComputer;
    view! {
        <dl class="connection-versions" data-testid="connection-versions">
            <VersionRow
                name=t_string!(i18n, connections.version_this_app).to_owned()
                identity=mismatch.app
                newer=app_is_newer
            />
            <VersionRow name=computer identity=mismatch.computer newer=computer_is_newer />
        </dl>
    }
}

#[component]
fn VersionRow(name: String, identity: Option<BuildIdentity>, newer: bool) -> impl IntoView {
    let i18n = use_i18n();
    let value = match identity {
        Some(build) => {
            let committed_at = committed_at_label(i18n.get_locale(), &build);
            view! {
                <time>{committed_at}</time>
                " "
                <code>{build.commit().to_string()}</code>
            }
            .into_any()
        }
        None => t_string!(i18n, connections.version_unknown).into_any(),
    };
    view! {
        <div class="connection-version" data-newer=newer.to_string()>
            <dt>{name}</dt>
            <dd>{value}</dd>
        </div>
    }
}

/// When `build`'s commit was made, in the reader's time zone and `locale`'s format.
fn committed_at_label(locale: Locale, build: &BuildIdentity) -> String {
    let options = js_sys::Object::new();
    for (option, value) in [("dateStyle", "medium"), ("timeStyle", "short")] {
        let _ = js_sys::Reflect::set(
            &options,
            &wasm_bindgen::JsValue::from_str(option),
            &wasm_bindgen::JsValue::from_str(value),
        );
    }
    let committed_at_millis = build
        .committed_at()
        .as_millisecond()
        .to_f64()
        .unwrap_or_default();
    js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(committed_at_millis))
        .to_locale_string(locale.as_str(), &options)
        .as_string()
        .unwrap_or_default()
}

#[component]
fn AppUpdateFailure(
    status: Signal<ConnectionStatus>,
    app_update: Signal<AppUpdate>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        if app_update.get() != AppUpdate::Failed {
            return None;
        }
        status.with(|status| match status {
            ConnectionStatus::DifferentVersion { computer, .. } => Some(view! {
                <p role="alert" class="connection-error">
                    {td_string!(
                        i18n.get_locale(),
                        connections.update_app_failed,
                        computer = computer.as_str()
                    )}
                </p>
            }),
            _ => None,
        })
    }
}

#[component]
fn StatusActions(
    status: Signal<ConnectionStatus>,
    retry: Signal<RetryOutcome>,
    app_update: Signal<AppUpdate>,
    actions: ConnectionStatusActions,
) -> impl IntoView {
    let i18n = use_i18n();
    let retrying = Signal::derive(move || retry.get().is_pending());
    let updating = Signal::derive(move || app_update.get() == AppUpdate::Updating);
    move || {
        let connected = retry.get() == RetryOutcome::Connected;
        let update_button = status.with(offers_app_update).then(|| {
            view! {
                <Button
                    loading=updating
                    on_click=actions.update_app
                    test_id="connection-status-update-app"
                >
                    {t_string!(i18n, connections.update_app)}
                </Button>
            }
        });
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
            {update_button}
            {retry_button}
            {dismiss_button}
            <Button variant=ButtonVariant::Secondary on_click=actions.connections>
                {t_string!(i18n, connections.title)}
            </Button>
        }
    }
}

/// Whether a reload starts the newer version, which the computer that served the app serves.
const fn offers_app_update(status: &ConnectionStatus) -> bool {
    matches!(
        status,
        ConnectionStatus::DifferentVersion {
            mismatch: VersionMismatch {
                remedy: VersionRemedy::ReloadApp,
                ..
            },
            ..
        }
    )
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
        ConnectionStatus::DifferentVersion { .. } => icondata::LuTriangleAlert,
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
        ConnectionStatus::DifferentVersion {
            computer, mismatch, ..
        } => match mismatch.remedy {
            VersionRemedy::ReloadApp | VersionRemedy::UpdateAppSource => td_string!(
                locale,
                connections.status_newer_version,
                computer = computer.as_str()
            ),
            VersionRemedy::UpdateComputer => td_string!(
                locale,
                connections.status_older_version,
                computer = computer.as_str()
            ),
            VersionRemedy::UpdateBoth => {
                td_string!(locale, connections.status_different_version).to_owned()
            }
        },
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
        ConnectionStatus::DifferentVersion {
            computer,
            app_source,
            mismatch,
        } => {
            let computer = computer.as_str();
            match mismatch.remedy {
                VersionRemedy::ReloadApp => {
                    td_string!(
                        locale,
                        connections.newer_version_reload_notice,
                        computer = computer
                    )
                }
                VersionRemedy::UpdateAppSource => td_string!(
                    locale,
                    connections.newer_version_elsewhere_notice,
                    computer = computer,
                    source = app_source.as_str()
                ),
                VersionRemedy::UpdateComputer => {
                    td_string!(
                        locale,
                        connections.older_version_notice,
                        computer = computer
                    )
                }
                VersionRemedy::UpdateBoth => {
                    td_string!(
                        locale,
                        connections.different_version_notice,
                        computer = computer
                    )
                }
            }
        }
    }
}
