//! Remembers the latest whole update a feed applied, so reopening the feed after a return to the
//! page or a reconnect lets the server answer that nothing changed instead of resending it.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::GatewayMachine;
use mimux_wire::feed_fingerprint::FeedFingerprint;

use super::FeedUpdate;

/// The update a feed holds and the box that sent it: a box names its own sessions with no host,
/// so another box's identical bytes would mean other sessions.
#[derive(Clone, Debug, PartialEq)]
struct HeldUpdate {
    gateway: GatewayMachine,
    fingerprint: FeedFingerprint,
}

/// What a received update asks of the feed's state.
#[derive(Debug, PartialEq)]
pub(crate) enum FeedReceipt<T> {
    /// The server answered that the update the feed holds is still current.
    Keep,
    Apply(T),
}

/// Updates smaller than this cost less to resend than naming them does: a request carries a
/// 9-byte fingerprint and the unchanged answer about 2 bytes.
const HELD_UPDATE_BYTES_MIN: usize = 16;

#[derive(Clone, Copy)]
pub(crate) struct HeldFeed(StoredValue<Option<HeldUpdate>>);

impl HeldFeed {
    pub(crate) fn new() -> Self {
        Self(StoredValue::new(None))
    }

    /// The fingerprint a reopening request names, while the client still calls the box whose
    /// update the feed holds.
    pub(crate) fn request(self, client: &MimuxClient) -> Option<u64> {
        self.0
            .with_value(|held| fingerprint_for(held.as_ref(), &client.gateway_machine()))
    }

    /// Holds a whole update from `gateway`, unless it is too small to be worth naming, and returns
    /// it to apply, or keeps what the feed holds when the update says it is unchanged.
    pub(crate) fn receive<T>(
        self,
        gateway: &GatewayMachine,
        update: FeedUpdate<T>,
        unchanged: bool,
    ) -> FeedReceipt<T> {
        if unchanged {
            return FeedReceipt::Keep;
        }
        self.0.set_value(
            (update.encoded_bytes >= HELD_UPDATE_BYTES_MIN).then(|| HeldUpdate {
                gateway: gateway.clone(),
                fingerprint: update.fingerprint,
            }),
        );
        FeedReceipt::Apply(update.message)
    }

    /// Stops naming the held update, as when the state it produced is replaced or discarded.
    pub(crate) fn forget(self) {
        self.0.set_value(None);
    }
}

fn fingerprint_for(held: Option<&HeldUpdate>, gateway: &GatewayMachine) -> Option<u64> {
    held.filter(|held| &held.gateway == gateway)
        .map(|held| held.fingerprint.to_wire())
}

#[cfg(test)]
mod tests {
    use mimux_models::MachineName;

    use super::*;

    fn machine(name: &str) -> GatewayMachine {
        GatewayMachine::new(Some(MachineName::try_new(name.to_owned()).unwrap()))
    }

    #[test]
    fn a_reopening_names_the_held_update_only_toward_the_box_that_sent_it() {
        let held = HeldUpdate {
            gateway: machine("tower"),
            fingerprint: FeedFingerprint::from_wire(7),
        };
        assert_eq!(fingerprint_for(Some(&held), &machine("tower")), Some(7));
        assert_eq!(fingerprint_for(Some(&held), &machine("gus")), None);
        assert_eq!(fingerprint_for(None, &machine("tower")), None);
    }
}
