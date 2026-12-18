//! The home phone screen and the part of it the lock screen shows too.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::{NavigateOptions, hooks::use_location, location::State};
use leptos_use_interval_fn::use_interval_fn;
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    RemoteHostTime,
    phone_computer_list::{PhoneComputerKind, PhoneComputerName},
    phone_relay::{PHONE_WAKE_DURATION_TYPICAL, PhoneNetwork},
};
use mimux_transport::Millis;
use mimux_ui_contracts::test_ids;

use super::{
    computer_card::{ComputerCard, ComputerOffer, ComputerTag, WakeNotice, computer_card},
    relay_session::{PageWake, RelayConnection, RelaySession},
    workspace::{WorkspaceComputers, combined_card, workspace_computers},
};
use crate::{
    shared::{
        foreground::now_ms,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonVariant},
            card::{Card, CardPresentation},
            disclosure::use_presence_with_exit,
            lucide_icon::LucideIcon,
            notice_panel::NoticePanel,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
        },
        unsaved_changes::use_switching_navigate,
        view_transition::SwitchAnimation,
        wall_clock,
    },
    views::connections::{
        connection_status_mark::{ConnectionDetailsPresentation, ConnectionStatusDetails},
        host_wake_action::HostWakeAction,
    },
};

/// How often the screen redraws the time a wake has taken.
const CLOCK_TICK_MS: u64 = 1_000;

/// Opens the home phone screen over the current one, whose back returns here.
pub(crate) fn use_open_home_phone() -> impl Fn() + Clone + Send + Sync + 'static {
    let navigate = use_switching_navigate();
    let location = use_location();
    move || {
        let pathname = location.pathname.get_untracked();
        let search = location.search.get_untracked();
        let opener = if search.is_empty() {
            pathname
        } else {
            format!("{pathname}?{search}")
        };
        navigate(
            super::HOME_PHONE_PATH,
            NavigateOptions {
                state: State::new(Some(wasm_bindgen::JsValue::from_str(&opener))),
                ..NavigateOptions::default()
            },
            Some(SwitchAnimation::Push),
        );
    }
}

/// Whether the screen was opened over another, which its back returns to through history.
pub(crate) fn opened_over_another_screen() -> bool {
    use_location()
        .state
        .with_untracked(|state| state.to_js_value().is_string())
}

/// The lock screen opens the relay alone, without the workspace or its status.
#[component]
pub(crate) fn HomePhoneView(
    on_back: Callback<()>,
    #[prop(optional)] locked: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let presentation = ConnectionDetailsPresentation::Computers { on_back };
    view! {
        <Screen>
            <AppBar
                title=Signal::derive(move || t_string!(i18n, connections.computers).to_owned())
                on_back
                without_status=true
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <HomePhoneIsland locked />
                {(!locked).then(|| view! { <ConnectionStatusDetails presentation /> })}
            </ScreenBody>
        </Screen>
    }
}

