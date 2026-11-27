//! Follows the phone card's state on the box in use while Home shows its switch and the page is
//! visible, and keeps the latest state between visits to Home.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{GatewayMachine, phone_card::PhoneCardState};
use mimux_wire::pb::{WatchPhoneCardRequest, WatchPhoneCardResponse, stream_open};

use crate::{
    shared::{
        grpc::RequestError,
        streaming::{
            FeedUpdate,
            visible_feed::{UndecodableUpdate, VisibleFeed, follow_while_visible},
        },
    },
    views::connections::gateway::Gateway,
};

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
        follow_while_visible(move || PhoneCardStream {
            report: self.report,
        });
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

struct PhoneCardStream {
    report: RwSignal<Option<PhoneCardReport>>,
}

impl VisibleFeed for PhoneCardStream {
    type Message = WatchPhoneCardResponse;
    const NAME: &'static str = "phone card";
    /// A server without the phone card closes the stream at once, so reopening backs off this far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, _client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::PhoneCard(WatchPhoneCardRequest {})
    }

    fn receive(
        &mut self,
        gateway: &GatewayMachine,
        update: FeedUpdate<WatchPhoneCardResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let state = update
            .message
            .state
            .ok_or_else(|| UndecodableUpdate::new(RequestError::invalid_response()))?;
        let state = PhoneCardState::try_from(state).map_err(UndecodableUpdate::new)?;
        self.report.set(Some(PhoneCardReport {
            machine: gateway.clone(),
            state,
        }));
        Ok(())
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
