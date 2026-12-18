//! The connection status's presentation: a tone-colored mark in the app bar and the details it
//! opens.

use leptos::prelude::*;
use leptos_i18n::{Locale as _, t_string, td_string};
use mimux_i18n::{
    DeviceTime, Locale, host_announced_state, host_kept_awake_states, host_last_answered_brief,
    host_unavailable_brief, host_unavailable_state, saved_data_age, saved_data_saved_at, use_i18n,
};
use mimux_models::{RemoteHostUnavailableCause, connections::build_identity::BuildIdentity};
use num_traits::ToPrimitive as _;

use super::{
    connection_status::{
        AnnouncedDown, ConnectionStatus, ConnectionStatusTone, KeptAwakeBox, RetryOutcome,
    },
    saved_data_age::SavedDataAge,
    version_notice::{VersionMismatch, VersionRemedy},
};
use crate::shared::{
    device_time::device_time,
    ui::{
        button::{Button, ButtonVariant},
        dialog::{DialogModal, DialogRoot},
        disclosure::use_presence,
        status_mark::{StatusMark, StatusMarkTone},
    },
};

const STATUS_MARK_TEST_ID: &str = "connection-status";

/// Shows `status` in the app bar while it is not hidden, saying it to assistive technology and
/// as its tooltip, and opens its details on tap.
#[component]
pub(crate) fn ConnectionStatusMark(
    #[prop(into)] status: Signal<ConnectionStatus>,
    #[prop(into)] saved_data: Signal<Option<SavedDataAge>>,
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
                            match status_detail(locale, status, saved_data.get()) {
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
    /// Reloads onto the newer client the computer the app calls serves.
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

/// The workspace's connection details. The device lock provides no workspace.
#[derive(Clone, Copy)]
pub(super) struct ConnectionDetails {
    pub(super) status: Memo<ConnectionStatus>,
    pub(super) saved_data: Signal<Option<SavedDataAge>>,
    pub(super) retry: RwSignal<RetryOutcome>,
    pub(super) error: RwSignal<Option<String>>,
    pub(super) app_update: RwSignal<AppUpdate>,
    pub(super) kept_awake: Memo<Vec<KeptAwakeBox>>,
    pub(super) actions: ConnectionStatusActions,
}

#[derive(Clone, Copy)]
pub(crate) enum ConnectionDetailsPresentation {
    Dialog { open: RwSignal<bool> },
    Computers { on_back: Callback<()> },
}

/// Explains the current status below the computers, or in a dialog for a standalone notice.
#[component]
pub(crate) fn ConnectionStatusDetails(
    presentation: ConnectionDetailsPresentation,
) -> impl IntoView {
    let ConnectionDetails {
        status,
        saved_data,
        retry,
        error,
        app_update,
        kept_awake,
        mut actions,
    } = expect_context::<ConnectionDetails>();
    if let ConnectionDetailsPresentation::Computers { on_back } = presentation {
        let dismiss = actions.dismiss;
        actions.dismiss = Callback::new(move |()| {
            dismiss.run(());
            on_back.run(());
        });
    }
    let i18n = use_i18n();
    let inline = matches!(
        presentation,
        ConnectionDetailsPresentation::Computers { .. }
    );
    let visible = Memo::new(move |_| {
        !inline
            || status.with(|status| status.tone().is_some())
            || retry.get() == RetryOutcome::Connected
            || kept_awake.with(|boxes| !boxes.is_empty())
    });
    // Keep the outgoing message intact while Computers fades it out on reconnect.
    let status = while_visible(visible, status.into());
    let retry = while_visible(visible, retry.into());
    let kept_awake = while_visible(visible, kept_awake.into());
    let connected = move || retry.get() == RetryOutcome::Connected;
    let title = Signal::derive(move || {
        if connected() {
            return t_string!(i18n, connections.status_connected).to_owned();
        }
        status.with(|status| status_label(i18n.get_locale(), status))
    });
    let content = move || {
        view! {
            <div
                class="connection-status-details"
                inert=move || !visible.get()
                data-tone=move || status.with(|status| tone_name(status.tone()))
            >
                <Show when=move || inline && !title.get().is_empty()>
                    <h2 class="connection-status-title">{move || title.get()}</h2>
                </Show>
                <p class="connection-description">
                    {move || {
                        if connected() {
                            t_string!(i18n, connections.status_connected_description).to_owned()
                        } else {
                            status.with(|status| status_description(i18n.get_locale(), status))
                        }
                    }}
                </p>
                <SavedDataNotice saved_data retry />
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
                <KeptAwakeBoxes boxes=kept_awake />
                <div class="connection-status-actions">
                    <StatusActions status retry app_update actions />
                </div>
            </div>
        }
    };
    if let ConnectionDetailsPresentation::Dialog { open } = presentation {
        view! {
            <DialogRoot open>
                <DialogModal
                    title
                    description=String::new()
                    close_label=t_string!(i18n, common.close)
                >
                    <Show when=move || open.get()>{content()}</Show>
                </DialogModal>
            </DialogRoot>
        }
        .into_any()
    } else {
        let present = use_presence(move || visible.get());
        view! { <Show when=move || present.get()>{content()}</Show> }.into_any()
    }
}

fn while_visible<T: Clone + PartialEq + Send + Sync + 'static>(
    visible: Memo<bool>,
    value: Signal<T>,
) -> Memo<T> {
    Memo::new(move |previous: Option<&T>| {
        if !visible.get()
            && let Some(previous) = previous
        {
            return previous.clone();
        }
        value.get()
    })
}

#[component]
fn SavedDataNotice(
    saved_data: Signal<Option<SavedDataAge>>,
    #[prop(into)] retry: Signal<RetryOutcome>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        if retry.get() == RetryOutcome::Connected {
            return None;
        }
        let age = saved_data.get()?;
        let locale = i18n.get_locale();
        let saved_at = saved_data_saved_at(
            locale,
            &device_time(locale)(age.saved_moment()),
            age.elapsed,
        );
        Some(view! {
            <p class="connection-status-saved">
                <strong>{t_string!(i18n, connections.status_saved_data)}</strong>
                " · "
                {saved_at}
                " "
                {t_string!(i18n, connections.status_saved_data_description)}
            </p>
        })
    }
}

