//! `BridgeCore`: the terminal PTY↔peer protocol as a pure state machine. Fed
//! decoded peer frames, PTY bytes, and an injected clock; emits effects for the
//! driver. No sockets/tasks/wall-clock here.

use std::collections::VecDeque;

use crate::{
    Millis,
    limits::{HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS},
    protocol::TermServerMsg,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeStopReason {
    WebSocketInputEnded,
    WebSocketOutputFailed,
    PtyInputClosed,
    PtyReaderExited,
    LivenessTimeout,
    OutputBackpressure,
    PtySerializeFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerFrame {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    HeartbeatAck,
    Resume { after: u64 },
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeInput {
    FromPeer(Millis, PeerFrame),
    FromPty(Millis, Vec<u8>),
    PtyEof(Millis),
    Timeout(Millis),
    OutputDepth(Millis, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeOutput {
    Timeout(Millis),
    ToPeerBinary(Vec<u8>),
    ToPeerControl(TermServerMsg),
    ToPty(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Stop(BridgeStopReason),
}

pub struct BridgeCore {
    last_seen: Millis,
    last_heartbeat: Millis,
    pending: VecDeque<BridgeOutput>,
    stopped: bool,
    degraded: bool,
}

impl BridgeCore {
    #[must_use]
    pub fn new(now: Millis) -> Self {
        Self {
            last_seen: now,
            last_heartbeat: now,
            pending: VecDeque::new(),
            stopped: false,
            degraded: false,
        }
    }

    pub fn handle_input(&mut self, input: BridgeInput) {
        match input {
            BridgeInput::FromPeer(now, frame) => {
                self.last_seen = now;
                self.on_peer_frame(frame);
            }
            BridgeInput::FromPty(_now, bytes) => {
                self.pending.push_back(BridgeOutput::ToPeerBinary(bytes));
            }
            BridgeInput::PtyEof(_now) => self.stop(BridgeStopReason::PtyReaderExited),
            BridgeInput::Timeout(now) => self.on_tick(now),
            BridgeInput::OutputDepth(_now, depth) => {
                if depth >= crate::limits::WATERMARK_HIGH {
                    self.degraded = true;
                } else if depth <= crate::limits::WATERMARK_LOW {
                    self.degraded = false;
                }
            }
        }
    }

    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    pub fn poll_output(&mut self) -> BridgeOutput {
        if let Some(o) = self.pending.pop_front() {
            return o;
        }
        BridgeOutput::Timeout(self.next_deadline())
    }

    fn on_tick(&mut self, now: Millis) {
        if now.saturating_sub(self.last_seen) > LIVENESS_TIMEOUT_MS {
            self.stop(BridgeStopReason::LivenessTimeout);
            return;
        }
        if now.saturating_sub(self.last_heartbeat) >= HEARTBEAT_PERIOD_MS {
            self.last_heartbeat = now;
            self.pending
                .push_back(BridgeOutput::ToPeerControl(TermServerMsg::Heartbeat));
        }
    }

    fn on_peer_frame(&mut self, frame: PeerFrame) {
        match frame {
            PeerFrame::Input(bytes) => self.pending.push_back(BridgeOutput::ToPty(bytes)),
            PeerFrame::Resize { cols, rows } => {
                self.pending.push_back(BridgeOutput::Resize { cols, rows });
            }
            // terminal bridge ignores acks and resume; rich handles resume
            PeerFrame::HeartbeatAck | PeerFrame::Resume { .. } => {}
            PeerFrame::Closed => self.stop(BridgeStopReason::WebSocketInputEnded),
        }
    }

    fn stop(&mut self, reason: BridgeStopReason) {
        if !self.stopped {
            self.stopped = true;
            self.pending.push_back(BridgeOutput::Stop(reason));
        }
    }

    fn next_deadline(&self) -> Millis {
        // Wake at the sooner of the next heartbeat and the liveness bound.
        let hb = self.last_heartbeat + HEARTBEAT_PERIOD_MS;
        let live = self.last_seen + LIVENESS_TIMEOUT_MS;
        hb.min(live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(core: &mut BridgeCore) -> (Vec<BridgeOutput>, Millis) {
        let mut out = Vec::new();
        loop {
            match core.poll_output() {
                BridgeOutput::Timeout(t) => return (out, t),
                other => out.push(other),
            }
        }
    }

    #[test]
    fn emits_heartbeat_on_cadence() {
        let mut core = BridgeCore::new(0);
        let (_out, deadline) = drain(&mut core);
        assert_eq!(deadline, crate::limits::HEARTBEAT_PERIOD_MS);

        core.handle_input(BridgeInput::Timeout(crate::limits::HEARTBEAT_PERIOD_MS));
        let (out, _next) = drain(&mut core);
        assert!(out.contains(&BridgeOutput::ToPeerControl(TermServerMsg::Heartbeat)));
    }

    #[test]
    fn condemns_peer_after_liveness_timeout() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        // No inbound frame ever; advance past the liveness bound.
        core.handle_input(BridgeInput::Timeout(crate::limits::LIVENESS_TIMEOUT_MS + 1));
        let (out, _t) = drain(&mut core);
        assert!(out.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));
    }

    #[test]
    fn any_inbound_frame_refreshes_liveness() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::FromPeer(
            crate::limits::LIVENESS_TIMEOUT_MS - 1,
            PeerFrame::HeartbeatAck,
        ));
        let _ = drain(&mut core);
        // Just before what would have been the timeout, but liveness was refreshed:
        core.handle_input(BridgeInput::Timeout(crate::limits::LIVENESS_TIMEOUT_MS + 1));
        let (out, _t) = drain(&mut core);
        assert!(
            !out.iter()
                .any(|o| matches!(o, BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)))
        );
    }

    #[test]
    fn degrades_and_recovers_without_killing_on_backpressure() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::OutputDepth(
            1,
            crate::limits::WATERMARK_HIGH + 1,
        ));
        let (out, _t) = drain(&mut core);
        assert!(
            !out.iter().any(|o| matches!(o, BridgeOutput::Stop(_))),
            "high-water must not kill"
        );
        assert!(core.is_degraded());

        core.handle_input(BridgeInput::OutputDepth(2, crate::limits::WATERMARK_LOW));
        let _ = drain(&mut core);
        assert!(!core.is_degraded(), "draining below low-water recovers");
    }

    #[test]
    fn degraded_plus_liveness_timeout_still_stops() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::OutputDepth(
            1,
            crate::limits::WATERMARK_HIGH + 1,
        ));
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::Timeout(crate::limits::LIVENESS_TIMEOUT_MS + 1));
        let (out, _t) = drain(&mut core);
        assert!(out.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));
    }
}
