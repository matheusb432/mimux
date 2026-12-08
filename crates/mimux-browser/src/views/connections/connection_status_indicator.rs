//! The connection status in every screen's app bar but Connections', from the pairing check, the
//! boxes' reachability, and the snapshot the app shows until its box answers, with the details it
//! opens.

use leptos::{prelude::*, task::spawn_local};
use leptos_router::{NavigateOptions, hooks::use_location};
use mimux_models::connections::ConnectionOrigin;

use super::{
    authentication_gate::{ConnectionSession, reload_onto_client_of},
    connection_status::{
        AuthenticationState, ConnectionFacts, ConnectionStatus, ConnectionStatusTone, KeptAwakeBox,
        OtherBoxes, RetryOutcome, kept_awake_boxes, reported_unavailable_hosts,
    },
    connection_status_mark::{
        AppUpdate, ConnectionStatusActions, ConnectionStatusDetails, ConnectionStatusMark,
    },
    gateway::Gateway,
    gateway_monitor::GatewayReachabilityStatus,
    saved_data_age::follow_saved_data_age,
    wake_relay::WakeRelayOffer,
};
use crate::shared::{
    snapshot_store::SnapshotStore, ui::app_bar::AppBarStatus, unsaved_changes::use_guarded_navigate,
};

const CONNECTIONS_PATH: &str = "/settings/connections";
/// Keeps a prompt first answer from flashing the connecting status.
const CONNECTING_STATUS_DELAY_MS: u32 = 800;
/// How long the details show a successful retry before closing themselves.
const CONNECTED_OUTCOME_MS: u32 = 1_500;

/// The tone of the status the app bars show, for marks outside them such as the tab rail's.
#[derive(Clone, Copy)]
pub(crate) struct ShownConnectionTone(pub(crate) Signal<Option<ConnectionStatusTone>>);

/// Provides the status every app bar shows and the tone the tab rail marks, and returns the
/// details the status opens, which the application mounts once.
pub(crate) fn provide_connection_status() -> impl IntoView {
    let session = expect_context::<ConnectionSession>();
    let reachability = expect_context::<GatewayReachabilityStatus>();
    let snapshot = expect_context::<SnapshotStore>();
    let showing_saved_data = snapshot.showing_saved_data();
    let saved_data = follow_saved_data_age(snapshot.saved_data_shown_since());
    let status = classified_status(session, reachability, showing_saved_data);
    let dismissed = RwSignal::new(None::<ConnectionStatus>);
    let shown = shown_status(status, dismissed);
    // The details keep the last status they explained while open, so a retry that succeeds
    // reports its outcome instead of emptying them.
    let explained = Memo::new(move |previous: Option<&ConnectionStatus>| {
        let status = shown.get();
        match (status, previous) {
            (ConnectionStatus::Hidden, Some(previous)) => previous.clone(),
            (status, _) => status,
        }
    });
    let open = RwSignal::new(false);
    let retry = retry_outcome(session, reachability);
    close_after_reconnecting(retry, open);
    let app_update = RwSignal::new(AppUpdate::Idle);
    let kept_awake = kept_awake(session);
    let actions = status_actions(
        session,
        reachability,
        status,
        dismissed,
        open,
        retry,
        app_update,
    );
    let on_open = Callback::new(move |()| {
        if !retry.get_untracked().is_pending() {
            retry.set(RetryOutcome::Idle);
        }
        open.set(true);
    });
    provide_context(wake_relay_offer(status));
    provide_context(ShownConnectionTone(Signal::derive(move || {
        shown.with(ConnectionStatus::tone)
    })));
    provide_context(AppBarStatus(ViewFn::from(move || {
        view! { <ConnectionStatusMark status=shown saved_data on_open /> }
    })));
    view! {
        <ConnectionStatusDetails
            open
            status=explained
            saved_data
            retry
            error=session.error
            app_update
            kept_awake
            actions
        />
    }
}

/// Offers the home phone while the app keeps a wake relay and `status`, shown or not, as on
/// Connections, says no box answers.
fn wake_relay_offer(status: Memo<ConnectionStatus>) -> WakeRelayOffer {
    let gateway = expect_context::<Gateway>();
    let offered = Memo::new(move |offered_before: Option<&bool>| {
        status.with(|status| status.offers_wake_relay(offered_before.copied().unwrap_or_default()))
    });
    WakeRelayOffer(Signal::derive(move || {
        offered.get() && gateway.wake_relay().is_some()
    }))
}

fn kept_awake(session: ConnectionSession) -> Memo<Vec<KeptAwakeBox>> {
    let gateway = expect_context::<Gateway>();
    let available = use_context::<
        crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    >();
    Memo::new(move |_| {
        let remote_hosts = available.map_or_default(
            crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext::remote_hosts,
        );
        kept_awake_boxes(&gateway.name(), session.sleep_holds.get(), &remote_hosts)
    })
}

