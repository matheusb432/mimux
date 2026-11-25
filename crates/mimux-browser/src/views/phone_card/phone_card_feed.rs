//! Follows the phone card's state on the box in use while Home shows its switch and the page is
//! visible, and keeps the latest state between visits to Home.

use futures_util::{
    FutureExt as _,
    future::{AbortHandle, Abortable},
};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{GatewayMachine, phone_card::PhoneCardState};
use mimux_wire::pb::{WatchPhoneCardRequest, WatchPhoneCardResponse, stream_open};

use crate::{
    shared::{
        error::log_warning,
        foreground::{ForegroundContext, ForegroundGeneration, now_ms},
        grpc::RequestError,
        streaming::{Updates, reconnect_backoff::ReconnectBackoff},
    },
    views::connections::gateway::Gateway,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server without the phone card closes the stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

/// The state of the phone card with the box that reported it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct PhoneCardReport {
    machine: GatewayMachine,
    state: PhoneCardState,
}

impl PhoneCardReport {
    /// The state to show while the app calls `machine`; none for a box that holds no key, and none
    /// while only another box has reported.
    fn shown_on(&self, machine: &GatewayMachine) -> Option<PhoneCardState> {
        (self.machine == *machine && self.state != PhoneCardState::Unconfigured)
            .then_some(self.state)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PhoneCardContext {
    report: RwSignal<Option<PhoneCardReport>>,
    shown: Memo<Option<PhoneCardState>>,
    /// Whether a request to turn the card on or off is unanswered, which outlives a visit to Home.
    pub(super) switching: RwSignal<bool>,
}

impl PhoneCardContext {
    /// The state on the box in use, unless that box has no card to offer.
    pub(super) const fn shown(self) -> Memo<Option<PhoneCardState>> {
        self.shown
    }

    /// Follows the state while the calling component lives.
    pub(super) fn follow(self) {
        let grpc_client = expect_context::<MimuxClient>();
        let foreground = expect_context::<ForegroundContext>();
        let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
        Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
            let generation = foreground.is_visible().then(|| foreground.generation());
            if previous == Some(generation) {
                return generation;
            }
            abort_stream(abort_handle);
            if generation.is_some() {
                let (handle, registration) = AbortHandle::new_pair();
                abort_handle.set(Some(handle));
                let states = Abortable::new(
                    follow_states(grpc_client.clone(), self.report),
                    registration,
                );
                spawn_local(states.map(drop));
            }
            generation
        });
        on_cleanup(move || abort_stream(abort_handle));
    }
}

pub(crate) fn provide_phone_card() {
    let gateway = expect_context::<Gateway>();
    let report = RwSignal::new(None::<PhoneCardReport>);
    let shown = Memo::new(move |_| {
        let machine = gateway.machine();
        report.with(|report| report.as_ref()?.shown_on(&machine))
    });
    provide_context(PhoneCardContext {
        report,
        shown,
        switching: RwSignal::new(false),
    });
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn follow_states(grpc_client: MimuxClient, report: RwSignal<Option<PhoneCardReport>>) {
    let mut backoff = ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    loop {
        let updates = Updates::<WatchPhoneCardResponse>::open(
            grpc_client.clone(),
            stream_open::Request::PhoneCard(WatchPhoneCardRequest {}),
        )
        .await;
        let open_ms = match updates {
            Ok(updates) => {
                let opened_at = now_ms();
                consume_states(updates, report).await;
                Some(now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning(
                    "opening phone card stream failed",
                    RequestError::from(error),
                );
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_states(
    mut updates: Updates<WatchPhoneCardResponse>,
    report: RwSignal<Option<PhoneCardReport>>,
) {
    let machine = updates.gateway().clone();
    loop {
        match updates.message().await {
            Ok(Some(response)) => match response.state.map(PhoneCardState::try_from) {
                Some(Ok(state)) => report.set(Some(PhoneCardReport {
                    machine: machine.clone(),
                    state,
                })),
                Some(Err(error)) => {
                    log_warning("decoding phone card failed", error);
                    return;
                }
                None => {
                    log_warning(
                        "decoding phone card failed",
                        RequestError::invalid_response(),
                    );
                    return;
                }
            },
            Ok(None) => return,
            Err(error) => {
                log_warning("phone card stream failed", RequestError::from(error));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::MachineName;

    use super::*;

    const OFF: PhoneCardState = PhoneCardState::Off {
        last_failure: None,
        budget: None,
    };

    fn machine(name: &str) -> GatewayMachine {
        GatewayMachine::new(Some(MachineName::try_new(name.to_owned()).unwrap()))
    }

    fn shown(state: PhoneCardState, reported_by: &str, in_use: &str) -> Option<PhoneCardState> {
        PhoneCardReport {
            machine: machine(reported_by),
            state,
        }
        .shown_on(&machine(in_use))
    }

    #[test]
    fn the_card_shows_only_as_the_box_in_use_reported_it() {
        assert_eq!(shown(OFF, "tower", "tower"), Some(OFF));
        assert_eq!(shown(OFF, "tower", "gus"), None);
    }

    #[test]
    fn a_box_without_a_key_offers_no_card() {
        assert_eq!(shown(PhoneCardState::Unconfigured, "gus", "gus"), None);
    }
}
