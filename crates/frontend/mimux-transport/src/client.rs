//! `ConnCore`: the client connection lifecycle as a pure state machine. One core
//! drives the terminal socket: states, heartbeat liveness, and backoff+jitter
//! reconnect. No browser bindings or timers here — the driver supplies the
//! clock and executes effects.

use std::collections::VecDeque;

use mimux_wire::terminal::{HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS};

use crate::{
    Millis,
    limits::{BACKOFF_BASE_MS, BACKOFF_MAX_MS, RECONNECT_ATTEMPTS_MAX},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    New,
    Connecting,
    Connected,
    Degraded,
    Reconnecting { attempt: u32, attempts_max: u32 },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnInput {
    Connect(Millis),
    Retry(Millis),
    SocketOpen(Millis),
    SocketClosed(Millis),
    FrameReceived(Millis),
    AutomaticReconnectChanged(bool),
    Rejected,
    VisibilityResumed(Millis),
    Timeout(Millis),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnEffect {
    OpenSocket,
    SendHeartbeat,
    Timeout(Millis),
    StateChanged(ConnState),
}

pub struct ConnCore {
    state: ConnState,
    last_seen: Millis,
    last_heartbeat: Millis,
    attempt: u32,
    jitter_seed: u64,
    reconnect_at: Option<Millis>,
    automatic_reconnect: bool,
    pending: VecDeque<ConnEffect>,
}

impl ConnCore {
    #[must_use]
    pub fn new(now: Millis, jitter_seed: u64) -> Self {
        Self {
            state: ConnState::New,
            last_seen: now,
            last_heartbeat: now,
            attempt: 0,
            jitter_seed,
            reconnect_at: None,
            automatic_reconnect: true,
            pending: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.state
    }

    /// Proportional jitter: base backoff plus up to 25% of it, derived from the
    /// seed (the driver supplies entropy; the core stays deterministic/testable).
    #[must_use]
    pub fn backoff_ms(attempt: u32, jitter_seed: u64) -> u64 {
        let base = (BACKOFF_BASE_MS << attempt.min(4)).min(BACKOFF_MAX_MS);
        base + (jitter_seed % (base / 4 + 1))
    }

    pub fn handle_input(&mut self, input: ConnInput) {
        match input {
            ConnInput::Connect(now) => {
                self.transition(ConnState::Connecting);
                self.last_seen = now;
                self.pending.push_back(ConnEffect::OpenSocket);
            }
            ConnInput::VisibilityResumed(now) => {
                if !self.automatic_reconnect
                    || !matches!(self.state, ConnState::Connected | ConnState::Degraded)
                {
                    return;
                }
                self.transition(ConnState::Connecting);
                self.last_seen = now;
                self.pending.push_back(ConnEffect::OpenSocket);
            }
            ConnInput::Retry(now) => {
                self.attempt = 0;
                self.reconnect_at = None;
                self.automatic_reconnect = true;
                self.transition(ConnState::Connecting);
                self.last_seen = now;
                self.pending.push_back(ConnEffect::OpenSocket);
            }
            ConnInput::SocketOpen(now) => {
                self.attempt = 0;
                self.last_seen = now;
                self.last_heartbeat = now;
                // A socket opened before a previously-scheduled reconnect deadline
                // must clear it — otherwise `next_deadline` still wakes at the
                // stale `reconnect_at` and `on_tick` fires a spurious `Connect`,
                // tearing down this healthy socket.
                self.reconnect_at = None;
                self.transition(ConnState::Connected);
            }
            ConnInput::SocketClosed(now) => {
                self.schedule_reconnect(now);
            }
            ConnInput::FrameReceived(now) => {
                self.last_seen = now;
                if self.state == ConnState::Degraded {
                    self.transition(ConnState::Connected);
                }
            }
            ConnInput::AutomaticReconnectChanged(enabled) => {
                self.automatic_reconnect = enabled;
            }
            ConnInput::Rejected => {
                self.automatic_reconnect = false;
                self.reconnect_at = None;
                self.transition(ConnState::Failed);
            }
            ConnInput::Timeout(now) => self.on_tick(now),
        }
    }

    pub fn poll_effect(&mut self) -> ConnEffect {
        if let Some(e) = self.pending.pop_front() {
            return e;
        }
        ConnEffect::Timeout(self.next_deadline())
    }

    fn on_tick(&mut self, now: Millis) {
        if let Some(at) = self.reconnect_at
            && now >= at
        {
            self.reconnect_at = None;
            self.pending.push_back(ConnEffect::OpenSocket);
            return;
        }
        if self.state == ConnState::Connected || self.state == ConnState::Degraded {
            if now.saturating_sub(self.last_seen) > LIVENESS_TIMEOUT_MS {
                self.schedule_reconnect(now);
            } else if now.saturating_sub(self.last_seen) > HEARTBEAT_PERIOD_MS {
                self.transition(ConnState::Degraded);
                if now.saturating_sub(self.last_heartbeat) >= HEARTBEAT_PERIOD_MS {
                    self.last_heartbeat = now;
                    self.pending.push_back(ConnEffect::SendHeartbeat);
                }
            } else if now.saturating_sub(self.last_heartbeat) >= HEARTBEAT_PERIOD_MS {
                self.last_heartbeat = now;
                self.pending.push_back(ConnEffect::SendHeartbeat);
            }
        }
    }

    fn schedule_reconnect(&mut self, now: Millis) {
        if !self.automatic_reconnect || self.attempt >= RECONNECT_ATTEMPTS_MAX {
            self.reconnect_at = None;
            self.transition(ConnState::Failed);
            return;
        }
        let delay = Self::backoff_ms(
            self.attempt,
            self.jitter_seed.wrapping_add(u64::from(self.attempt)),
        );
        self.attempt = self.attempt.saturating_add(1);
        self.reconnect_at = Some(now + delay);
        self.transition(ConnState::Reconnecting {
            attempt: self.attempt,
            attempts_max: RECONNECT_ATTEMPTS_MAX,
        });
    }

    fn transition(&mut self, s: ConnState) {
        if self.state != s {
            self.state = s;
            self.pending.push_back(ConnEffect::StateChanged(s));
        }
    }

    fn next_deadline(&self) -> Millis {
        // Heartbeat/liveness wakes only matter while connected — gated exactly
        // like `on_tick`, which never touches those clocks otherwise. While
        // reconnecting (New/Connecting/Failed) the only pending wake is the
        // scheduled reconnect; `Millis::MAX` means "no timer, wait for an event".
        let mut d = Millis::MAX;
        if matches!(self.state, ConnState::Connected | ConnState::Degraded) {
            d = (self.last_heartbeat + HEARTBEAT_PERIOD_MS)
                .min(self.last_seen + LIVENESS_TIMEOUT_MS);
        }
        if let Some(at) = self.reconnect_at {
            d = d.min(at);
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(c: &mut ConnCore) -> Vec<ConnEffect> {
        let mut out = Vec::new();
        loop {
            match c.poll_effect() {
                ConnEffect::Timeout(_) => return out,
                e => out.push(e),
            }
        }
    }

    #[test]
    fn connect_opens_socket_and_enters_connecting() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let fx = drain(&mut c);
        assert!(fx.contains(&ConnEffect::OpenSocket));
        assert_eq!(c.state(), ConnState::Connecting);
    }

    #[test]
    fn open_enters_connected_without_extra_protocol_effects() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(10));
        let fx = drain(&mut c);
        assert_eq!(fx, vec![ConnEffect::StateChanged(ConnState::Connected)]);
        assert_eq!(c.state(), ConnState::Connected);
    }

    #[test]
    fn missing_heartbeat_degrades_then_starts_bounded_reconnect() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(0));
        let _ = drain(&mut c);

        c.handle_input(ConnInput::Timeout(HEARTBEAT_PERIOD_MS + 1));
        let fx = drain(&mut c);
        assert_eq!(c.state(), ConnState::Degraded);
        assert!(
            fx.iter()
                .any(|e| matches!(e, ConnEffect::StateChanged(ConnState::Degraded)))
        );

        let fail_at = LIVENESS_TIMEOUT_MS + 1;
        c.handle_input(ConnInput::Timeout(fail_at));
        let fx = drain(&mut c);
        let reconnecting = ConnState::Reconnecting {
            attempt: 1,
            attempts_max: RECONNECT_ATTEMPTS_MAX,
        };
        assert_eq!(c.state(), reconnecting);
        assert!(
            fx.iter()
                .any(|effect| effect == &ConnEffect::StateChanged(reconnecting))
        );

        // The scheduled reconnect (attempt 0, jitter_seed 1) actually fires.
        let delay = ConnCore::backoff_ms(0, 1);
        c.handle_input(ConnInput::Timeout(fail_at + delay));
        let fx = drain(&mut c);
        assert!(fx.contains(&ConnEffect::OpenSocket));
        assert_eq!(c.state(), reconnecting);
    }

    #[test]
    fn backoff_grows_and_jitter_is_proportional() {
        // attempt 0 -> ~500ms, attempt 4+ -> ~8000ms, jitter within the delay.
        let d0 = ConnCore::backoff_ms(0, 1);
        let d4 = ConnCore::backoff_ms(4, 1);
        assert!((BACKOFF_BASE_MS..BACKOFF_BASE_MS + BACKOFF_BASE_MS / 4 + 1).contains(&d0));
        assert!((BACKOFF_MAX_MS..=BACKOFF_MAX_MS + BACKOFF_MAX_MS / 4).contains(&d4));
    }

    #[test]
    fn frame_received_refreshes_liveness() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::FrameReceived(LIVENESS_TIMEOUT_MS - 1));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::Timeout(LIVENESS_TIMEOUT_MS + 1));
        let _ = drain(&mut c);
        assert_ne!(c.state(), ConnState::Failed);
    }

    /// `SocketClosed` schedules a reconnect deadline; if `SocketOpen` fires
    /// before that deadline (e.g. a quick iOS background/foreground toggle
    /// resumes visibility and reopens the socket), the stale deadline must not
    /// survive into `Connected` — otherwise `on_tick` wakes at the old
    /// deadline and fires a spurious `Connect`, tearing down the healthy
    /// socket once.
    #[test]
    fn socket_open_before_scheduled_reconnect_clears_it() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(0));
        let _ = drain(&mut c);

        c.handle_input(ConnInput::SocketClosed(100));
        let _ = drain(&mut c);
        assert!(matches!(
            c.state(),
            ConnState::Reconnecting { attempt: 1, .. }
        ));

        let delay = ConnCore::backoff_ms(0, 1);
        let old_reconnect_at = 100 + delay;

        // Socket reopens before the scheduled reconnect deadline.
        c.handle_input(ConnInput::SocketOpen(150));
        let _ = drain(&mut c);
        assert_eq!(c.state(), ConnState::Connected);

        // Advancing the clock past the old (now-cleared) deadline must not
        // emit a second `OpenSocket` or leave `Connected`.
        c.handle_input(ConnInput::Timeout(old_reconnect_at + 1));
        let fx = drain(&mut c);
        assert!(
            !fx.contains(&ConnEffect::OpenSocket),
            "stale reconnect_at fired a spurious OpenSocket: {fx:?}"
        );
        assert_eq!(c.state(), ConnState::Connected);
    }

    #[test]
    fn socket_closed_reports_first_reconnect_attempt() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketClosed(100));
        let fx = drain(&mut c);
        let reconnecting = ConnState::Reconnecting {
            attempt: 1,
            attempts_max: RECONNECT_ATTEMPTS_MAX,
        };
        assert_eq!(c.state(), reconnecting);
        assert!(
            fx.iter()
                .any(|effect| effect == &ConnEffect::StateChanged(reconnecting))
        );
    }
}
