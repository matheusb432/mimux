#![cfg(test)]

use mimux_transport::{
    Millis,
    client::{
        ConnCore, ConnEffect, ConnFailure, ConnInput, ConnState, ConnectionDeadline, InputRoute,
        ResumeStrategy,
    },
    held_input::{HeldInput, HeldInputRelease, HoldOutcome},
    limits::{
        BACKOFF_MAX_MS, CONNECTION_READY_TIMEOUT_MS, RESUME_PROBE_TIMEOUT_UNMEASURED_MS,
        ReconnectAttempt, SESSION_OPEN_RETRY_DELAY_MAX_MS,
    },
    pause::StreamDemand,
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
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);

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
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);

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
fn a_held_opening_waits_without_a_deadline_until_it_is_released() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));
    client.handle_input(ConnInput::OpeningHeld);
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::Timeout(10 * CONNECTION_READY_TIMEOUT_MS));
    assert_eq!(client.state(), ConnState::Connecting);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );

    client.handle_input(ConnInput::OpeningReleased(50_000));
    assert_eq!(
        active_deadline(&client.poll_effect()),
        50_000 + CONNECTION_READY_TIMEOUT_MS
    );
    client.handle_input(ConnInput::OpenRequestSent);
    client.handle_input(ConnInput::Timeout(50_000 + CONNECTION_READY_TIMEOUT_MS));
    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
}

#[test]
fn unanswered_handshakes_advance_through_bounded_reconnect_cycle() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);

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
            assert!(
                effects.contains(&ConnEffect::StateChanged(ConnState::Failed(
                    ConnFailure::AttemptsSpent
                )))
            );
        }
    }

    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
}

#[test]
fn closed_socket_reconnect_cycle_stops_after_five_attempts() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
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

    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );
    assert!(
        effects.contains(&ConnEffect::StateChanged(ConnState::Failed(
            ConnFailure::AttemptsSpent
        )))
    );
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
    assert_eq!(delays.len(), 5);
}

#[test]
fn manual_retry_resets_an_exhausted_cycle() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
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
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );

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
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);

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
    client.handle_input(ConnInput::HandshakeAccepted);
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
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::HandshakeAccepted);
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::SocketClosed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
}

#[test]
fn server_rejection_stays_failed_until_manual_retry() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::Rejected);
    client.handle_input(ConnInput::SocketClosed(1));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );

    client.handle_input(ConnInput::Retry(2));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
}

#[test]
fn visibility_resume_reopens_with_the_reopen_strategy() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::HandshakeAccepted);
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
    assert!(effects.contains(&ConnEffect::StateChanged(ConnState::Connecting)));
    assert!(effects.contains(&ConnEffect::OpenSocket));
}

fn connected_with_resume_probe() -> ConnCore {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::HandshakeAccepted);
    let _ = drain_client(&mut client);
    client
}

fn resume_probe(client: &mut ConnCore, now: Millis) -> u64 {
    client.handle_input(ConnInput::VisibilityResumed(now));
    let effects = drain_client(client);
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    effects
        .iter()
        .find_map(|effect| match effect {
            ConnEffect::SendResumeProbe(nonce) => Some(*nonce),
            _ => None,
        })
        .unwrap()
}

#[test]
fn acknowledged_foreground_probe_keeps_the_stream_after_short_or_long_backgrounding() {
    for resumed_at in [2, 60_000] {
        let mut client = connected_with_resume_probe();
        let nonce = resume_probe(&mut client, resumed_at);
        client.handle_input(ConnInput::ResumeProbeAcknowledged {
            nonce,
            now: resumed_at + 1,
        });
        client.handle_input(ConnInput::Timeout(
            resumed_at + RESUME_PROBE_TIMEOUT_UNMEASURED_MS,
        ));
        let effects = drain_client(&mut client);
        assert_eq!(client.state(), ConnState::Connected);
        assert!(!effects.contains(&ConnEffect::OpenSocket));
        assert!(!effects.contains(&ConnEffect::ResumeProbeUnanswered));
        assert_eq!(
            effects
                .iter()
                .filter(|effect| **effect == ConnEffect::ResumeVerified)
                .count(),
            1
        );
    }
}