/// The home phone's computers with their states and Wake actions, and how the session to the
/// phone stands.
#[component]
fn HomePhoneIsland(locked: bool) -> impl IntoView {
    let i18n = use_i18n();
    let session = RelaySession::follow();
    let workspace = workspace_computers(locked);
    let now = RwSignal::new(now_ms());
    let _ = use_interval_fn(move || now.set(now_ms()), CLOCK_TICK_MS);
    let host = Memo::new(move |_| {
        session.relay.with(|relay| {
            relay.as_ref().map(|relay| {
                url::Url::parse(relay.address.as_str())
                    .ok()
                    .and_then(|address| address.host_str().map(str::to_owned))
                    .unwrap_or_else(|| relay.address.to_string())
            })
        })
    });
    let names = Memo::new(move |previous: Option<&Vec<PhoneComputerName>>| {
        let mut names = workspace.with(|computers| {
            computers
                .iter()
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        });
        session.state.with(|received| {
            if let Some(received) = received {
                for computer in received.state.computers() {
                    if !names.contains(&computer.name) {
                        names.push(computer.name.clone());
                    }
                }
            }
        });
        if let Some(previous) = previous {
            keep_card_order(&mut names, previous);
        }
        names
    });
    let network = Memo::new(move |_| {
        session
            .state
            .with(|received| received.as_ref().map(|received| received.state.network()))
    });
    let connection = session.connection;
    view! {
        <div
            class="home-phone"
            data-testid=test_ids::HOME_PHONE.value()
            data-connection=move || connection.get().as_str()
        >
            <Show when=move || session.relay.with(Option::is_some) || names.with(Vec::is_empty)>
                <div class="home-phone-status" role="status">
                    <span class="home-phone-status-mark" aria-hidden="true">
                        <LucideIcon icon=icondata::LuSmartphone size=18 />
                    </span>
                    <span class="home-phone-host">
                        {move || {
                            host.get()
                                .unwrap_or_else(|| t_string!(i18n, home_phone.title).to_owned())
                        }}
                    </span>
                    <span
                        class="home-phone-connection"
                        data-testid=test_ids::HOME_PHONE_CONNECTION.value()
                        data-connection=move || connection.get().as_str()
                    >
                        {move || connection_label(i18n.get_locale(), connection.get())}
                    </span>
                </div>
            </Show>
            <Show when=move || connection.get().offers_retry()>
                <div class="home-phone-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        test_id=test_ids::HOME_PHONE_RETRY.value()
                        on_click=Callback::new(move |()| session.retry())
                    >
                        {t_string!(i18n, home_phone.try_again)}
                    </Button>
                </div>
            </Show>
            {move || {
                network
                    .get()
                    .and_then(|network| network_notice(i18n.get_locale(), network))
                    .map(|(title, body)| {
                        view! {
                            <NoticePanel>
                                <div
                                    class="home-phone-network"
                                    data-testid=test_ids::HOME_PHONE_NETWORK_NOTICE.value()
                                >
                                    <LucideIcon icon=icondata::LuWifiOff size=20 />
                                    <div>
                                        <p class="home-phone-network-title">{title}</p>
                                        <p class="home-phone-network-body">{body}</p>
                                    </div>
                                </div>
                            </NoticePanel>
                        }
                    })
            }}
            <Show when=move || {
                connection.get() == RelayConnection::Connected && names.with(Vec::is_empty)
            }>
                <div class="home-phone-empty">
                    <p class="home-phone-empty-title">{t_string!(i18n, home_phone.no_computers)}</p>
                    <p class="home-phone-empty-body">
                        {t_string!(i18n, home_phone.no_computers_body)}
                    </p>
                </div>
            </Show>
            <div
                class="home-phone-inventory"
                data-empty=move || names.with(Vec::is_empty).to_string()
            >
                <div class="home-phone-computers">
                    <For
                        each=move || names.get()
                        key=PhoneComputerName::clone
                        children=move |name| {
                            view! { <ComputerRow name session workspace now=now.into() /> }
                        }
                    />
                </div>
            </div>
            {move || {
                connection
                    .get()
                    .offers_relay_page()
                    .then(|| {
                        session
                            .relay
                            .with(|relay| relay.as_ref().map(|relay| relay.address.clone()))
                    })
                    .flatten()
                    .map(|address| {
                        let opens = td_string!(
                            i18n.get_locale(),
                            home_phone.relay_page_opens,
                            address = address.as_str()
                        );
                        view! {
                            <div class="home-phone-relay-page">
                                <a
                                    class="ui-button"
                                    data-variant="secondary"
                                    data-size="standard"
                                    href=address.to_string()
                                    target="_blank"
                                    rel="noopener noreferrer"
                                    data-testid=test_ids::HOME_PHONE_RELAY_PAGE.value()
                                >
                                    <LucideIcon icon=icondata::LuExternalLink size=18 />
                                    <span>{t_string!(i18n, home_phone.relay_page)}</span>
                                </a>
                                <p class="home-phone-relay-page-opens">{opens}</p>
                            </div>
                        }
                    })
            }}
        </div>
    }
}

