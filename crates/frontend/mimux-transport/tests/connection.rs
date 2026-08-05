#![cfg(test)]

use mimux_transport::{
    client::{ConnCore, ConnEffect, ConnInput, ConnState},
    limits::BACKOFF_MAX_MS,
};

fn drain_client(client: &mut ConnCore) -> Vec<ConnEffect> {
    let mut effects = Vec::new();
    loop {
        match client.poll_effect() {
            ConnEffect::Timeout(_) => return effects,
            effect => effects.push(effect),
        }
    }
}

#[test]
fn reconnect_storm_backoff_is_monotonic_nondecreasing() {
    let mut client = ConnCore::new(0, 0);
    let mut now = 0u64;
    let mut delay_previous = 0u64;
    let mut reconnect_at_previous = 0u64;
    let mut delays = Vec::new();

    for attempt in 0..14 {
        client.handle_input(ConnInput::SocketClosed(now));
        let reconnect_at = loop {
            match client.poll_effect() {
                ConnEffect::Timeout(at) => break at,
                ConnEffect::StateChanged(ConnState::Connecting) => {}
                effect => panic!("attempt {attempt} produced unexpected effect: {effect:?}"),
            }
        };

        assert!(reconnect_at > now);
        assert!(reconnect_at > reconnect_at_previous);
        reconnect_at_previous = reconnect_at;

        let delay = reconnect_at - now;
        delays.push(delay);
        assert!(delay >= delay_previous, "backoff shrank: {delays:?}");
        assert!(delay <= BACKOFF_MAX_MS + BACKOFF_MAX_MS / 4);
        delay_previous = delay;

        client.handle_input(ConnInput::Timeout(reconnect_at));
        assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
        now = reconnect_at;
    }

    assert!(
        delays
            .iter()
            .filter(|&&delay| delay >= BACKOFF_MAX_MS)
            .count()
            >= 8
    );
}
