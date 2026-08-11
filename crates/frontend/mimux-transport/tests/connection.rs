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
fn reconnect_state_reports_attempt_budget() {
    let mut client = ConnCore::new(0, 0);

    client.handle_input(ConnInput::SocketClosed(0));
    let effects = drain_client(&mut client);

    let reconnecting = ConnState::Reconnecting {
        attempt: 1,
        attempts_max: 5,
    };
    assert_eq!(client.state(), reconnecting);
    assert!(effects.contains(&ConnEffect::StateChanged(reconnecting)));
}

#[test]
fn reconnect_cycle_stops_after_five_attempts() {
    let mut client = ConnCore::new(0, 0);
    let mut now = 0u64;
    let mut delay_previous = 0u64;
    let mut delays = Vec::new();

    for attempt in 1..=5 {
        client.handle_input(ConnInput::SocketClosed(now));
        let reconnect_at = loop {
            match client.poll_effect() {
                ConnEffect::Timeout(at) => break at,
                ConnEffect::StateChanged(ConnState::Reconnecting {
                    attempt: reported_attempt,
                    attempts_max: 5,
                }) if reported_attempt == attempt => {}
                effect => panic!("attempt {attempt} produced unexpected effect: {effect:?}"),
            }
        };

        assert!(reconnect_at > now);
        let delay = reconnect_at - now;
        delays.push(delay);
        assert!(delay >= delay_previous, "backoff shrank: {delays:?}");
        assert!(delay <= BACKOFF_MAX_MS + BACKOFF_MAX_MS / 4);
        delay_previous = delay;

        client.handle_input(ConnInput::Timeout(reconnect_at));
        assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
        now = reconnect_at;
    }

    client.handle_input(ConnInput::SocketClosed(now));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed);
    assert!(effects.contains(&ConnEffect::StateChanged(ConnState::Failed)));
    assert_eq!(client.poll_effect(), ConnEffect::Timeout(u64::MAX));
    assert_eq!(delays.len(), 5);
}

#[test]
fn manual_retry_resets_an_exhausted_cycle() {
    let mut client = ConnCore::new(0, 0);
    let mut now = 0;

    for _ in 0..5 {
        client.handle_input(ConnInput::SocketClosed(now));
        let reconnect_at = match client.poll_effect() {
            ConnEffect::StateChanged(ConnState::Reconnecting { .. }) => {
                match client.poll_effect() {
                    ConnEffect::Timeout(reconnect_at) => reconnect_at,
                    effect => panic!("missing reconnect deadline: {effect:?}"),
                }
            }
            effect => panic!("missing reconnect state: {effect:?}"),
        };
        client.handle_input(ConnInput::Timeout(reconnect_at));
        assert_eq!(client.poll_effect(), ConnEffect::OpenSocket);
        now = reconnect_at;
    }
    client.handle_input(ConnInput::SocketClosed(now));
    let _ = drain_client(&mut client);
    assert_eq!(client.state(), ConnState::Failed);

    client.handle_input(ConnInput::Retry(now + 1));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::OpenSocket));
    client.handle_input(ConnInput::SocketClosed(now + 2));
    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: 1,
            attempts_max: 5,
        }
    );
}

#[test]
fn successful_socket_open_resets_the_retry_budget() {
    let mut client = ConnCore::new(0, 0);

    client.handle_input(ConnInput::SocketClosed(0));
    let reconnect_at = match client.poll_effect() {
        ConnEffect::StateChanged(ConnState::Reconnecting { attempt: 1, .. }) => {
            match client.poll_effect() {
                ConnEffect::Timeout(reconnect_at) => reconnect_at,
                effect => panic!("missing reconnect deadline: {effect:?}"),
            }
        }
        effect => panic!("missing first reconnect state: {effect:?}"),
    };
    client.handle_input(ConnInput::Timeout(reconnect_at));
    assert_eq!(client.poll_effect(), ConnEffect::OpenSocket);
    client.handle_input(ConnInput::SocketOpen(reconnect_at + 1));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::SocketClosed(reconnect_at + 2));

    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: 1,
            attempts_max: 5,
        }
    );
}

#[test]
fn disabled_automatic_reconnect_fails_without_reopening() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::SocketClosed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed);
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(client.poll_effect(), ConnEffect::Timeout(u64::MAX));
}

#[test]
fn server_rejection_stays_failed_until_manual_retry() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::Rejected);
    client.handle_input(ConnInput::SocketClosed(1));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed);
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(client.poll_effect(), ConnEffect::Timeout(u64::MAX));

    client.handle_input(ConnInput::Retry(2));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_reopens_a_connected_connection() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::StateChanged(ConnState::Connecting)));
    assert!(effects.contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_does_not_restart_a_failed_connection() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Rejected);
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(1));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed);
    assert!(!effects.contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_does_not_replace_a_nonresumable_connection() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connected);
    assert!(!effects.contains(&ConnEffect::OpenSocket));
}