fn classified_status(
    session: ConnectionSession,
    reachability: GatewayReachabilityStatus,
    showing_saved_data: Signal<bool>,
) -> Memo<ConnectionStatus> {
    let gateway = expect_context::<Gateway>();
    let available = use_context::<
        crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    >();
    Memo::new(move |_| {
        let last_known_hosts = available.map_or_default(
            crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext::remote_hosts,
        );
        let unavailable_hosts = reported_unavailable_hosts(&last_known_hosts);
        let gateway_answer = reachability.gateway_answer.get();
        let name = gateway.name();
        let left_origin = reachability.left.get();
        let left = left_origin.as_ref().map(|origin| gateway.name_of(origin));
        let announced = reachability.announced.get();
        let announced_by = |origin: Option<&ConnectionOrigin>| {
            announced
                .as_ref()
                .filter(|announced| Some(&announced.origin) == origin)
                .map(|announced| announced.down)
        };
        let version_mismatch = session.version_mismatch.get();
        ConnectionStatus::classify(ConnectionFacts {
            authentication: session.state.get(),
            checking: session.checking.get(),
            version_mismatch: version_mismatch.as_ref(),
            showing_saved_data: showing_saved_data.get(),
            gateway: &name,
            others: reachability.others.get(),
            left: left.as_deref(),
            left_announced: announced_by(left_origin.as_ref()),
            gateway_announced: announced_by(Some(&gateway.origin())),
            unavailable_hosts: &unavailable_hosts,
            last_known_hosts: &last_known_hosts,
            gateway_answer: gateway_answer.as_ref(),
        })
    })
}

/// Hides the status on Connections, which shows the same state in place, a first check until it
/// outlasts a prompt answer, and a status the user dismissed until it changes.
fn shown_status(
    status: Memo<ConnectionStatus>,
    dismissed: RwSignal<Option<ConnectionStatus>>,
) -> Memo<ConnectionStatus> {
    let location = use_location();
    let connecting_delay_elapsed = RwSignal::new(false);
    spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(CONNECTING_STATUS_DELAY_MS).await;
        connecting_delay_elapsed.try_set(true);
    });
    Memo::new(move |_| {
        let status = status.get();
        let hidden = location.pathname.get() == CONNECTIONS_PATH
            || (matches!(status, ConnectionStatus::Connecting { .. })
                && !connecting_delay_elapsed.get())
            || dismissed.with(|dismissed| dismissed.as_ref() == Some(&status));
        if hidden {
            ConnectionStatus::Hidden
        } else {
            status
        }
    })
}

/// Closes the details shortly after a retry reconnects, once its outcome had time to show.
fn close_after_reconnecting(retry: RwSignal<RetryOutcome>, open: RwSignal<bool>) {
    Effect::new(move |_| {
        if retry.get() != RetryOutcome::Connected {
            return;
        }
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(CONNECTED_OUTCOME_MS).await;
            if retry.try_get_untracked() == Some(RetryOutcome::Connected) {
                open.try_set(false);
            }
        });
    });
}

/// Follows the checks a retry starts until they settle.
fn retry_outcome(
    session: ConnectionSession,
    reachability: GatewayReachabilityStatus,
) -> RwSignal<RetryOutcome> {
    let retry = RwSignal::new(RetryOutcome::Idle);
    let busy = Signal::derive(move || {
        session.checking.get() || reachability.others.get() == OtherBoxes::Checking
    });
    Effect::new(move |_| {
        let observed = retry.get_untracked().observe(
            busy.get(),
            session.state.get() == AuthenticationState::Paired,
        );
        if observed != retry.get_untracked() {
            retry.set(observed);
        }
    });
    retry
}

fn status_actions(
    session: ConnectionSession,
    reachability: GatewayReachabilityStatus,
    status: Memo<ConnectionStatus>,
    dismissed: RwSignal<Option<ConnectionStatus>>,
    open: RwSignal<bool>,
    retry: RwSignal<RetryOutcome>,
    app_update: RwSignal<AppUpdate>,
) -> ConnectionStatusActions {
    let navigate = use_guarded_navigate();
    ConnectionStatusActions {
        retry: Callback::new(move |()| {
            session.retry();
            reachability.check_now();
            retry.update(|retry| *retry = retry.start());
        }),
        connections: Callback::new(move |()| {
            open.set(false);
            navigate(CONNECTIONS_PATH, NavigateOptions::default());
        }),
        dismiss: Callback::new(move |()| {
            dismissed.set(Some(status.get_untracked()));
            open.set(false);
        }),
        update_app: Callback::new(move |()| {
            if app_update.get_untracked() == AppUpdate::Updating {
                return;
            }
            let Some(source) = status.with_untracked(|status| status.app_update_source().cloned())
            else {
                return;
            };
            app_update.set(AppUpdate::Updating);
            spawn_local(async move {
                if !reload_onto_client_of(&source).await {
                    app_update.try_set(AppUpdate::Failed);
                }
            });
        }),
    }
}