// A box that becomes the gateway comes first in the workspace's answers. Keep it under
// the user's finger and append newcomers in the order in which they arrived.
fn keep_card_order(names: &mut [PhoneComputerName], previous: &[PhoneComputerName]) {
    names.sort_by_key(|name| {
        previous
            .iter()
            .position(|old| old == name)
            .unwrap_or(previous.len())
    });
}

/// One of the phone's computers: its kind, name, state, and what can be done about it now.
#[component]
fn ComputerRow(
    name: PhoneComputerName,
    session: RelaySession,
    workspace: WorkspaceComputers,
    now: Signal<Millis>,
) -> impl IntoView {
    let i18n = use_i18n();
    let row_name = name.clone();
    let shown = Memo::new(move |_| {
        let now = now.get();
        let phone = session.state.with(|received| {
            let received = received.as_ref()?;
            let computer = received
                .state
                .computers()
                .iter()
                .find(|computer| computer.name == row_name)?;
            let wake_sent_at = session.wakes.with(|wakes| {
                wakes.iter().find_map(|(name, wake)| match wake {
                    PageWake::Sent { at } if *name == row_name => Some(*at),
                    _ => None,
                })
            });
            Some((
                computer.kind,
                computer_card(
                    computer.state,
                    received.state.network(),
                    received.received_at,
                    wake_sent_at,
                    now,
                ),
            ))
        });
        workspace.with(|computers| {
            let state = computers
                .iter()
                .find_map(|(name, state)| (*name == row_name).then_some(state));
            let kind = phone.map_or_default(|(kind, _)| kind);
            let (card, server) = combined_card(
                state,
                phone.map(|(_, card)| card),
                RemoteHostTime::from_unix_millis(wall_clock::now_unix_ms()),
            )?;
            Some((kind, card, server))
        })
    });
    // Keep the inert progress line during the fold so a wrapped caption shrinks from its
    // actual height. Do not retain a Wake button once a computer answers.
    let progress_present = use_presence_with_exit(
        move || {
            shown.with(|row| {
                row.as_ref()
                    .is_some_and(|(_, card, _)| card.tag == ComputerTag::Waking)
            })
        },
        std::time::Duration::from_millis(320),
    );
    let action_card = Memo::new(move |previous: Option<&Option<ComputerCard>>| {
        let (_, card, _) = shown.get()?;
        if card.tag == ComputerTag::Awake
            && progress_present.get()
            && let Some(Some(previous)) = previous
            && previous.tag == ComputerTag::Waking
        {
            return Some(*previous);
        }
        Some(card)
    });
    let notice_name = name.clone();
    let notice = Memo::new(move |_| {
        let now = now.get();
        session.wakes.with(|wakes| {
            wakes.iter().find_map(|(name, wake)| match wake {
                PageWake::Answered { notice, at } if *name == notice_name => {
                    notice.shown_at(*at, now)
                }
                _ => None,
            })
        })
    });
    let asking_name = name.clone();
    let asking = Signal::derive(move || {
        session.wakes.with(|wakes| {
            wakes
                .iter()
                .any(|(name, wake)| *name == asking_name && *wake == PageWake::Asking)
        })
    });
    let label = name.as_str().to_owned();
    let wake_name = StoredValue::new(name.clone());
    let wake = Callback::new(move |()| session.wake(wake_name.get_value()));
    move || {
        let (kind, card, server) = shown.get()?;
        let action = action_card.get()?;
        let awake = card.tag == ComputerTag::Awake;
        let label = label.clone();
        let notice_computer = label.clone();
        let locale = i18n.get_locale();
        Some(view! {
            <Card presentation=CardPresentation::List>
                <article
                    class="home-phone-computer"
                    data-testid=test_ids::HOME_PHONE_COMPUTER.value()
                    data-computer=label.clone()
                    data-tag=card.tag.as_str()
                >
                    <div class="home-phone-computer-head">
                        <span class="home-phone-computer-kind" aria-hidden="true">
                            <LucideIcon icon=kind_icon(kind) size=22 />
                        </span>
                        <div class="home-phone-computer-identity">
                            <h2 class="home-phone-computer-name">{label.clone()}</h2>
                            <span
                                class="home-phone-computer-tag"
                                role="status"
                                data-tag=card.tag.as_str()
                            >
                                {tag_label(locale, card.tag)}
                            </span>
                        </div>
                        {card
                            .woke_after
                            .map(|after| {
                                view! {
                                    <span class="home-phone-computer-woke">
                                        {td_string!(
                                            locale, home_phone.woke_in, seconds = after.as_secs()
                                        )}
                                    </span>
                                }
                            })}
                    </div>
                    <div class="home-phone-offer" inert=awake>
                        <div class="home-phone-offer-body">
                            {match server {
                                Some(host) => {
                                    view! {
                                        <div class="home-phone-actions">
                                            <HostWakeAction
                                                host=Signal::stored(Some(host))
                                                with_icon=true
                                            />
                                        </div>
                                    }
                                        .into_any()
                                }
                                None => {
                                    view! {
                                        <ComputerAction
                                            card=action
                                            computer=label.clone()
                                            asking
                                            wake
                                        />
                                    }
                                        .into_any()
                                }
                            }}
                        </div>
                    </div>
                    {move || {
                        notice
                            .get()
                            .map(|notice| {
                                view! {
                                    <p
                                        class="home-phone-wake-notice"
                                        role="status"
                                        data-testid=test_ids::HOME_PHONE_WAKE_NOTICE.value()
                                    >
                                        {notice_label(i18n.get_locale(), notice, &notice_computer)}
                                    </p>
                                }
                            })
                    }}
                </article>
            </Card>
        })
    }
}