#[test]
fn foreground_replacement_deadline_includes_the_probe_wait() {
    let mut client = connected_with_resume_probe();
    let resumed_at = 60_000;
    let _ = resume_probe(&mut client, resumed_at);
    client.handle_input(ConnInput::Timeout(
        resumed_at + RESUME_PROBE_TIMEOUT_UNMEASURED_MS,
    ));
    let effects = drain_client(&mut client);
    let unanswered = effects
        .iter()
        .position(|effect| *effect == ConnEffect::ResumeProbeUnanswered);
    let open = effects
        .iter()
        .position(|effect| *effect == ConnEffect::OpenSocket);
    assert!(
        unanswered.is_some() && unanswered < open,
        "the transport is judged before its replacement stream opens: {effects:?}"
    );
    assert_eq!(active_deadline(&client.poll_effect()), resumed_at + 2_000);

    client.handle_input(ConnInput::Timeout(resumed_at + 2_000));
    let effects = drain_client(&mut client);
    let recover = effects
        .iter()
        .position(|effect| *effect == ConnEffect::RecoverTransport)
        .unwrap();
    let close = effects
        .iter()
        .position(|effect| *effect == ConnEffect::CloseSocket)
        .unwrap();
    assert!(recover < close);
    assert!(effects.contains(&ConnEffect::CloseSocket));
    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        }
    );
    let retry_at = active_deadline(&client.poll_effect());
    client.handle_input(ConnInput::Timeout(retry_at));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(
        active_deadline(&client.poll_effect()),
        retry_at + CONNECTION_READY_TIMEOUT_MS
    );
}

#[test]
fn foreground_restarts_an_exhausted_transient_cycle() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    let mut now = 0;
    for _ in 0..5 {
        client.handle_input(ConnInput::SocketClosed(now));
        let _ = drain_client(&mut client);
        now = active_deadline(&client.poll_effect());
        client.handle_input(ConnInput::Timeout(now));
        let _ = drain_client(&mut client);
    }
    client.handle_input(ConnInput::SocketClosed(now));
    let _ = drain_client(&mut client);
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );

    client.handle_input(ConnInput::VisibilityResumed(now + 60_000));
    let effects = drain_client(&mut client);
    assert_eq!(client.state(), ConnState::Connecting);
    assert!(effects.contains(&ConnEffect::OpenSocket));
}

#[test]
fn queued_frames_old_acknowledgements_and_duplicate_resume_do_not_extend_the_probe() {
    let mut client = connected_with_resume_probe();
    let old_nonce = resume_probe(&mut client, 10);
    client.handle_input(ConnInput::ResumeProbeAcknowledged {
        nonce: old_nonce,
        now: 110,
    });
    let nonce = resume_probe(&mut client, 100);
    assert_ne!(nonce, old_nonce);
    client.handle_input(ConnInput::ResumeProbeAcknowledged {
        nonce: old_nonce,
        now: 150,
    });
    client.handle_input(ConnInput::VisibilityResumed(200));
    assert!(
        !drain_client(&mut client)
            .iter()
            .any(|effect| matches!(effect, ConnEffect::SendResumeProbe(_)))
    );
    // The first probe's 100 ms round trip sets this one's deadline.
    let deadline = 100 + 300;
    assert_eq!(active_deadline(&client.poll_effect()), deadline);
    client.handle_input(ConnInput::Timeout(deadline));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
    client.handle_input(ConnInput::ResumeProbeAcknowledged {
        nonce,
        now: deadline + 1,
    });
    assert_eq!(client.state(), ConnState::Connecting);
    assert!(!drain_client(&mut client).contains(&ConnEffect::ResumeVerified));
}

#[test]
fn socket_closed_during_foreground_probe_reconnects_without_waiting_for_its_deadline() {
    let mut client = connected_with_resume_probe();
    let _ = resume_probe(&mut client, 10);
    client.handle_input(ConnInput::SocketClosed(11));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
}

#[test]
fn ending_the_terminal_during_a_probe_does_not_reopen_it() {
    let mut client = connected_with_resume_probe();
    let _ = resume_probe(&mut client, 10);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));
    client.handle_input(ConnInput::SocketClosed(11));
    client.handle_input(ConnInput::Timeout(10 + RESUME_PROBE_TIMEOUT_UNMEASURED_MS));
    assert!(!drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
}

#[test]
fn visibility_resume_replaces_a_stalled_connecting_socket() {
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::HandshakeAccepted);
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
    let mut client = ConnCore::new(0, ResumeStrategy::Reopen);
    client.handle_input(ConnInput::Rejected);
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(1));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    assert!(effects.contains(&ConnEffect::ReconcileRendererAfterResume));
}

