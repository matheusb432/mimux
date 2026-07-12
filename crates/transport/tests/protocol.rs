//! Both-ends protocol scenarios: `BridgeCore` (server) and `ConnCore` (client)
//! driven against a shared hand-advanced `u64` clock, in memory, with no
//! sockets/tasks. This is the headline testability win of the sans-I/O split —
//! the full suspend/resume and reconnect-storm behavior is host-testable
//! without a browser or a real WebSocket.

use transport::{
    client::{ConnCore, ConnEffect, ConnInput, ConnState},
    limits::{BACKOFF_MAX_MS, LIVENESS_TIMEOUT_MS},
    server::{BridgeCore, BridgeInput, BridgeOutput, BridgeStopReason, PeerFrame},
};

fn drain_client(c: &mut ConnCore) -> Vec<ConnEffect> {
    let mut out = Vec::new();
    loop {
        match c.poll_effect() {
            ConnEffect::Timeout(_) => return out,
            e => out.push(e),
        }
    }
}

fn drain_server(s: &mut BridgeCore) -> Vec<BridgeOutput> {
    let mut out = Vec::new();
    loop {
        match s.poll_output() {
            BridgeOutput::Timeout(_) => return out,
            o => out.push(o),
        }
    }
}

#[test]
fn suspend_then_resume_reconnects_and_replays() {
    let mut server = BridgeCore::new(0);
    let mut client = ConnCore::new(0, 7);

    // 1. Client connects; server exists from the start of the (simulated) accept.
    client.handle_input(ConnInput::Connect(0));
    let fx = drain_client(&mut client);
    assert!(fx.contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);

    // 2. Client's socket opens -> resumes from seq 0 (nothing observed yet).
    client.handle_input(ConnInput::SocketOpen(0));
    let fx = drain_client(&mut client);
    assert!(fx.contains(&ConnEffect::SendResume { after: 0 }));
    assert_eq!(client.state(), ConnState::Connected);

    // The server observes that resume frame (refreshes its liveness clock).
    server.handle_input(BridgeInput::FromPeer(0, PeerFrame::Resume { after: 0 }));
    let _ = drain_server(&mut server);

    // The server streams a PTY frame to the peer; the client observes it and
    // the sequence number carried alongside it (wire-level seq tracking is
    // above this crate — the driver is the one that calls SeqObserved).
    server.handle_input(BridgeInput::FromPty(100, b"hello".to_vec()));
    let out = drain_server(&mut server);
    assert!(out.contains(&BridgeOutput::ToPeerBinary(b"hello".to_vec())));
    client.handle_input(ConnInput::FrameReceived(100));
    client.handle_input(ConnInput::SeqObserved(7));
    let _ = drain_client(&mut client);

    // 3. Suspend: advance the clock past LIVENESS_TIMEOUT with no more traffic
    // on either side (e.g. the phone's screen locked and both sockets went
    // dark, mirroring a real suspend/resume). Server's last_seen is still 0
    // (FromPty never touches it); client's last_seen is 100.
    let dead_at = LIVENESS_TIMEOUT_MS + 101;

    server.handle_input(BridgeInput::Timeout(dead_at));
    let server_out = drain_server(&mut server);
    assert!(server_out.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));

    client.handle_input(ConnInput::Timeout(dead_at));
    let client_fx = drain_client(&mut client);
    assert_eq!(client.state(), ConnState::Failed);
    assert!(
        client_fx
            .iter()
            .any(|e| matches!(e, ConnEffect::StateChanged(ConnState::Failed)))
    );

    // 4. Resume: advance to the scheduled reconnect deadline. The client
    // re-emits OpenSocket on its own (it doesn't wait for a driver-level
    // SocketClosed — the liveness timeout alone drives the reconnect).
    let delay = ConnCore::backoff_ms(0, 7); // attempt 0, jitter_seed unchanged (7 + 0)
    let reconnect_at = dead_at + delay;
    client.handle_input(ConnInput::Timeout(reconnect_at));
    let fx = drain_client(&mut client);
    assert!(fx.contains(&ConnEffect::OpenSocket));
    assert_eq!(client.state(), ConnState::Connecting);

    // 5. The new socket opens; the resume cursor survived the reconnect —
    // it replays from the last *observed* seq (7), not from 0.
    client.handle_input(ConnInput::SocketOpen(reconnect_at));
    let fx = drain_client(&mut client);
    assert!(fx.contains(&ConnEffect::SendResume { after: 7 }));
    assert_eq!(client.state(), ConnState::Connected);
}