/// What a computer's card offers beneath its name.
#[component]
fn ComputerAction(
    card: ComputerCard,
    computer: String,
    #[prop(into)] asking: Signal<bool>,
    wake: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale();
    match card.offer {
        ComputerOffer::Nothing => ().into_any(),
        ComputerOffer::Wake { allowed } => view! {
            <div class="home-phone-actions">
                <Button
                    variant=ButtonVariant::Primary
                    disabled=!allowed
                    loading=asking
                    test_id=test_ids::HOME_PHONE_WAKE.value()
                    on_click=wake
                >
                    <LucideIcon icon=icondata::LuPower size=18 />
                    <span>{td_string!(locale, home_phone.wake, computer = computer.as_str())}</span>
                </Button>
            </div>
        }
        .into_any(),
        ComputerOffer::Waking { elapsed, percent } => view! {
            <div class="home-phone-waking" data-testid=test_ids::HOME_PHONE_WAKING.value()>
                <div
                    class="home-phone-progress"
                    role="progressbar"
                    aria-label=computer.clone()
                    aria-valuemin="0"
                    aria-valuemax="100"
                    aria-valuenow=percent.to_string()
                >
                    <span style:transform=format!(
                        "translateX({}%)",
                        i16::from(percent) - 100,
                    )></span>
                </div>
                <p class="home-phone-waking-line">
                    <span>
                        {td_string!(
                            locale,
                            home_phone.waking_usually,
                            computer = computer.as_str(),
                            seconds = PHONE_WAKE_DURATION_TYPICAL.as_secs()
                        )}
                    </span>
                    <strong>
                        {td_string!(locale, home_phone.elapsed, seconds = elapsed.as_secs())}
                    </strong>
                </p>
            </div>
        }
        .into_any(),
        ComputerOffer::Failed { waited, allowed } => view! {
            <div class="home-phone-failed" role="alert">
                <p class="home-phone-failed-title">
                    {td_string!(
                        locale, home_phone.no_answer_after, minutes = waited.as_secs() / 60
                    )}
                </p>
                <p class="home-phone-failed-body">
                    {td_string!(locale, home_phone.check_plugged_in, computer = computer.as_str())}
                </p>
                <div class="home-phone-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        disabled=!allowed
                        loading=asking
                        test_id=test_ids::HOME_PHONE_WAKE.value()
                        on_click=wake
                    >
                        <LucideIcon icon=icondata::LuRefreshCw size=18 />
                        <span>{t_string!(i18n, home_phone.try_again)}</span>
                    </Button>
                </div>
            </div>
        }
        .into_any(),
    }
}

