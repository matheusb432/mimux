//! Whether the one shared stream connection still answers.
//!
//! While the page is visible the client asks the server to echo a nonce every
//! [`CONNECTION_HEARTBEAT_INTERVAL_MS`], one at a time, and holds the connection lost once an echo
//! is overdue. A hidden page asks nothing and sets no deadline, since its timers stop or slow down
//! while the device may sleep. Returning to the page asks at once and waits only as long as
//! measured echoes say an answer takes, so a connection that died meanwhile is replaced at once.

use std::collections::VecDeque;

use crate::{
    Millis,
    client::ConnectionDeadline,
    limits::{CONNECTION_HEARTBEAT_INTERVAL_MS, CONNECTION_HEARTBEAT_TIMEOUT_MS},
    round_trip::RoundTripEstimate,
};

/// Names one heartbeat, so an echo answers the heartbeat it repeats.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeartbeatNonce(u64);

impl HeartbeatNonce {
    #[must_use]
    pub const fn from_wire(nonce: u64) -> Self {
        Self(nonce)
    }

    #[must_use]
    pub const fn to_wire(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeartbeatEffect {
    SendPing(HeartbeatNonce),
    /// The connection stopped answering; close it and open another.
    Lost,
    Deadline(ConnectionDeadline),
}

struct AwaitedEcho {
    nonce: HeartbeatNonce,
    sent_at: Millis,
    /// Absent while the page is hidden.
    deadline: Option<Millis>,
}

pub struct ConnectionHeartbeat {
    visible: bool,
    sequence: u64,
    awaited: Option<AwaitedEcho>,
    next_ping_at: Option<Millis>,
    round_trip: RoundTripEstimate,
    lost: bool,
    pending: VecDeque<HeartbeatEffect>,
}

impl ConnectionHeartbeat {
    /// Starts on a connection that just opened; `round_trip` carries what earlier connections
    /// measured.
    #[must_use]
    pub fn new(visible: bool, now: Millis, round_trip: RoundTripEstimate) -> Self {
        let mut heartbeat = Self {
            visible,
            sequence: 0,
            awaited: None,
            next_ping_at: None,
            round_trip,
            lost: false,
            pending: VecDeque::new(),
        };
        if visible {
            heartbeat.ping(now, CONNECTION_HEARTBEAT_TIMEOUT_MS);
        }
        heartbeat
    }

    #[must_use]
    pub const fn round_trip(&self) -> RoundTripEstimate {
        self.round_trip
    }

    #[must_use]
    pub const fn is_lost(&self) -> bool {
        self.lost
    }

    pub fn page_hidden(&mut self) {
        self.visible = false;
        self.next_ping_at = None;
        if let Some(awaited) = &mut self.awaited {
            awaited.deadline = None;
        }
    }

    /// Asks at once, waiting only as long as measured echoes say an answer takes.
    pub fn page_shown(&mut self, now: Millis) {
        self.visible = true;
        if self.lost {
            return;
        }
        self.ping(now, self.round_trip.probe_timeout_ms());
    }

    /// An echo answers the awaited heartbeat only; one sent before it no longer counts.
    pub fn echo_received(&mut self, nonce: HeartbeatNonce, now: Millis) {
        if let Some(awaited) = self.awaited.take_if(|awaited| awaited.nonce == nonce) {
            self.round_trip
                .record_sample(now.saturating_sub(awaited.sent_at));
        }
    }

    pub fn tick(&mut self, now: Millis) {
        if self.lost || !self.visible {
            return;
        }
        if self
            .awaited
            .as_ref()
            .and_then(|awaited| awaited.deadline)
            .is_some_and(|deadline| now >= deadline)
        {
            self.awaited = None;
            self.next_ping_at = None;
            self.round_trip.record_timeout();
            self.lost = true;
            self.pending.push_back(HeartbeatEffect::Lost);
            return;
        }
        if self.awaited.is_none() && self.next_ping_at.is_some_and(|at| now >= at) {
            self.ping(now, CONNECTION_HEARTBEAT_TIMEOUT_MS);
        }
    }

    pub fn poll_effect(&mut self) -> HeartbeatEffect {
        self.pending
            .pop_front()
            .unwrap_or_else(|| HeartbeatEffect::Deadline(self.next_deadline()))
    }

    fn ping(&mut self, now: Millis, timeout_ms: Millis) {
        self.sequence = self.sequence.wrapping_add(1);
        let nonce = HeartbeatNonce(self.sequence);
        self.awaited = Some(AwaitedEcho {
            nonce,
            sent_at: now,
            deadline: Some(now.saturating_add(timeout_ms)),
        });
        self.next_ping_at = Some(now.saturating_add(CONNECTION_HEARTBEAT_INTERVAL_MS));
        self.pending.push_back(HeartbeatEffect::SendPing(nonce));
    }

    fn next_deadline(&self) -> ConnectionDeadline {
        if self.lost || !self.visible {
            return ConnectionDeadline::Inactive;
        }
        let deadline = match &self.awaited {
            Some(awaited) => awaited.deadline,
            None => self.next_ping_at,
        };
        deadline.map_or(ConnectionDeadline::Inactive, ConnectionDeadline::At)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::{RESUME_PROBE_TIMEOUT_MIN_MS, RESUME_PROBE_TIMEOUT_UNMEASURED_MS};

    fn drain(heartbeat: &mut ConnectionHeartbeat) -> (Vec<HeartbeatEffect>, ConnectionDeadline) {
        let mut effects = Vec::new();
        loop {
            match heartbeat.poll_effect() {
                HeartbeatEffect::Deadline(deadline) => return (effects, deadline),
                effect => effects.push(effect),
            }
        }
    }

    fn sent(effects: &[HeartbeatEffect]) -> Option<HeartbeatNonce> {
        effects.iter().find_map(|effect| match effect {
            HeartbeatEffect::SendPing(nonce) => Some(*nonce),
            _ => None,
        })
    }

    #[test]
    fn a_visible_page_asks_at_once_and_again_after_each_interval_while_echoes_arrive() {
        let mut heartbeat = ConnectionHeartbeat::new(true, 0, RoundTripEstimate::default());
        let (effects, deadline) = drain(&mut heartbeat);
        let first = sent(&effects).unwrap();
        assert_eq!(
            deadline,
            ConnectionDeadline::At(CONNECTION_HEARTBEAT_TIMEOUT_MS)
        );

        heartbeat.echo_received(first, 20);
        let (effects, deadline) = drain(&mut heartbeat);
        assert_eq!(effects, Vec::new());
        assert_eq!(
            deadline,
            ConnectionDeadline::At(CONNECTION_HEARTBEAT_INTERVAL_MS)
        );

        heartbeat.tick(CONNECTION_HEARTBEAT_INTERVAL_MS);
        let (effects, deadline) = drain(&mut heartbeat);
        assert_ne!(sent(&effects), Some(first));
        assert!(sent(&effects).is_some());
        assert_eq!(
            deadline,
            ConnectionDeadline::At(
                CONNECTION_HEARTBEAT_INTERVAL_MS + CONNECTION_HEARTBEAT_TIMEOUT_MS
            )
        );
        assert!(!heartbeat.is_lost());
    }

    #[test]
    fn an_overdue_echo_loses_the_connection_once() {
        let mut heartbeat = ConnectionHeartbeat::new(true, 0, RoundTripEstimate::default());
        let _ = drain(&mut heartbeat);
        heartbeat.tick(CONNECTION_HEARTBEAT_TIMEOUT_MS - 1);
        assert_eq!(drain(&mut heartbeat).0, Vec::new(), "an echo still in time");

        heartbeat.tick(CONNECTION_HEARTBEAT_TIMEOUT_MS);
        assert_eq!(
            drain(&mut heartbeat),
            (vec![HeartbeatEffect::Lost], ConnectionDeadline::Inactive)
        );
        heartbeat.tick(CONNECTION_HEARTBEAT_TIMEOUT_MS * 2);
        heartbeat.page_shown(CONNECTION_HEARTBEAT_TIMEOUT_MS * 3);
        assert_eq!(
            drain(&mut heartbeat),
            (Vec::new(), ConnectionDeadline::Inactive),
            "a lost connection asks nothing more"
        );
    }

    #[test]
    fn a_hidden_page_asks_nothing_and_holds_no_deadline() {
        let mut heartbeat = ConnectionHeartbeat::new(false, 0, RoundTripEstimate::default());
        assert_eq!(
            drain(&mut heartbeat),
            (Vec::new(), ConnectionDeadline::Inactive)
        );

        let mut heartbeat = ConnectionHeartbeat::new(true, 0, RoundTripEstimate::default());
        let _ = drain(&mut heartbeat);
        heartbeat.page_hidden();
        heartbeat.tick(10 * CONNECTION_HEARTBEAT_TIMEOUT_MS);
        assert_eq!(
            drain(&mut heartbeat),
            (Vec::new(), ConnectionDeadline::Inactive),
            "an echo outstanding when the page hid is not overdue while it stays hidden"
        );
    }

    #[test]
    fn returning_asks_at_once_with_a_deadline_from_measured_echoes() {
        let mut heartbeat = ConnectionHeartbeat::new(false, 0, RoundTripEstimate::default());
        heartbeat.page_shown(1_000);
        let (effects, deadline) = drain(&mut heartbeat);
        assert!(sent(&effects).is_some());
        assert_eq!(
            deadline,
            ConnectionDeadline::At(1_000 + RESUME_PROBE_TIMEOUT_UNMEASURED_MS),
            "an unmeasured link waits the unmeasured probe time"
        );

        let mut measured = ConnectionHeartbeat::new(true, 0, RoundTripEstimate::default());
        let (effects, _) = drain(&mut measured);
        measured.echo_received(sent(&effects).unwrap(), 10);
        measured.page_hidden();
        measured.page_shown(60_000);
        let (effects, deadline) = drain(&mut measured);
        assert!(sent(&effects).is_some());
        assert_eq!(
            deadline,
            ConnectionDeadline::At(60_000 + RESUME_PROBE_TIMEOUT_MIN_MS)
        );
        measured.tick(60_000 + RESUME_PROBE_TIMEOUT_MIN_MS);
        assert_eq!(drain(&mut measured).0, vec![HeartbeatEffect::Lost]);
        assert!(
            measured.round_trip().probe_timeout_ms() > RESUME_PROBE_TIMEOUT_MIN_MS,
            "the next connection waits longer after an unanswered return"
        );
    }

    #[test]
    fn only_the_awaited_heartbeats_echo_answers_it() {
        let mut heartbeat = ConnectionHeartbeat::new(true, 0, RoundTripEstimate::default());
        let (effects, _) = drain(&mut heartbeat);
        let before_hiding = sent(&effects).unwrap();
        heartbeat.page_hidden();
        heartbeat.page_shown(30_000);
        let (effects, deadline) = drain(&mut heartbeat);
        let after_returning = sent(&effects).unwrap();

        heartbeat.echo_received(before_hiding, 30_010);
        assert_eq!(drain(&mut heartbeat).1, deadline, "a stale echo is ignored");
        heartbeat.echo_received(after_returning, 30_020);
        assert_eq!(
            drain(&mut heartbeat).1,
            ConnectionDeadline::At(30_000 + CONNECTION_HEARTBEAT_INTERVAL_MS)
        );
    }
}