#[test]
fn reconnect_storm_backoff_is_monotonic_nondecreasing() {
    // jitter_seed = 0 is a deliberate, non-cherry-picked choice: schedule_reconnect
    // combines it with the attempt counter as `jitter_seed + attempt`, so at seed 0
    // the jitter term equals the attempt index exactly (0, 1, 2, ...) — strictly
    // increasing, and far below every modulus (the smallest is 126, at the first
    // attempt's 500ms base). That makes the *jitter* term alone monotonic on top of
    // the *base* term, which is monotonic by construction (doubles, then clamps at
    // BACKOFF_MAX_MS). Jitter is proportional noise in general, so a pairwise
    // non-decreasing guarantee does not hold for arbitrary seeds (two attempts at
    // the same capped base can jitter in either order) — but it is guaranteed for
    // this one, which is what this test exercises: the client backing off
    // deterministically after repeated failures.
    //
    // Runs well past the backoff cap (14 attempts) specifically to guard against a
    // deadline-stall regression: the reported wake deadline (`poll_effect`'s drained
    // `Timeout` == `next_deadline`) must equal the real scheduled `reconnect_at` and
    // keep advancing with the clock — never freeze in the past — so a driver honoring
    // it keeps reconnecting instead of spinning in a zero-delay busy loop.
    let mut client = ConnCore::new(0, 0);
    let mut now: u64 = 0;
    let mut prev_delay = 0u64;
    let mut prev_reconnect_at = 0u64;
    let mut delays = Vec::new();

    for attempt in 0..14 {
        // A connect attempt that fails immediately, with no SocketOpen ever
        // observed in between — a reconnect storm.
        client.handle_input(ConnInput::SocketClosed(now));
        // Drain all effects until we get to the Timeout, which tells us the next
        // reconnect deadline.
        let reconnect_at = loop {
            match client.poll_effect() {
                ConnEffect::Timeout(at) => break at,
                ConnEffect::StateChanged(ConnState::Connecting) => {
                    // Expected: SocketClosed transitions to Connecting
                }
                e => {
                    panic!("SocketClosed produced unexpected effect: {e:?}");
                }
            }
        };

        // The reported deadline is strictly in the future and strictly ahead of
        // the previous attempt's: it tracks the clock forward, never sticks.
        assert!(
            reconnect_at > now,
            "attempt {attempt}: deadline must be in the future, got {reconnect_at} at now={now}"
        );
        assert!(
            reconnect_at > prev_reconnect_at,
            "attempt {attempt}: deadline must advance across attempts, {reconnect_at} !> {prev_reconnect_at}"
        );
        prev_reconnect_at = reconnect_at;

        let delay = reconnect_at - now;
        delays.push(delay);
        assert!(
            delay >= prev_delay,
            "backoff must not shrink attempt-over-attempt: {delays:?}"
        );
        assert!(
            delay <= BACKOFF_MAX_MS + BACKOFF_MAX_MS / 4,
            "backoff must stay capped (+ jitter): {delays:?}"
        );
        prev_delay = delay;

        // Advancing the clock to exactly the reported deadline fires the reconnect
        // (OpenSocket re-emitted). Under the old stall bug the reported deadline lags
        // the real `reconnect_at` once backoff exceeds 20s, so this tick would find
        // nothing due and the loop would spin without ever reaching OpenSocket.
        client.handle_input(ConnInput::Timeout(reconnect_at));
        let fx = drain_client(&mut client);
        assert!(
            fx.contains(&ConnEffect::OpenSocket),
            "attempt {attempt}: reaching the reported deadline must fire the reconnect"
        );
        now = reconnect_at;
    }

    assert!(
        delays.iter().filter(|&&d| d >= BACKOFF_MAX_MS).count() >= 8,
        "past the cap, every further attempt stays at BACKOFF_MAX_MS (+jitter): {delays:?}"
    );
}