const fn kind_icon(kind: PhoneComputerKind) -> icondata::Icon {
    match kind {
        PhoneComputerKind::Desktop => icondata::LuMonitor,
        PhoneComputerKind::Laptop => icondata::LuLaptop,
    }
}

fn connection_label(locale: Locale, connection: RelayConnection) -> &'static str {
    match connection {
        RelayConnection::NoRelay => td_string!(locale, home_phone.no_relay),
        RelayConnection::Unsupported => td_string!(locale, home_phone.unsupported),
        RelayConnection::CertificatesStale => td_string!(locale, home_phone.certificates_stale),
        RelayConnection::Connecting => td_string!(locale, home_phone.connecting),
        RelayConnection::Connected => td_string!(locale, home_phone.connected),
        RelayConnection::Unreachable => td_string!(locale, home_phone.unreachable),
        RelayConnection::OtherVersion => td_string!(locale, home_phone.other_version),
    }
}

fn network_notice(locale: Locale, network: PhoneNetwork) -> Option<(&'static str, &'static str)> {
    match network {
        PhoneNetwork::Home => None,
        PhoneNetwork::Elsewhere => Some((
            td_string!(locale, home_phone.not_on_home_wifi),
            td_string!(locale, home_phone.not_on_home_wifi_body),
        )),
        PhoneNetwork::Unknown => Some((
            td_string!(locale, home_phone.network_unknown),
            td_string!(locale, home_phone.network_unknown_body),
        )),
    }
}

fn tag_label(locale: Locale, tag: ComputerTag) -> &'static str {
    match tag {
        ComputerTag::Awake => td_string!(locale, home_phone.awake),
        ComputerTag::AsleepOrOff => td_string!(locale, home_phone.asleep_or_off),
        ComputerTag::Checking => td_string!(locale, home_phone.checking),
        ComputerTag::Unknown => td_string!(locale, home_phone.unknown),
        ComputerTag::Waking => td_string!(locale, home_phone.waking),
        ComputerTag::DidntWake => td_string!(locale, home_phone.didnt_wake),
    }
}

fn notice_label(locale: Locale, notice: WakeNotice, computer: &str) -> String {
    match notice {
        WakeNotice::Refused => td_string!(locale, home_phone.wake_refused).to_owned(),
        WakeNotice::NotAsleep => {
            td_string!(locale, home_phone.wake_not_asleep, computer = computer)
        }
        WakeNotice::NoSuchComputer => {
            td_string!(
                locale,
                home_phone.wake_no_such_computer,
                computer = computer
            )
        }
        WakeNotice::TooMany { retry_after } => td_string!(
            locale,
            home_phone.wake_too_many,
            seconds = retry_after.as_millis().div_ceil(1_000).max(1)
        ),
        WakeNotice::Unanswered => td_string!(locale, home_phone.wake_unanswered).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Context as _;

    use super::*;

    #[test]
    fn a_newly_awake_gateway_keeps_its_place_among_the_phones_computers() -> anyhow::Result<()> {
        let desk = PhoneComputerName::new("desk").context("desk")?;
        let lab = PhoneComputerName::new("lab").context("lab")?;
        let new = PhoneComputerName::new("new").context("new")?;
        let previous = [desk.clone(), lab.clone()];
        let mut current = [lab.clone(), new.clone(), desk.clone()];
        keep_card_order(&mut current, &previous);
        assert_eq!(current, [desk, lab, new]);
        Ok(())
    }
}