#[test]
fn visibility_resume_reconciles_renderer_without_replacing_a_nonresumable_connection() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::HandshakeAccepted);
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::VisibilityResumed(2));
    let effects = drain_client(&mut client);

    assert_eq!(client.state(), ConnState::Connected);
    assert_eq!(effects, [ConnEffect::ReconcileRendererAfterResume]);
}

#[test]
fn a_slow_probe_round_trip_extends_the_next_probe_deadline() {
    let mut client = connected_with_resume_probe();
    let nonce = resume_probe(&mut client, 1_000);
    client.handle_input(ConnInput::ResumeProbeAcknowledged { nonce, now: 1_300 });
    let _ = drain_client(&mut client);

    let _ = resume_probe(&mut client, 10_000);

    assert_eq!(active_deadline(&client.poll_effect()), 10_000 + 900);
}

#[test]
fn a_session_out_of_view_waits_to_reconnect_until_it_is_shown() {
    let mut client = connected_with_resume_probe();
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, 5));
    assert_eq!(drain_client(&mut client), []);

    client.handle_input(ConnInput::SocketClosed(10));
    let effects = drain_client(&mut client);
    assert_eq!(effects, [ConnEffect::StateChanged(ConnState::Paused)]);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, 60_000));
    let effects = drain_client(&mut client);
    assert!(effects.contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
}

#[test]
fn a_session_out_of_view_at_start_attaches_once_it_is_shown() {
    let mut client = ConnCore::new(1, ResumeStrategy::Probe);
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, 0));
    client.handle_input(ConnInput::Connect(0));
    assert_eq!(
        drain_client(&mut client),
        [ConnEffect::StateChanged(ConnState::Paused)]
    );
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, 5_000));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
    assert_eq!(
        active_deadline(&client.poll_effect()),
        5_000 + CONNECTION_READY_TIMEOUT_MS
    );
}

#[test]
fn hiding_a_reconnecting_session_stops_its_retries() {
    let mut client = connected_with_resume_probe();
    client.handle_input(ConnInput::SocketClosed(10));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, 11));
    assert_eq!(
        drain_client(&mut client),
        [ConnEffect::StateChanged(ConnState::Paused)]
    );
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
}

#[test]
fn a_released_session_detaches_and_reattaches_fresh_when_shown() {
    let mut client = connected_with_resume_probe();
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Released, 30_000));
    let effects = drain_client(&mut client);
    assert_eq!(
        effects,
        [
            ConnEffect::CloseSocket,
            ConnEffect::StateChanged(ConnState::Paused)
        ]
    );

    client.handle_input(ConnInput::Timeout(u64::MAX));
    assert_eq!(drain_client(&mut client), []);

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, 40_000));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(
        active_deadline(&client.poll_effect()),
        40_000 + CONNECTION_READY_TIMEOUT_MS
    );
}

#[test]
fn releasing_keeps_streams_that_cannot_reconnect() {
    let mut client = connected_with_resume_probe();
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Released, 30_000));

    assert_eq!(drain_client(&mut client), []);
    assert_eq!(client.state(), ConnState::Connected);
}

#[test]
fn foreground_return_reopens_a_paused_session() {
    let mut client = connected_with_resume_probe();
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Released, 20_000));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::VisibilityResumed(60_000));

    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
}

/// Fails one connection attempt after another until the connection spends its attempts, starting
/// at `now`, and returns when the last one failed.
fn spend_attempts(client: &mut ConnCore, mut now: Millis) -> Millis {
    for _ in 0..=RECONNECT_ATTEMPTS.len() {
        client.handle_input(ConnInput::SocketClosed(now));
        let _ = drain_client(client);
        if client.state() == ConnState::Failed(ConnFailure::AttemptsSpent) {
            return now;
        }
        now = active_deadline(&client.poll_effect());
        client.handle_input(ConnInput::Timeout(now));
        let _ = drain_client(client);
    }
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent),
        "the connection kept reconnecting past its attempts"
    );
    now
}

