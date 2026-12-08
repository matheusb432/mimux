use std::collections::VecDeque;

use crate::{
    Millis,
    limits::{
        BACKOFF_BASE_MS, BACKOFF_MAX_MS, CONNECTION_READY_TIMEOUT_MS,
        FOREGROUND_RECOVERY_TIMEOUT_MS, ReconnectAttempt, SESSION_OPEN_RETRY_DELAY_MAX_MS,
    },
    pause::StreamDemand,
    round_trip::RoundTripEstimate,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    New,
    Connecting,
    Connected,
    Reconnecting {
        attempt: ReconnectAttempt,
    },
    /// Detached, or not yet attached, while out of view; showing the session opens a fresh stream.
    Paused,
    /// Stopped connecting, for the reason it carries.
    Failed(ConnFailure),
}

/// Why a connection failed, which decides whether it opens again without the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnFailure {
    /// Every attempt of a reconnect cycle failed: showing the stream, a page return, or a new
    /// shared session starts another cycle.
    AttemptsSpent,
    /// The server refused or ended the stream, or lost it under a reconnect policy that leaves
    /// reopening to the user.
    Final,
}

/// How a connection recovers when the page returns to the foreground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeStrategy {
    /// Keeps a connected stream that acknowledges a nonce before the probe deadline.
    Probe,
    /// Replaces the stream on every resume.
    Reopen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnInput {
    Connect(Millis),
    Retry(Millis),
    /// The stream carries its open request, so the reconnect policy governs its loss from now on.
    OpenRequestSent,
    HandshakeAccepted,
    /// The stream closed, or failed to open. Before [`ConnInput::OpenRequestSent`] the server never
    /// saw it, so it reconnects whatever the reconnect policy.
    SocketClosed(Millis),
    /// The shared session refused to open again before `retry_at` after failing, so the stream
    /// waits for it without spending a reconnect attempt.
    OpenRefused {
        now: Millis,
        retry_at: Millis,
    },
    /// A shared session opened, so a shown stream waiting to reconnect opens at once on the attempt
    /// it is on, and one that spent its attempts starts another cycle.
    SessionOpened(Millis),
    /// The requested stream waits for its driver to let it open, so its deadline has not begun.
    OpeningHeld,
    /// The held stream starts to open.
    OpeningReleased(Millis),
    ResumeProbeAcknowledged {
        nonce: u64,
        now: Millis,
    },
    AutomaticReconnectChanged(bool),
    DemandChanged(StreamDemand, Millis),
    Rejected,
    VisibilityResumed(Millis),
    Timeout(Millis),
}

/// Where input typed now goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputRoute {
    /// The stream takes it now.
    Send,
    /// The stream is opening or reconnecting, or must first answer its probe, so the input waits.
    Hold,
    /// No stream will take it.
    Discard,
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
    RecoverTransport,
    /// The stream did not answer its probe after the page returned, so the shared transport is
    /// retired too when nothing on it answered since then, and the replacement opens on a new one.
    ResumeProbeUnanswered,
    SendResumeProbe(u64),
    ResumeVerified,
    ReconcileRendererAfterResume,
    Deadline(ConnectionDeadline),
    StateChanged(ConnState),
}

pub struct ConnCore {
    state: ConnState,
    open_request_sent: bool,
    jitter_seed: u64,
    reconnect_at: Option<Millis>,
    connection_ready_deadline: Option<Millis>,
    foreground_recovery_deadline: Option<Millis>,
    automatic_reconnect: bool,
    resume_strategy: ResumeStrategy,
    resume_probe_sequence: u64,
    resume_probe: Option<ResumeProbe>,
    round_trip: RoundTripEstimate,
    demand: StreamDemand,
    pending: VecDeque<ConnEffect>,
}

struct ResumeProbe {
    nonce: u64,
    sent_at: Millis,
    deadline: Millis,
}