/// Says what keeps each of `boxes` awake, apart from the status itself.
#[component]
fn KeptAwakeBoxes(#[prop(into)] boxes: Signal<Vec<KeptAwakeBox>>) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        let locale = i18n.get_locale();
        let states: Vec<String> = boxes.with(|boxes| {
            boxes
                .iter()
                .flat_map(|kept| {
                    host_kept_awake_states(locale, &kept.name, kept.holds, device_time(locale))
                })
                .collect()
        });
        (!states.is_empty()).then(|| {
            view! {
                <section class="connection-status-kept-awake">
                    <strong>{t_string!(i18n, connections.status_kept_awake)}</strong>
                    <ul>
                        {states.into_iter().map(|state| view! { <li>{state}</li> }).collect_view()}
                    </ul>
                </section>
            }
        })
    }
}

#[component]
fn RetryOutcomeLine(
    #[prop(into)] retry: Signal<RetryOutcome>,
    #[prop(into)] error: Signal<Option<String>>,
) -> impl IntoView {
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
    #[prop(into)] status: Signal<ConnectionStatus>,
    #[prop(into)] app_update: Signal<AppUpdate>,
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
    #[prop(into)] status: Signal<ConnectionStatus>,
    #[prop(into)] retry: Signal<RetryOutcome>,
    #[prop(into)] app_update: Signal<AppUpdate>,
    actions: ConnectionStatusActions,
) -> impl IntoView {
    let i18n = use_i18n();
    let retrying = Signal::derive(move || retry.get().is_pending());
    let updating = Signal::derive(move || app_update.get() == AppUpdate::Updating);
    move || {
        let connected = retry.get() == RetryOutcome::Connected;
        let update_button = status
            .with(|status| status.app_update_source().is_some())
            .then(|| {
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
        ConnectionStatus::HostUnavailable { .. } => icondata::LuServerOff,
        ConnectionStatus::NothingAnswers => icondata::LuWifiOff,
        ConnectionStatus::ComputersWentAway { .. } => icondata::LuMoon,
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
        ConnectionStatus::MovedFrom {
            off,
            using,
            cause,
            since,
        } => {
            let since = since.map(device_time(locale));
            if let Some(state) = host_announced_state(locale, off, *cause, since.as_ref()) {
                return td_string!(
                    locale,
                    connections.status_moved_from_announced,
                    state = state.as_str(),
                    using = using.as_str()
                );
            }
            let (off, using) = (off.as_str(), using.as_str());
            match cause {
                RemoteHostUnavailableCause::NotAnswering
                | RemoteHostUnavailableCause::WentToSleep { .. }
                | RemoteHostUnavailableCause::ShutDown { .. } => td_string!(
                    locale,
                    connections.status_moved_from,
                    off = off,
                    using = using
                ),
                RemoteHostUnavailableCause::AsleepOrOff => td_string!(
                    locale,
                    connections.status_moved_from_asleep_or_off,
                    off = off,
                    using = using
                ),
                RemoteHostUnavailableCause::MimuxNotAnswering => td_string!(
                    locale,
                    connections.status_moved_from_mimux_not_answering,
                    off = off,
                    using = using
                ),
                RemoteHostUnavailableCause::NetworkUnreachable => td_string!(
                    locale,
                    connections.status_moved_from_network_unreachable,
                    off = off,
                    using = using
                ),
            }
        }
        ConnectionStatus::NothingAnswers => {
            td_string!(locale, connections.status_nothing_answers).to_owned()
        }
        ConnectionStatus::ComputersWentAway { .. } => {
            td_string!(locale, connections.status_computers_went_away).to_owned()
        }
        ConnectionStatus::Unpaired => td_string!(locale, connections.status_unpaired).to_owned(),
        ConnectionStatus::HostUnavailable { first, others } if others.is_empty() => {
            host_unavailable_state(locale, first, device_time(locale))
        }
        ConnectionStatus::HostUnavailable { first, others } => td_string!(
            locale,
            connections.status_host_unavailable_more,
            host = first.host().as_ref(),
            count = others.len()
        ),
        ConnectionStatus::DifferentVersion {
            computer, mismatch, ..
        } => match mismatch.remedy {
            VersionRemedy::DownloadApp => td_string!(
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

/// What else is true beside the status, or how long ago the shown data was saved.
fn status_detail(
    locale: Locale,
    status: &ConnectionStatus,
    saved_data: Option<SavedDataAge>,
) -> Option<String> {
    let detail = match status {
        ConnectionStatus::NothingAnswers => {
            Some(td_string!(locale, connections.status_nothing_answers_detail).to_owned())
        }
        ConnectionStatus::ComputersWentAway {
            gateway,
            answered_at,
            announced,
            hosts,
        } => Some(last_seen_states(locale, gateway, *answered_at, *announced, hosts).join(" · ")),
        _ => None,
    };
    if let Some(saved_data) = saved_data {
        let saved = saved_data_age(locale, saved_data.elapsed);
        return Some(detail.map_or_else(|| saved.clone(), |detail| format!("{saved} · {detail}")));
    }
    detail
}

/// Why the app left `off` for `using`, saying what `off` announced when it did.
fn moved_from_description(
    locale: Locale,
    off: &str,
    using: &str,
    cause: RemoteHostUnavailableCause,
    since: Option<mimux_models::RemoteHostTime>,
) -> String {
    let since = since.map(device_time(locale));
    if let Some(state) = host_announced_state(locale, off, cause, since.as_ref()) {
        td_string!(
            locale,
            connections.status_moved_from_announced_description,
            state = state.as_str(),
            using = using,
            off = off
        )
    } else {
        td_string!(
            locale,
            connections.status_moved_from_description,
            off = off,
            using = using
        )
    }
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
        ConnectionStatus::MovedFrom {
            off,
            using,
            cause,
            since,
        } => moved_from_description(locale, off, using, *cause, *since),
        ConnectionStatus::NothingAnswers => {
            td_string!(locale, connections.status_nothing_answers_description).to_owned()
        }
        ConnectionStatus::ComputersWentAway {
            gateway,
            answered_at,
            announced,
            hosts,
        } => computers_went_away_description(locale, gateway, *answered_at, *announced, hosts),
        ConnectionStatus::Unpaired => td_string!(locale, connections.pair_notice).to_owned(),
        ConnectionStatus::HostUnavailable { first, .. } => {
            let host = first.host().as_ref();
            let Some(last_reached) = first.last_reached() else {
                return td_string!(
                    locale,
                    connections.status_host_unavailable_description_never_reached
                )
                .to_owned();
            };
            match device_time(locale)(last_reached) {
                DeviceTime { date: None, time } => td_string!(
                    locale,
                    connections.status_host_unavailable_description,
                    host = host,
                    time = time.as_str()
                ),
                DeviceTime {
                    date: Some(date),
                    time,
                } => td_string!(
                    locale,
                    connections.status_host_unavailable_description_earlier,
                    host = host,
                    date = date.as_str(),
                    time = time.as_str()
                ),
            }
        }
        ConnectionStatus::DifferentVersion { computer, mismatch } => {
            let computer = computer.as_str();
            match mismatch.remedy {
                VersionRemedy::DownloadApp => {
                    td_string!(
                        locale,
                        connections.newer_version_update_notice,
                        computer = computer
                    )
                }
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

/// What the app last saw of each box, in a few words each: every host as `gateway`, the box the
/// app calls, last held it, then when `gateway` last answered.
/// What the app last saw of each computer before none answered, and what to do about it.
fn computers_went_away_description(
    locale: Locale,
    gateway: &str,
    answered_at: Option<mimux_models::RemoteHostTime>,
    announced: Option<AnnouncedDown>,
    hosts: &[mimux_models::RemoteHostUnavailable],
) -> String {
    let last_seen = last_seen_states(locale, gateway, answered_at, announced, hosts).join("; ");
    if announced.is_some() {
        td_string!(
            locale,
            connections.status_computers_went_away_announced_description,
            last_seen = last_seen.as_str(),
            gateway = gateway
        )
    } else {
        td_string!(
            locale,
            connections.status_computers_went_away_description,
            last_seen = last_seen.as_str(),
            gateway = gateway
        )
    }
}

fn last_seen_states(
    locale: Locale,
    gateway: &str,
    answered_at: Option<mimux_models::RemoteHostTime>,
    announced: Option<AnnouncedDown>,
    hosts: &[mimux_models::RemoteHostUnavailable],
) -> Vec<String> {
    let gateway_state = match announced {
        Some(announced) => host_announced_state(
            locale,
            gateway,
            announced.down.cause(),
            Some(&device_time(locale)(announced.at)),
        ),
        None => answered_at.map(|answered_at| {
            host_last_answered_brief(locale, gateway, &device_time(locale)(answered_at))
        }),
    };
    hosts
        .iter()
        .map(|host| host_unavailable_brief(locale, host, device_time(locale)))
        .chain(gateway_state)
        .collect()
}