#[test]
fn a_refused_open_waits_for_the_session_without_spending_an_attempt() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);

    let mut now = 0;
    for _ in 0..20 {
        client.handle_input(ConnInput::OpenRefused {
            now,
            retry_at: now + 4_000,
        });
        assert_eq!(drain_client(&mut client), []);
        assert_eq!(client.state(), ConnState::Connecting);
        assert_eq!(
            active_deadline(&client.poll_effect()),
            now + 4_000,
            "the wait has no ready deadline of its own"
        );
        now += 4_000;
        client.handle_input(ConnInput::Timeout(now));
        assert_eq!(drain_client(&mut client), [ConnEffect::OpenSocket]);
    }

    client.handle_input(ConnInput::SocketClosed(now));
    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        }
    );
}

#[test]
fn a_refused_open_waits_at_most_as_long_as_the_session_backs_off() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(10));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::OpenRefused {
        now: 10,
        retry_at: u64::MAX,
    });

    assert_eq!(
        active_deadline(&client.poll_effect()),
        10 + SESSION_OPEN_RETRY_DELAY_MAX_MS
    );
}

#[test]
fn a_refused_open_out_of_view_pauses() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, 8));
    let _ = drain_client(&mut client);

    client.handle_input(ConnInput::OpenRefused {
        now: 8,
        retry_at: 2_000,
    });

    assert_eq!(client.state(), ConnState::Paused);
    let _ = drain_client(&mut client);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive)
    );
}

#[test]
fn the_explicit_policy_governs_a_loss_only_once_the_open_request_was_sent() {
    let explicit = || {
        let mut client = ConnCore::new(0, ResumeStrategy::Probe);
        client.handle_input(ConnInput::Connect(0));
        client.handle_input(ConnInput::AutomaticReconnectChanged(false));
        let _ = drain_client(&mut client);
        client
    };

    let mut unsent = explicit();
    unsent.handle_input(ConnInput::SocketClosed(1));
    assert_eq!(
        unsent.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        }
    );

    let mut sent = explicit();
    sent.handle_input(ConnInput::OpenRequestSent);
    sent.handle_input(ConnInput::SocketClosed(1));
    let effects = drain_client(&mut sent);
    assert_eq!(sent.state(), ConnState::Failed(ConnFailure::Final));
    assert!(!effects.contains(&ConnEffect::OpenSocket));
    for input in [
        ConnInput::DemandChanged(StreamDemand::Retained, 2),
        ConnInput::DemandChanged(StreamDemand::Shown, 3),
        ConnInput::SessionOpened(4),
        ConnInput::VisibilityResumed(5),
    ] {
        sent.handle_input(input);
    }
    assert!(!drain_client(&mut sent).contains(&ConnEffect::OpenSocket));
    assert_eq!(sent.state(), ConnState::Failed(ConnFailure::Final));
}

#[test]
fn a_connection_whose_unsent_opens_spent_its_attempts_reopens_on_a_return() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));
    let _ = drain_client(&mut client);
    let now = spend_attempts(&mut client, 1);
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );

    client.handle_input(ConnInput::VisibilityResumed(now + 1));

    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
}

#[test]
fn a_connection_that_spent_its_attempts_reopens_when_shown_again() {
    let mut client = connected_with_resume_probe();
    let now = spend_attempts(&mut client, 10);
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, now + 1));
    assert!(
        !drain_client(&mut client).contains(&ConnEffect::OpenSocket),
        "a terminal still in view stays failed"
    );

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, now + 2));
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );
    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, now + 3));

    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
    assert_eq!(
        active_deadline(&client.poll_effect()),
        now + 3 + CONNECTION_READY_TIMEOUT_MS
    );
}

#[test]
fn a_session_opening_reopens_a_shown_connection_that_spent_its_attempts() {
    let mut client = connected_with_resume_probe();
    let now = spend_attempts(&mut client, 10);

    client.handle_input(ConnInput::SessionOpened(now + 1));

    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    client.handle_input(ConnInput::SocketClosed(now + 2));
    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        },
        "the reopening starts a fresh cycle"
    );
}

#[test]
fn sessions_opening_cut_reconnect_waits_short_without_extending_the_cycle() {
    let mut client = connected_with_resume_probe();
    let mut now = 10;
    for attempt in RECONNECT_ATTEMPTS {
        client.handle_input(ConnInput::SocketClosed(now));
        let _ = drain_client(&mut client);
        assert_eq!(client.state(), ConnState::Reconnecting { attempt });

        now += 1;
        client.handle_input(ConnInput::SessionOpened(now));

        assert_eq!(drain_client(&mut client), [ConnEffect::OpenSocket]);
        assert_eq!(
            client.state(),
            ConnState::Reconnecting { attempt },
            "the opening spends the attempt it waited for"
        );
        now += 1;
    }

    client.handle_input(ConnInput::SocketClosed(now));
    assert_eq!(
        client.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );
}