impl ConnCore {
    #[must_use]
    pub fn new(jitter_seed: u64, resume_strategy: ResumeStrategy) -> Self {
        Self {
            state: ConnState::New,
            open_request_sent: false,
            jitter_seed,
            reconnect_at: None,
            connection_ready_deadline: None,
            foreground_recovery_deadline: None,
            automatic_reconnect: true,
            resume_strategy,
            resume_probe_sequence: 0,
            resume_probe: None,
            round_trip: RoundTripEstimate::default(),
            demand: StreamDemand::Shown,
            pending: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn state(&self) -> ConnState {
        self.state
    }

    #[must_use]
    pub fn input_route(&self) -> InputRoute {
        match self.state {
            ConnState::Connected if self.resume_probe.is_none() => InputRoute::Send,
            ConnState::Connected | ConnState::Connecting | ConnState::Reconnecting { .. } => {
                InputRoute::Hold
            }
            ConnState::New | ConnState::Paused | ConnState::Failed(_) => InputRoute::Discard,
        }
    }

    #[must_use]
    pub fn backoff_ms(attempt: u32, jitter_seed: u64) -> u64 {
        let base = (BACKOFF_BASE_MS << attempt.min(4)).min(BACKOFF_MAX_MS);
        base + (jitter_seed % (base / 4 + 1))
    }

    pub fn handle_input(&mut self, input: ConnInput) {
        match input {
            ConnInput::Connect(now) => {
                if self.demand == StreamDemand::Shown {
                    self.transition(ConnState::Connecting);
                    self.request_socket_open(now);
                } else {
                    self.pause();
                }
            }
            ConnInput::VisibilityResumed(now) => self.resume_visibility(now),
            ConnInput::Retry(now) => {
                self.reconnect_at = None;
                self.foreground_recovery_deadline = None;
                self.automatic_reconnect = true;
                self.transition(ConnState::Connecting);
                self.request_socket_open(now);
            }
            ConnInput::OpenRequestSent => self.open_request_sent = true,
            ConnInput::HandshakeAccepted => {
                self.open_request_sent = true;
                // Clear an earlier reconnect before it can replace this healthy socket.
                self.reconnect_at = None;
                self.connection_ready_deadline = None;
                self.foreground_recovery_deadline = None;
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
            ConnInput::OpenRefused { now, retry_at } => self.wait_for_session(now, retry_at),
            ConnInput::SessionOpened(now) => self.open_on_session(now),
            ConnInput::OpeningHeld => self.connection_ready_deadline = None,
            ConnInput::OpeningReleased(now) => {
                self.connection_ready_deadline =
                    Some(now.saturating_add(CONNECTION_READY_TIMEOUT_MS));
            }
            ConnInput::ResumeProbeAcknowledged { nonce, now } => {
                if let Some(probe) = self.resume_probe.take_if(|probe| probe.nonce == nonce) {
                    self.round_trip
                        .record_sample(now.saturating_sub(probe.sent_at));
                    self.foreground_recovery_deadline = None;
                    self.pending.push_back(ConnEffect::ResumeVerified);
                }
            }
            ConnInput::AutomaticReconnectChanged(enabled) => {
                self.automatic_reconnect = enabled;
                if !enabled {
                    self.resume_probe = None;
                    self.foreground_recovery_deadline = None;
                }
            }
            ConnInput::DemandChanged(demand, now) => self.change_demand(demand, now),
            ConnInput::Rejected => {
                self.automatic_reconnect = false;
                self.open_request_sent = true;
                self.fail_connection(ConnFailure::Final);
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
        let resumable = match self.state {
            ConnState::New => false,
            ConnState::Failed(failure) => failure == ConnFailure::AttemptsSpent,
            // No stream is open that a reopening could replace.
            ConnState::Reconnecting { .. } => true,
            ConnState::Connecting if self.reconnect_at.is_some() => true,
            ConnState::Connecting | ConnState::Connected | ConnState::Paused => {
                self.automatic_reconnect
            }
        };
        if !resumable {
            return;
        }
        if self.resume_strategy == ResumeStrategy::Probe && self.state == ConnState::Connected {
            if self.resume_probe.is_none() {
                self.foreground_recovery_deadline =
                    Some(now.saturating_add(FOREGROUND_RECOVERY_TIMEOUT_MS));
                self.resume_probe_sequence = self.resume_probe_sequence.wrapping_add(1);
                self.resume_probe = Some(ResumeProbe {
                    nonce: self.resume_probe_sequence,
                    sent_at: now,
                    deadline: now.saturating_add(self.round_trip.probe_timeout_ms()),
                });
                self.pending
                    .push_back(ConnEffect::SendResumeProbe(self.resume_probe_sequence));
            }
            return;
        }
        self.foreground_recovery_deadline =
            Some(now.saturating_add(FOREGROUND_RECOVERY_TIMEOUT_MS));
        self.reopen_after_resume(now);
    }

    /// Only a shown session connects or reconnects; one out of view waits until it is shown.
    fn change_demand(&mut self, demand: StreamDemand, now: Millis) {
        let shown_before = self.demand == StreamDemand::Shown;
        self.demand = demand;
        match demand {
            StreamDemand::Shown => {
                let spent_and_shown_again =
                    !shown_before && self.state == ConnState::Failed(ConnFailure::AttemptsSpent);
                if self.state == ConnState::Paused || spent_and_shown_again {
                    self.reopen_after_resume(now);
                }
            }
            StreamDemand::Retained => {
                if matches!(self.state, ConnState::Reconnecting { .. }) || self.waits_to_reconnect()
                {
                    self.pause();
                }
            }
            StreamDemand::Released => {
                if self.automatic_reconnect
                    && matches!(
                        self.state,
                        ConnState::Connecting
                            | ConnState::Connected
                            | ConnState::Reconnecting { .. }
                    )
                {
                    self.pending.push_back(ConnEffect::CloseSocket);
                    self.pause();
                }
            }
        }
    }

    fn pause(&mut self) {
        self.resume_probe = None;
        self.reconnect_at = None;
        self.connection_ready_deadline = None;
        self.foreground_recovery_deadline = None;
        self.transition(ConnState::Paused);
    }

    /// Opens a shown stream waiting to reconnect at once, keeping the attempt it is on so its cycle
    /// stays bounded, and starts another cycle for one that spent its attempts.
    fn open_on_session(&mut self, now: Millis) {
        if self.demand != StreamDemand::Shown {
            return;
        }
        if self.waits_to_reconnect() {
            self.reconnect_at = None;
            self.request_socket_open(now);
        } else if self.state == ConnState::Failed(ConnFailure::AttemptsSpent) {
            self.reopen_after_resume(now);
        }
    }

    fn reopen_after_resume(&mut self, now: Millis) {
        self.reconnect_at = None;
        self.transition(ConnState::Connecting);
        self.request_socket_open(now);
    }

    fn on_tick(&mut self, now: Millis) {
        if let Some(probe) = &self.resume_probe {
            if now >= probe.deadline {
                self.round_trip.record_timeout();
                self.pending.push_back(ConnEffect::ResumeProbeUnanswered);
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
            self.pending.push_back(ConnEffect::RecoverTransport);
            self.pending.push_back(ConnEffect::CloseSocket);
            self.schedule_reconnect(now);
        }
    }

    fn schedule_reconnect(&mut self, now: Millis) {
        if self.open_request_sent && !self.automatic_reconnect {
            self.fail_connection(ConnFailure::Final);
            return;
        }
        if self.demand != StreamDemand::Shown {
            self.pause();
            return;
        }
        let Some(attempt) = next_reconnect_attempt(self.state) else {
            self.fail_connection(ConnFailure::AttemptsSpent);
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

    /// Waits until the shared session may try to open again, keeping the attempt it is on.
    fn wait_for_session(&mut self, now: Millis, retry_at: Millis) {
        if !matches!(
            self.state,
            ConnState::Connecting | ConnState::Reconnecting { .. }
        ) {
            return;
        }
        if self.demand != StreamDemand::Shown {
            self.pause();
            return;
        }
        self.connection_ready_deadline = None;
        self.foreground_recovery_deadline = None;
        self.reconnect_at = Some(retry_at.clamp(
            now.saturating_add(1),
            now.saturating_add(SESSION_OPEN_RETRY_DELAY_MAX_MS),
        ));
    }

    /// Whether no stream is opening and a timer will open the next one.
    fn waits_to_reconnect(&self) -> bool {
        self.reconnect_at.is_some()
            && matches!(
                self.state,
                ConnState::Connecting | ConnState::Reconnecting { .. }
            )
    }

    fn request_socket_open(&mut self, now: Millis) {
        self.resume_probe = None;
        self.open_request_sent = false;
        self.connection_ready_deadline = Some(
            self.foreground_recovery_deadline
                .take()
                .unwrap_or_else(|| now.saturating_add(CONNECTION_READY_TIMEOUT_MS)),
        );
        self.pending.push_back(ConnEffect::OpenSocket);
    }

    fn fail_connection(&mut self, failure: ConnFailure) {
        self.resume_probe = None;
        self.reconnect_at = None;
        self.connection_ready_deadline = None;
        self.foreground_recovery_deadline = None;
        self.transition(ConnState::Failed(failure));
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
        [self.reconnect_at, self.connection_ready_deadline]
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
        | ConnState::Paused
        | ConnState::Failed(_) => Some(ReconnectAttempt::First),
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

    fn connected() -> ConnCore {
        let mut c = ConnCore::new(1, ResumeStrategy::Reopen);
        c.handle_input(ConnInput::Connect(0));
        c.handle_input(ConnInput::HandshakeAccepted);
        let _ = drain(&mut c);
        c
    }

    #[test]
    fn connect_opens_socket_and_enters_connecting() {
        let mut c = ConnCore::new(1, ResumeStrategy::Reopen);
        c.handle_input(ConnInput::Connect(0));
        let fx = drain(&mut c);
        assert!(fx.contains(&ConnEffect::OpenSocket));
        assert_eq!(c.state(), ConnState::Connecting);
    }

    #[test]
    fn connection_waits_for_the_server_hello() {
        let mut c = ConnCore::new(1, ResumeStrategy::Reopen);
        c.handle_input(ConnInput::Connect(0));
        let _ = drain(&mut c);
        assert_eq!(c.state(), ConnState::Connecting);

        c.handle_input(ConnInput::HandshakeAccepted);
        let fx = drain(&mut c);
        assert_eq!(fx, vec![ConnEffect::StateChanged(ConnState::Connected)]);
        assert_eq!(c.state(), ConnState::Connected);
    }

    #[test]
    fn connected_stream_schedules_no_deadline() {
        let mut c = connected();

        assert_eq!(
            c.poll_effect(),
            ConnEffect::Deadline(ConnectionDeadline::Inactive)
        );
    }

    #[test]
    fn backoff_grows_and_jitter_is_proportional() {
        let d0 = ConnCore::backoff_ms(0, 1);
        let d4 = ConnCore::backoff_ms(4, 1);
        assert!((BACKOFF_BASE_MS..BACKOFF_BASE_MS + BACKOFF_BASE_MS / 4 + 1).contains(&d0));
        assert!((BACKOFF_MAX_MS..=BACKOFF_MAX_MS + BACKOFF_MAX_MS / 4).contains(&d4));
    }

    #[test]
    fn handshake_before_scheduled_reconnect_clears_it() {
        let mut c = connected();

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

        c.handle_input(ConnInput::HandshakeAccepted);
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
        let mut c = connected();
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
