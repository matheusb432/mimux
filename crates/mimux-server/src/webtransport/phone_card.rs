//! Publishes the phone card's state.

use futures_util::stream;
use mimux_wire::pb;

use super::Updates;
use crate::phone_card::PhoneCardMonitor;

pub(super) fn watch(phone_card: &PhoneCardMonitor) -> Updates<pb::WatchPhoneCardResponse> {
    let mut states = phone_card.subscribe();
    states.mark_changed();
    phone_card.request_refresh();
    Box::pin(stream::unfold(states, |mut states| async move {
        states.changed().await.ok()?;
        let state = *states.borrow_and_update();
        let response = pb::WatchPhoneCardResponse {
            state: Some(state.into()),
        };
        Some((Ok(response), states))
    }))
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt as _;
    use mimux_models::{agents::AgentTime, phone_card::PhoneCardState};
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::phone_card::stand_in::{StandInAgents, StandInPublisher, local};

    async fn next_state(updates: &mut Updates<pb::WatchPhoneCardResponse>) -> PhoneCardState {
        let response = updates.next().await.unwrap().unwrap();
        PhoneCardState::try_from(response.state.unwrap()).unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn each_change_is_sent_after_the_first_state() {
        let monitor = PhoneCardMonitor::new(None);
        let mut updates = watch(&monitor);
        assert_eq!(next_state(&mut updates).await, PhoneCardState::Unconfigured);

        let (publisher, _requests) = StandInPublisher::new();
        let cancellation = CancellationToken::new();
        let worker = tokio::spawn(monitor.clone().run(
            publisher,
            StandInAgents::new(local(Vec::new())),
            || AgentTime::from_unix_micros(0),
            cancellation.clone(),
        ));
        assert!(matches!(
            next_state(&mut updates).await,
            PhoneCardState::Off { .. }
        ));
        let on = monitor.turn_on().await.unwrap();
        assert!(on.is_on());
        assert_eq!(next_state(&mut updates).await, on);
        let off = monitor.turn_off().await.unwrap();
        assert_eq!(next_state(&mut updates).await, off);

        cancellation.cancel();
        worker.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn opening_a_stream_finds_a_key_added_meanwhile() {
        let monitor = PhoneCardMonitor::new(None);
        let (publisher, _requests) = StandInPublisher::new();
        publisher.set_configured(false);
        let worker = tokio::spawn(monitor.clone().run(
            publisher.clone(),
            StandInAgents::new(local(Vec::new())),
            || AgentTime::from_unix_micros(0),
            CancellationToken::new(),
        ));
        assert_eq!(monitor.state().await, PhoneCardState::Unconfigured);

        publisher.set_configured(true);
        let mut updates = watch(&monitor);
        assert_eq!(next_state(&mut updates).await, PhoneCardState::Unconfigured);
        assert!(matches!(
            next_state(&mut updates).await,
            PhoneCardState::Off { .. }
        ));
        worker.abort();
    }
}