#[test]
fn a_session_opening_ends_a_wait_for_the_session() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::OpenRefused {
        now: 0,
        retry_at: 20_000,
    });

    client.handle_input(ConnInput::SessionOpened(500));

    assert_eq!(drain_client(&mut client), [ConnEffect::OpenSocket]);
    client.handle_input(ConnInput::SocketClosed(501));
    assert_eq!(
        client.state(),
        ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        }
    );
}

#[test]
fn a_connection_waiting_for_the_session_pauses_out_of_view_and_opens_at_once_when_shown() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut client);
    client.handle_input(ConnInput::OpenRefused {
        now: 0,
        retry_at: 6_000,
    });

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, 100));
    let _ = drain_client(&mut client);
    assert_eq!(client.state(), ConnState::Paused);
    assert_eq!(
        client.poll_effect(),
        ConnEffect::Deadline(ConnectionDeadline::Inactive),
        "no stream opens while the terminal is out of view"
    );

    client.handle_input(ConnInput::DemandChanged(StreamDemand::Shown, 200));
    assert!(drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);
}

#[test]
fn a_sent_loss_under_the_explicit_policy_stays_failed_even_on_the_last_attempt() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::AutomaticReconnectChanged(false));
    let _ = drain_client(&mut client);
    let mut now = 0;
    for attempt in RECONNECT_ATTEMPTS {
        client.handle_input(ConnInput::SocketClosed(now));
        let _ = drain_client(&mut client);
        assert_eq!(client.state(), ConnState::Reconnecting { attempt });
        now = active_deadline(&client.poll_effect());
        client.handle_input(ConnInput::Timeout(now));
        let _ = drain_client(&mut client);
    }

    client.handle_input(ConnInput::OpenRequestSent);
    client.handle_input(ConnInput::SocketClosed(now + 1));

    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
    for input in [
        ConnInput::DemandChanged(StreamDemand::Retained, now + 2),
        ConnInput::DemandChanged(StreamDemand::Shown, now + 3),
        ConnInput::SessionOpened(now + 4),
        ConnInput::VisibilityResumed(now + 5),
    ] {
        client.handle_input(input);
    }
    assert!(!drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
}

#[test]
fn a_session_opening_leaves_opening_connected_and_hidden_connections_alone() {
    let mut opening = ConnCore::new(0, ResumeStrategy::Probe);
    opening.handle_input(ConnInput::Connect(0));
    let _ = drain_client(&mut opening);
    opening.handle_input(ConnInput::SessionOpened(1));
    assert_eq!(drain_client(&mut opening), []);

    let mut connected = connected_with_resume_probe();
    connected.handle_input(ConnInput::SessionOpened(1));
    assert_eq!(drain_client(&mut connected), []);

    let mut hidden = connected_with_resume_probe();
    let now = spend_attempts(&mut hidden, 10);
    hidden.handle_input(ConnInput::DemandChanged(StreamDemand::Retained, now + 1));
    hidden.handle_input(ConnInput::SessionOpened(now + 2));
    assert_eq!(drain_client(&mut hidden), []);
    assert_eq!(
        hidden.state(),
        ConnState::Failed(ConnFailure::AttemptsSpent)
    );
}

#[test]
fn a_rejected_connection_stays_failed_when_shown_again_or_a_session_opens() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    client.handle_input(ConnInput::Connect(0));
    client.handle_input(ConnInput::Rejected);
    client.handle_input(ConnInput::SocketClosed(1));
    let _ = drain_client(&mut client);

    for input in [
        ConnInput::DemandChanged(StreamDemand::Retained, 2),
        ConnInput::DemandChanged(StreamDemand::Shown, 3),
        ConnInput::SessionOpened(4),
    ] {
        client.handle_input(input);
    }

    assert!(!drain_client(&mut client).contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
}

