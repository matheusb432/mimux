use transport::{
    client::{ConnCore, ConnEffect, ConnInput, ConnState},
    limits::BACKOFF_MAX_MS,
};
use wire::terminal::LIVENESS_TIMEOUT_MS;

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
fn suspend_then_resume_reconnects_without_replay_protocol() {
    let mut client = ConnCore::new(0, 7);

    client.handle_input(ConnInput::Connect(0));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);

    client.handle_input(ConnInput::SocketOpen(0));
    assert_eq!(
        drain_client(&mut client),
        vec![ConnEffect::StateChanged(ConnState::Connected)]
    );
    client.handle_input(ConnInput::FrameReceived(100));
    let _ = drain_client(&mut client);

    let dead_at = LIVENESS_TIMEOUT_MS + 101;
    client.handle_input(ConnInput::Timeout(dead_at));
    let effects = drain_client(&mut client);
    assert_eq!(client.state(), ConnState::Failed);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, ConnEffect::StateChanged(ConnState::Failed)))
    );

    let reconnect_at = dead_at + ConnCore::backoff_ms(0, 7);
    client.handle_input(ConnInput::Timeout(reconnect_at));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);

    client.handle_input(ConnInput::SocketOpen(reconnect_at));
    assert_eq!(
        drain_client(&mut client),
        vec![ConnEffect::StateChanged(ConnState::Connected)]
    );
    assert_eq!(client.state(), ConnState::Connected);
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
