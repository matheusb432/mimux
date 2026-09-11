#![cfg(test)]

use mimux_transport::{
    Millis,
    client::{ConnCore, ConnEffect, ConnInput, ConnState, ConnectionDeadline},
    limits::{BACKOFF_MAX_MS, ReconnectAttempt},
};

const RECONNECT_ATTEMPTS: [ReconnectAttempt; 5] = [
    ReconnectAttempt::First,
    ReconnectAttempt::Second,
    ReconnectAttempt::Third,
    ReconnectAttempt::Fourth,
    ReconnectAttempt::Fifth,
];

fn drain_client(client: &mut ConnCore) -> Vec<ConnEffect> {
    let mut effects = Vec::new();
    loop {
        match client.poll_effect() {
            ConnEffect::Deadline(_) => return effects,
            effect => effects.push(effect),
        }
    }
}

fn active_deadline(effect: &ConnEffect) -> Millis {
    match effect {
        ConnEffect::Deadline(ConnectionDeadline::At(deadline)) => Some(*deadline),
        _ => None,
    }
    .unwrap()
}

fn wait_for_reconnect_deadline(client: &mut ConnCore, attempt: ReconnectAttempt) -> Millis {
    loop {
        match client.poll_effect() {
            ConnEffect::Deadline(ConnectionDeadline::At(deadline)) => return deadline,
            ConnEffect::StateChanged(ConnState::Reconnecting {
                attempt: reported_attempt,
            }) => assert_eq!(reported_attempt, attempt),
            effect => assert_eq!(
                effect,
                ConnEffect::StateChanged(ConnState::Reconnecting { attempt })
            ),
        }
    }
}

#[test]
fn reconnect_state_reports_attempt_budget() {
    let mut client = ConnCore::new(0, 0);

    client.handle_input(ConnInput::SocketClosed(0));
    let effects = drain_client(&mut client);

    let reconnecting = ConnState::Reconnecting {
        attempt: ReconnectAttempt::First,
    };
    assert_eq!(client.state(), reconnecting);
    assert!(effects.contains(&ConnEffect::StateChanged(reconnecting)));
}

#[test]
fn maximum_millis_remains_an_active_connection_ready_deadline() {
    let mut client = ConnCore::new(Millis::MAX, 0);

    client.handle_input(ConnInput::Connect(Millis::MAX));

    assert_eq!(
        client.poll_effect(),
        ConnEffect::StateChanged(ConnState::Connecting)
    );
    assert_eq!(client.poll_effect(), ConnEffect::OpenSocket);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::At(Millis::MAX))
    );
}

#[test]
fn unanswered_handshakes_advance_through_bounded_reconnect_cycle() {
    let mut client = ConnCore::new(0, 0);

    client.handle_input(ConnInput::SocketClosed(0));
    let _ = drain_client(&mut client);

    for (index, attempt) in RECONNECT_ATTEMPTS.into_iter().enumerate() {
        assert_eq!(client.state(), ConnState::Reconnecting { attempt });
        let reconnect_at = active_deadline(&client.poll_effect());
        client.handle_input(ConnInput::Timeout(reconnect_at));
        assert_eq!(client.poll_effect(), ConnEffect::OpenSocket);

        let connection_ready_deadline = active_deadline(&client.poll_effect());
        assert!(connection_ready_deadline > reconnect_at);
        client.handle_input(ConnInput::Timeout(connection_ready_deadline));

        let effects = drain_client(&mut client);
        assert!(effects.contains(&ConnEffect::CloseSocket));
        if let Some(next_attempt) = RECONNECT_ATTEMPTS.get(index + 1).copied() {
            assert!(
                effects.contains(&ConnEffect::StateChanged(ConnState::Reconnecting {
                    attempt: next_attempt,
                }))
            );
        } else {
            assert!(effects.contains(&ConnEffect::StateChanged(ConnState::Failed)));
        }
    }

    assert_eq!(client.state(), ConnState::Failed);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
}

#[test]
fn closed_socket_reconnect_cycle_stops_after_five_attempts() {
    let mut client = ConnCore::new(0, 0);
    let mut now = 0u64;
    let mut delay_previous = 0u64;
    let mut delays = Vec::new();

    for attempt in RECONNECT_ATTEMPTS {
        client.handle_input(ConnInput::SocketClosed(now));
        let reconnect_at = wait_for_reconnect_deadline(&mut client, attempt);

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
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
    assert_eq!(delays.len(), 5);
}

#[test]
fn manual_retry_resets_an_exhausted_cycle() {
    let mut client = ConnCore::new(0, 0);
    let mut now = 0;

    for _ in 0..5 {
        client.handle_input(ConnInput::SocketClosed(now));
        assert!(matches!(
            client.poll_effect(),
            ConnEffect::StateChanged(ConnState::Reconnecting { .. })
        ));
        let reconnect_at = active_deadline(&client.poll_effect());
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
            attempt: ReconnectAttempt::First,
        }
    );
}

#[test]
fn successful_handshake_resets_the_retry_budget() {
    let mut client = ConnCore::new(0, 0);

    client.handle_input(ConnInput::SocketClosed(0));
    assert_eq!(
        client.poll_effect(),
        ConnEffect::StateChanged(ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        })
    );
    let reconnect_at = active_deadline(&client.poll_effect());
    client.handle_input(ConnInput::Timeout(reconnect_at));
    assert_eq!(client.poll_effect(), ConnEffect::OpenSocket);
    client.handle_input(ConnInput::SocketOpen(reconnect_at + 1));
    client.handle_input(ConnInput::HandshakeAccepted(reconnect_at + 1));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::SocketClosed(reconnect_at + 2));

    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        }
    );
}

#[test]
fn disabled_automatic_reconnect_fails_without_reopening() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    client.handle_input(ConnInput::HandshakeAccepted(1));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::SocketClosed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed);
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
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
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );

    client.handle_input(ConnInput::Retry(2));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_reconciles_renderer_and_reopens_a_connected_connection() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    client.handle_input(ConnInput::HandshakeAccepted(1));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
    assert!(effects.contains(&ConnEffect::StateChanged(ConnState::Connecting)));
    assert!(effects.contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_replaces_a_stalled_connecting_socket() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    client.handle_input(ConnInput::HandshakeAccepted(1));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::VisibilityResumed(2));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(3));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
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
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
}

#[test]
fn visibility_resume_reconciles_renderer_without_replacing_a_nonresumable_connection() {
    let mut client = ConnCore::new(0, 0);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::SocketOpen(1));
    client.handle_input(ConnInput::HandshakeAccepted(1));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connected);
    assert_eq!(effects, [ConnEffect::ReconcileRendererAfterResume]);
}
