use std::collections::VecDeque;

use mimux_models::RecentFiles;
use mimux_wire::terminal::{
    HEARTBEAT_PERIOD_MS, LIVENESS_TIMEOUT_MS, TerminalData, TerminalServerFrame,
};

use super::limits::{WATERMARK_HIGH, WATERMARK_LOW};

type Millis = u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BridgeStopReason {
    PeerInputEnded,
    PtyReaderExited,
    LivenessTimeout,
    ProtocolViolation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PeerFrame {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    HeartbeatAck,
    ResumeProbe(u64),
    ProtocolViolation,
    Closed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BridgeInput {
    FromPeer(Millis, PeerFrame),
    FromPty(Millis, TerminalData),
    RecentFiles(Millis, RecentFiles),
    PtyEof(Millis),
    Timeout(Millis),
    OutputDepth(Millis, usize),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BridgeOutput {
    Timeout(Millis),
    ToPeer(TerminalServerFrame),
    CloseProtocol,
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
            BridgeInput::FromPeer(now, frame) => self.record_peer_frame(now, frame),
            BridgeInput::FromPty(_, bytes) => {
                self.pending
                    .push_back(BridgeOutput::ToPeer(TerminalServerFrame::Output(bytes)));
            }
            BridgeInput::RecentFiles(_, files) => {
                self.pending
                    .push_back(BridgeOutput::ToPeer(TerminalServerFrame::RecentFiles(
                        files,
                    )));
            }
            BridgeInput::PtyEof(_) => {
                self.pending
                    .push_back(BridgeOutput::ToPeer(TerminalServerFrame::Ended));
                self.stop(BridgeStopReason::PtyReaderExited);
            }
            BridgeInput::Timeout(now) => self.on_tick(now),
            BridgeInput::OutputDepth(_, depth) => self.update_output_depth(depth),
        }
    }

    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    pub fn poll_output(&mut self) -> BridgeOutput {
        self.pending
            .pop_front()
            .unwrap_or_else(|| BridgeOutput::Timeout(self.next_deadline()))
    }

    fn record_peer_frame(&mut self, now: Millis, frame: PeerFrame) {
        if frame != PeerFrame::ProtocolViolation {
            self.last_seen = now;
        }
        self.on_peer_frame(frame);
    }

    fn update_output_depth(&mut self, depth: usize) {
        if depth >= WATERMARK_HIGH {
            self.degraded = true;
        } else if depth <= WATERMARK_LOW {
            self.degraded = false;
        }
    }

    fn on_tick(&mut self, now: Millis) {
        if now.saturating_sub(self.last_seen) > LIVENESS_TIMEOUT_MS {
            self.stop(BridgeStopReason::LivenessTimeout);
            return;
        }
        if now.saturating_sub(self.last_heartbeat) >= HEARTBEAT_PERIOD_MS {
            self.last_heartbeat = now;
            self.pending
                .push_back(BridgeOutput::ToPeer(TerminalServerFrame::Heartbeat));
        }
    }

    fn on_peer_frame(&mut self, frame: PeerFrame) {
        match frame {
            PeerFrame::Input(bytes) => self.pending.push_back(BridgeOutput::ToPty(bytes)),
            PeerFrame::Resize { cols, rows } => {
                self.pending.push_back(BridgeOutput::Resize { cols, rows });
            }
            PeerFrame::HeartbeatAck => {}
            PeerFrame::ResumeProbe(nonce) => {
                self.pending
                    .push_back(BridgeOutput::ToPeer(TerminalServerFrame::ResumeProbeAck(
                        nonce,
                    )));
            }
            PeerFrame::ProtocolViolation => {
                self.pending.push_back(BridgeOutput::CloseProtocol);
                self.stop(BridgeStopReason::ProtocolViolation);
            }
            PeerFrame::Closed => self.stop(BridgeStopReason::PeerInputEnded),
        }
    }

    fn stop(&mut self, reason: BridgeStopReason) {
        if !self.stopped {
            self.stopped = true;
            self.pending.push_back(BridgeOutput::Stop(reason));
        }
    }

    fn next_deadline(&self) -> Millis {
        (self.last_heartbeat + HEARTBEAT_PERIOD_MS).min(self.last_seen + LIVENESS_TIMEOUT_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(core: &mut BridgeCore) -> (Vec<BridgeOutput>, Millis) {
        let mut output = Vec::new();
        loop {
            match core.poll_output() {
                BridgeOutput::Timeout(deadline) => return (output, deadline),
                effect => output.push(effect),
            }
        }
    }

    #[test]
    fn emits_heartbeat_on_cadence() {
        let mut core = BridgeCore::new(0);
        let (_, deadline) = drain(&mut core);
        assert_eq!(deadline, HEARTBEAT_PERIOD_MS);

        core.handle_input(BridgeInput::Timeout(HEARTBEAT_PERIOD_MS));
        let (output, _) = drain(&mut core);
        assert!(output.contains(&BridgeOutput::ToPeer(TerminalServerFrame::Heartbeat)));
    }

    #[test]
    fn condemns_peer_after_liveness_timeout() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::Timeout(LIVENESS_TIMEOUT_MS + 1));
        let (output, _) = drain(&mut core);

        assert!(output.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));
    }

    #[test]
    fn any_inbound_frame_refreshes_liveness() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::FromPeer(
            LIVENESS_TIMEOUT_MS - 1,
            PeerFrame::HeartbeatAck,
        ));
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::Timeout(LIVENESS_TIMEOUT_MS + 1));
        let (output, _) = drain(&mut core);

        assert!(!output.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));
    }

    #[test]
    fn degrades_and_recovers_without_stopping_on_backpressure() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::OutputDepth(1, WATERMARK_HIGH + 1));
        let (output, _) = drain(&mut core);
        assert!(
            !output
                .iter()
                .any(|effect| matches!(effect, BridgeOutput::Stop(_)))
        );
        assert!(core.is_degraded());

        core.handle_input(BridgeInput::OutputDepth(2, WATERMARK_LOW));
        let _ = drain(&mut core);
        assert!(!core.is_degraded());
    }

    #[test]
    fn degraded_connection_still_stops_on_liveness_timeout() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);
        core.handle_input(BridgeInput::OutputDepth(1, WATERMARK_HIGH + 1));
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::Timeout(LIVENESS_TIMEOUT_MS + 1));
        let (output, _) = drain(&mut core);

        assert!(output.contains(&BridgeOutput::Stop(BridgeStopReason::LivenessTimeout)));
    }

    #[test]
    fn terminal_exit_announces_completion_before_stopping() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::PtyEof(1));
        let (output, _) = drain(&mut core);

        assert_eq!(
            output,
            vec![
                BridgeOutput::ToPeer(TerminalServerFrame::Ended),
                BridgeOutput::Stop(BridgeStopReason::PtyReaderExited),
            ]
        );
    }

    #[test]
    fn protocol_violation_closes_without_refreshing_liveness() {
        let mut core = BridgeCore::new(0);
        let _ = drain(&mut core);

        core.handle_input(BridgeInput::FromPeer(
            LIVENESS_TIMEOUT_MS,
            PeerFrame::ProtocolViolation,
        ));
        let (output, _) = drain(&mut core);

        assert_eq!(
            output,
            vec![
                BridgeOutput::CloseProtocol,
                BridgeOutput::Stop(BridgeStopReason::ProtocolViolation),
            ]
        );
    }
}