/// Routes input as the browser's terminal driver does: onto the current stream, or held while the
/// stream cannot take it and released once it attaches or answers its probe.
struct Typing {
    client: ConnCore,
    held: HeldInput,
    probe: Option<u64>,
    /// What each stream the client opened received, in order.
    streams: Vec<Vec<u8>>,
}

impl Typing {
    fn new() -> Self {
        Self {
            client: ConnCore::new(0, ResumeStrategy::Probe),
            held: HeldInput::default(),
            probe: None,
            streams: Vec::new(),
        }
    }

    fn input(&mut self, input: ConnInput, now: Millis) {
        self.client.handle_input(input);
        loop {
            match self.client.poll_effect() {
                ConnEffect::OpenSocket => self.streams.push(Vec::new()),
                ConnEffect::SendResumeProbe(nonce) => self.probe = Some(nonce),
                ConnEffect::ResumeVerified => self.release(now),
                ConnEffect::StateChanged(ConnState::Failed(_)) => self.held.discard(),
                ConnEffect::Deadline(_) => return,
                _ => {}
            }
        }
    }

    fn handshake(&mut self, now: Millis) {
        self.input(ConnInput::HandshakeAccepted, now);
        self.release(now);
    }

    fn type_keys(&mut self, keys: &str, now: Millis) {
        let route = self.client.input_route();
        assert_ne!(
            route,
            InputRoute::Discard,
            "{keys} was typed with no stream to take it"
        );
        if route == InputRoute::Send {
            self.streams
                .last_mut()
                .unwrap()
                .extend_from_slice(keys.as_bytes());
        } else {
            assert_eq!(self.held.hold(keys.as_bytes(), now), HoldOutcome::Held);
        }
    }

    fn release(&mut self, now: Millis) {
        if let HeldInputRelease::Send(bytes) = self.held.release(now) {
            self.streams.last_mut().unwrap().extend(bytes);
        }
    }

    fn deadline(&mut self) -> Millis {
        active_deadline(&self.client.poll_effect())
    }
}

#[test]
fn keys_typed_across_a_reconnect_and_two_returns_reach_exactly_one_stream_once_in_order() {
    let mut typing = Typing::new();
    typing.input(ConnInput::Connect(0), 0);
    typing.type_keys("a", 1);
    typing.handshake(2);
    typing.type_keys("b", 3);

    typing.input(ConnInput::SocketClosed(10), 10);
    typing.type_keys("c", 11);
    let retry_at = typing.deadline();
    typing.input(ConnInput::Timeout(retry_at), retry_at);
    typing.type_keys("d", retry_at + 1);
    typing.handshake(retry_at + 2);

    let resumed_at = retry_at + 60_000;
    typing.input(ConnInput::VisibilityResumed(resumed_at), resumed_at);
    typing.type_keys("e", resumed_at + 1);
    let nonce = typing.probe.take().unwrap();
    typing.input(
        ConnInput::ResumeProbeAcknowledged {
            nonce,
            now: resumed_at + 2,
        },
        resumed_at + 2,
    );
    typing.type_keys("f", resumed_at + 3);

    let returned_at = resumed_at + 60_000;
    typing.input(ConnInput::VisibilityResumed(returned_at), returned_at);
    typing.type_keys("g", returned_at + 1);
    let unanswered_at = typing.deadline();
    typing.input(ConnInput::Timeout(unanswered_at), unanswered_at);
    typing.type_keys("h", unanswered_at + 1);
    typing.handshake(unanswered_at + 2);
    typing.type_keys("i", unanswered_at + 3);

    assert_eq!(
        typing.streams,
        [b"ab".to_vec(), b"cdef".to_vec(), b"ghi".to_vec()]
    );
}

#[test]
fn input_with_no_stream_to_take_it_is_discarded() {
    let mut client = ConnCore::new(0, ResumeStrategy::Probe);
    assert_eq!(client.input_route(), InputRoute::Discard);
    client.handle_input(ConnInput::Rejected);
    assert_eq!(client.state(), ConnState::Failed(ConnFailure::Final));
    assert_eq!(client.input_route(), InputRoute::Discard);

    let mut hidden = ConnCore::new(0, ResumeStrategy::Probe);
    hidden.handle_input(ConnInput::DemandChanged(StreamDemand::Released, 0));
    hidden.handle_input(ConnInput::Connect(0));
    assert_eq!(hidden.state(), ConnState::Paused);
    assert_eq!(hidden.input_route(), InputRoute::Discard);
}
