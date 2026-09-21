use std::collections::VecDeque;

use mimux_wire::terminal::{HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS};

use crate::{
    Millis,
    limits::{
        BACKOFF_BASE_MS, BACKOFF_MAX_MS, CONNECTION_READY_TIMEOUT_MS, RESUME_PROBE_TIMEOUT_MS,
        ReconnectAttempt,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    New,
    Connecting,
    Connected,
    Degraded,
    Reconnecting { attempt: ReconnectAttempt },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnInput {
    Connect(Millis),
    Retry(Millis),
    SocketOpen(Millis),
    HandshakeAccepted(Millis),
    SocketClosed(Millis),
    FrameReceived(Millis),
    ResumeProbeSupported(bool),
    ResumeProbeAcknowledged { now: Millis, nonce: u64 },
    AutomaticReconnectChanged(bool),
    Rejected,
    VisibilityResumed(Millis),
    Timeout(Millis),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionDeadline {
    At(Millis),
    Inactive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnEffect {
    OpenSocket,
    CloseSocket,
    SendHeartbeat,
    SendResumeProbe(u64),
    ResumeVerified,
    ReconcileRendererAfterResume,
    Deadline(ConnectionDeadline),
    StateChanged(ConnState),
}

pub struct ConnCore {
    state: ConnState,
    last_seen: Millis,
    last_heartbeat: Millis,
    jitter_seed: u64,
    reconnect_at: Option<Millis>,
    connection_ready_deadline: Option<Millis>,
    automatic_reconnect: bool,
    resume_probe_supported: bool,
    resume_probe_sequence: u64,
    resume_probe: Option<ResumeProbe>,
    pending: VecDeque<ConnEffect>,
}

struct ResumeProbe {
    nonce: u64,
    deadline: Millis,
}

impl ConnCore {
    #[must_use]
    pub fn new(now: Millis, jitter_seed: u64) -> Self {
        Self {
            state: ConnState::New,
            last_seen: now,
            last_heartbeat: now,
            jitter_seed,
            reconnect_at: None,
            connection_ready_deadline: None,
            automatic_reconnect: true,
            resume_probe_supported: false,
            resume_probe_sequence: 0,
            resume_probe: None,
            pending: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.state
    }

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
                self.request_socket_open(now);
            }
            ConnInput::VisibilityResumed(now) => self.resume_visibility(now),
            ConnInput::Retry(now) => {
                self.reconnect_at = None;
                self.automatic_reconnect = true;
                self.transition(ConnState::Connecting);
                self.last_seen = now;
                self.request_socket_open(now);
            }
            ConnInput::SocketOpen(_) => {}
            ConnInput::HandshakeAccepted(now) => {
                self.last_seen = now;
                self.last_heartbeat = now;
                // Clear an earlier reconnect before it can replace this healthy socket.
                self.reconnect_at = None;
                self.connection_ready_deadline = None;
                self.transition(ConnState::Connected);
            }
            ConnInput::SocketClosed(now) => {
                self.connection_ready_deadline = None;
                if self.resume_probe.take().is_some() {
                    self.reopen_after_resume(now);
                } else {
                    self.schedule_reconnect(now);
                }
            }
            ConnInput::FrameReceived(now) => self.record_frame(now),
            ConnInput::ResumeProbeSupported(supported) => self.resume_probe_supported = supported,
            ConnInput::ResumeProbeAcknowledged { now, nonce } => {
                if self
                    .resume_probe
                    .as_ref()
                    .is_some_and(|probe| probe.nonce == nonce)
                {
                    self.resume_probe = None;
                    self.last_heartbeat = now;
                    self.record_frame(now);
                    self.pending.push_back(ConnEffect::ResumeVerified);
                }
            }
            ConnInput::AutomaticReconnectChanged(enabled) => {
                self.automatic_reconnect = enabled;
                if !enabled {
                    self.resume_probe = None;
                }
            }
            ConnInput::Rejected => {
                self.automatic_reconnect = false;
                self.fail_connection();
            }
            ConnInput::Timeout(now) => self.on_tick(now),
        }
    }

    pub fn poll_effect(&mut self) -> ConnEffect {
        if let Some(e) = self.pending.pop_front() {
            return e;
        }
        ConnEffect::Deadline(self.next_deadline())
    }

    fn resume_visibility(&mut self, now: Millis) {
        self.pending
            .push_back(ConnEffect::ReconcileRendererAfterResume);
        if !self.automatic_reconnect || matches!(self.state, ConnState::New | ConnState::Failed) {
            return;
        }
        if self.resume_probe_supported
            && matches!(self.state, ConnState::Connected | ConnState::Degraded)
        {
            if self.resume_probe.is_none() {
                self.resume_probe_sequence = self.resume_probe_sequence.wrapping_add(1);
                self.resume_probe = Some(ResumeProbe {
                    nonce: self.resume_probe_sequence,
                    deadline: now.saturating_add(RESUME_PROBE_TIMEOUT_MS),
                });
                self.pending
                    .push_back(ConnEffect::SendResumeProbe(self.resume_probe_sequence));
            }
            return;
        }
        self.reopen_after_resume(now);
    }

    fn reopen_after_resume(&mut self, now: Millis) {
        self.reconnect_at = None;
        self.transition(ConnState::Connecting);
        self.last_seen = now;
        self.request_socket_open(now);
    }

    fn record_frame(&mut self, now: Millis) {
        self.last_seen = now;
        if self.state == ConnState::Degraded {
            self.transition(ConnState::Connected);
        }
    }

    fn on_tick(&mut self, now: Millis) {
        if let Some(probe) = &self.resume_probe {
            if now >= probe.deadline {
                self.reopen_after_resume(now);
            }
            return;
        }
        if let Some(at) = self.reconnect_at
            && now >= at
        {
            self.reconnect_at = None;
            self.request_socket_open(now);
            return;
        }
        if let Some(deadline) = self.connection_ready_deadline
            && now >= deadline
        {
            self.connection_ready_deadline = None;
            self.pending.push_back(ConnEffect::CloseSocket);
            self.schedule_reconnect(now);
            return;
        }
        if !matches!(self.state, ConnState::Connected | ConnState::Degraded) {
            return;
        }
        if now.saturating_sub(self.last_seen) > LIVENESS_TIMEOUT_MS {
            self.schedule_reconnect(now);
            return;
        }
        if now.saturating_sub(self.last_seen) > HEARTBEAT_PERIOD_MS {
            self.transition(ConnState::Degraded);
            self.send_heartbeat_if_due(now);
            return;
        }
        self.send_heartbeat_if_due(now);
    }

    fn send_heartbeat_if_due(&mut self, now: Millis) {
        if now.saturating_sub(self.last_heartbeat) >= HEARTBEAT_PERIOD_MS {
            self.last_heartbeat = now;
            self.pending.push_back(ConnEffect::SendHeartbeat);
        }
    }

    fn schedule_reconnect(&mut self, now: Millis) {
        if !self.automatic_reconnect {
            self.fail_connection();
            return;
        }
        let Some(attempt) = next_reconnect_attempt(self.state) else {
            self.fail_connection();
            return;
        };
        let delay = Self::backoff_ms(
            attempt.backoff_index(),
            self.jitter_seed
                .wrapping_add(u64::from(attempt.backoff_index())),
        );
        self.reconnect_at = Some(now.saturating_add(delay));
        self.transition(ConnState::Reconnecting { attempt });
    }

    fn request_socket_open(&mut self, now: Millis) {
        self.resume_probe = None;
        self.resume_probe_supported = false;
        self.connection_ready_deadline = Some(now.saturating_add(CONNECTION_READY_TIMEOUT_MS));
        self.pending.push_back(ConnEffect::OpenSocket);
    }

    fn fail_connection(&mut self) {
        self.resume_probe = None;
        self.reconnect_at = None;
        self.connection_ready_deadline = None;
        self.transition(ConnState::Failed);
    }

    fn transition(&mut self, s: ConnState) {
        if self.state != s {
            self.state = s;
            self.pending.push_back(ConnEffect::StateChanged(s));
        }
    }

    fn next_deadline(&self) -> ConnectionDeadline {
        if let Some(probe) = &self.resume_probe {
            return ConnectionDeadline::At(probe.deadline);
        }
        let connection_health_deadline =
            matches!(self.state, ConnState::Connected | ConnState::Degraded).then(|| {
                self.last_heartbeat
                    .saturating_add(HEARTBEAT_PERIOD_MS)
                    .min(self.last_seen.saturating_add(LIVENESS_TIMEOUT_MS))
            });

        [
            connection_health_deadline,
            self.reconnect_at,
            self.connection_ready_deadline,
        ]
        .into_iter()
        .flatten()
        .min()
        .map_or(ConnectionDeadline::Inactive, ConnectionDeadline::At)
    }
}

fn next_reconnect_attempt(state: ConnState) -> Option<ReconnectAttempt> {
    match state {
        ConnState::Reconnecting { attempt } => attempt.next(),
        ConnState::New
        | ConnState::Connecting
        | ConnState::Connected
        | ConnState::Degraded
        | ConnState::Failed => Some(ReconnectAttempt::First),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(c: &mut ConnCore) -> Vec<ConnEffect> {
        let mut out = Vec::new();
        loop {
            match c.poll_effect() {
                ConnEffect::Deadline(_) => return out,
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
    fn socket_open_waits_for_the_server_hello() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(10));
        let fx = drain(&mut c);

        assert!(fx.is_empty());
        assert_eq!(c.state(), ConnState::Connecting);

        c.handle_input(ConnInput::HandshakeAccepted(11));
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
        c.handle_input(ConnInput::HandshakeAccepted(0));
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
            attempt: ReconnectAttempt::First,
        };
        assert_eq!(c.state(), reconnecting);
        assert!(
            fx.iter()
                .any(|effect| effect == &ConnEffect::StateChanged(reconnecting))
        );

        let delay = ConnCore::backoff_ms(0, 1);
        c.handle_input(ConnInput::Timeout(fail_at + delay));
        let fx = drain(&mut c);
        assert!(fx.contains(&ConnEffect::OpenSocket));
        assert_eq!(c.state(), reconnecting);
    }

    #[test]
    fn backoff_grows_and_jitter_is_proportional() {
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
        c.handle_input(ConnInput::HandshakeAccepted(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::FrameReceived(LIVENESS_TIMEOUT_MS - 1));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::Timeout(LIVENESS_TIMEOUT_MS + 1));
        let _ = drain(&mut c);
        assert_ne!(c.state(), ConnState::Failed);
    }

    #[test]
    fn socket_open_before_scheduled_reconnect_clears_it() {
        let mut c = ConnCore::new(0, 1);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketOpen(0));
        c.handle_input(ConnInput::HandshakeAccepted(0));
        let _ = drain(&mut c);

        c.handle_input(ConnInput::SocketClosed(100));
        let _ = drain(&mut c);
        assert!(matches!(
            c.state(),
            ConnState::Reconnecting {
                attempt: ReconnectAttempt::First
            }
        ));

        let delay = ConnCore::backoff_ms(0, 1);
        let old_reconnect_at = 100 + delay;

        c.handle_input(ConnInput::SocketOpen(150));
        c.handle_input(ConnInput::HandshakeAccepted(151));
        let _ = drain(&mut c);
        assert_eq!(c.state(), ConnState::Connected);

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
        c.handle_input(ConnInput::HandshakeAccepted(0));
        let _ = drain(&mut c);
        c.handle_input(ConnInput::SocketClosed(100));
        let fx = drain(&mut c);
        let reconnecting = ConnState::Reconnecting {
            attempt: ReconnectAttempt::First,
        };
        assert_eq!(c.state(), reconnecting);
        assert!(
            fx.iter()
                .any(|effect| effect == &ConnEffect::StateChanged(reconnecting))
        );
    }
}
