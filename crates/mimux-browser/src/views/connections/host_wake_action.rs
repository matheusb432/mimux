//! The Wake action each place that shows an unavailable host offers: a button that wakes it, how
//! the wake goes, or why the box the app calls cannot wake it now.

use std::time::Duration;

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::{
    host_wake_label, host_wake_progress_message, host_wake_refusal_message,
    host_wake_waiting_message, use_i18n,
};
use mimux_models::{RemoteHost, RemoteHostWake, RemoteHostWakeProgress, RemoteHostWakeRefusal};
use mimux_ui_contracts::test_ids;

use super::{
    gateway::Gateway,
    gateway_monitor::GatewayReachabilityStatus,
    host_wake::{HostWakes, box_that_can_wake},
};
use crate::{
    shared::ui::{button::Button, lucide_icon::LucideIcon},
    views::{
        home_phone::computer_card::percent_of_usual_wait,
        terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    },
};

/// Names a wake's progress for styles and browser checks, independent of the displayed words.
const fn progress_name(progress: RemoteHostWakeProgress) -> &'static str {
    match progress {
        RemoteHostWakeProgress::Sending => "sending",
        RemoteHostWakeProgress::Waiting { .. } => "waiting",
        RemoteHostWakeProgress::Answered => "answered",
        RemoteHostWakeProgress::Refused(_) => "refused",
        RemoteHostWakeProgress::Failed => "failed",
        RemoteHostWakeProgress::TimedOut => "timed-out",
    }
}

/// Offers to wake `host` while the box the app calls lists it as unavailable and can wake it,
/// shows how a wake the app asked for goes, and says why that box cannot wake it when it is on
/// another network or cannot tell which, naming another box that answers and can.
#[component]
pub(crate) fn HostWakeAction(#[prop(into)] host: Signal<Option<RemoteHost>>) -> impl IntoView {
    let host_wakes = expect_context::<HostWakes>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let gateway = expect_context::<Gateway>();
    let reachability = expect_context::<GatewayReachabilityStatus>();
    let offer = Memo::new(move |_| {
        let host = host.get()?;
        available
            .remote_hosts()
            .into_iter()
            .find(|listed| listed.host == host)?
            .wake_offer()
    });
    let requested = Memo::new(move |_| host.get().and_then(|host| host_wakes.get_by_host(&host)));
    let able_box = Memo::new(move |_| {
        let host = host.get()?;
        let origin = reachability.boxes.with(|boxes| {
            box_that_can_wake(&host, &gateway.origin(), boxes, &gateway.peers_by_box())
        })?;
        Some(gateway.name_of(&origin))
    });
    let pending = Signal::derive(move || {
        requested.with(|requested| {
            requested
                .as_ref()
                .is_some_and(|requested| requested.progress.is_pending())
        })
    });
    let offered =
        Signal::derive(move || offer.get() == Some(RemoteHostWake::Ready) || pending.get());
    let message = wake_message(host, offer, requested, able_box, host_wakes, gateway);
    let waiting = Memo::new(move |_| requested.get()?.progress.waited(host_wakes.now()));
    let computer = Signal::derive(move || host.get().map_or_default(|host| host.to_string()));
    let on_click = Callback::new(move |()| {
        if let Some(host) = host.get_untracked() {
            host_wakes.wake(host);
        }
    });
    view! {
        <Show when=move || offered.get() || message.with(Option::is_some)>
            <div class="host-wake" data-host=move || host.get().map(|host| host.to_string())>
                <Show when=move || offered.get() && waiting.get().is_none()>
                    <WakeButton
                        computer
                        loading=pending
                        test_id=test_ids::HOST_WAKE.value()
                        on_click
                    />
                </Show>
                {move || {
                    waiting
                        .get()
                        .map(|elapsed| {
                            let percent = percent_of_usual_wait(elapsed);
                            view! { <WakeProgress computer=computer.get() elapsed percent /> }
                        })
                }}
                <Show when=move || waiting.get().is_none()>
                    <p
                        class="host-wake-status"
                        role="status"
                        data-testid=test_ids::HOST_WAKE_STATUS.value()
                        data-progress=move || {
                            requested
                                .with(|requested| {
                                    requested
                                        .as_ref()
                                        .map(|requested| progress_name(requested.progress))
                                })
                        }
                    >
                        {move || message.get()}
                    </p>
                </Show>
            </div>
        </Show>
    }
}

fn wake_message(
    host: Signal<Option<RemoteHost>>,
    offer: Memo<Option<RemoteHostWake>>,
    requested: Memo<Option<super::host_wake::HostWake>>,
    able_box: Memo<Option<String>>,
    host_wakes: HostWakes,
    gateway: Gateway,
) -> Memo<Option<String>> {
    let i18n = use_i18n();
    Memo::new(move |_| {
        let host = host.get()?;
        let locale = i18n.get_locale();
        let able_box = able_box.get();
        match (requested.get(), offer.get()) {
            (Some(requested), _) => Some(host_wake_progress_message(
                locale,
                host.as_ref(),
                &requested.sender,
                able_box.as_deref(),
                requested.progress,
                host_wakes.now(),
            )),
            (None, Some(RemoteHostWake::Refused(refusal)))
                if refusal != RemoteHostWakeRefusal::Unconfigured =>
            {
                Some(host_wake_refusal_message(
                    locale,
                    host.as_ref(),
                    &gateway.name(),
                    able_box.as_deref(),
                    refusal,
                ))
            }
            _ => None,
        }
    })
}

#[component]
pub(crate) fn WakeButton(
    computer: Signal<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    loading: Signal<bool>,
    test_id: &'static str,
    on_click: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Button disabled loading test_id on_click>
            <LucideIcon icon=icondata::LuPower size=18 />
            <span>{move || host_wake_label(i18n.get_locale(), &computer.get())}</span>
        </Button>
    }
}

#[component]
pub(crate) fn WakeProgress(computer: String, elapsed: Duration, percent: u8) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale();
    let caption = host_wake_waiting_message(locale, &computer, elapsed);
    view! {
        <div class="home-phone-waking" data-testid=test_ids::HOME_PHONE_WAKING.value()>
            <div
                class="home-phone-progress"
                role="progressbar"
                aria-label=computer
                aria-valuemin="0"
                aria-valuemax="100"
                aria-valuenow=percent.to_string()
            >
                <span style:transform=format!("translateX({}%)", i16::from(percent) - 100)></span>
            </div>
            <p class="home-phone-waking-line">
                <span>{caption}</span>
                <strong>
                    {td_string!(locale, home_phone.elapsed, seconds = elapsed.as_secs())}
                </strong>
            </p>
        </div>
    }
}
