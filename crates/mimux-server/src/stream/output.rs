use std::time::Duration;

use futures_util::SinkExt as _;
use mimux_wire::terminal::{
    TerminalBandwidthMode, TerminalData, TerminalDataError, TerminalServerFrame,
    encode_terminal_output,
};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use tokio_util::sync::CancellationToken;

use super::{PtyOutput, limits, server_frame};
use crate::webtransport::StreamWriter;

const BATCH_BYTES_MAX: usize = 32 * 1024;

struct OutputQueue {
    receiver: Receiver<PtyOutput>,
    pending: Option<PtyOutput>,
}

impl OutputQueue {
    async fn next(&mut self) -> Option<PtyOutput> {
        if let Some(output) = self.pending.take() {
            Some(output)
        } else {
            self.receiver.recv().await
        }
    }

    fn coalesce(&mut self, data: TerminalData) -> Result<TerminalData, TerminalDataError> {
        let mut bytes = Vec::from(data.into_bytes());
        while bytes.len() < BATCH_BYTES_MAX {
            match self.receiver.try_recv() {
                Ok(PtyOutput::Data(next)) if bytes.len() + next.len() <= BATCH_BYTES_MAX => {
                    bytes.extend_from_slice(next.as_bytes());
                }
                Ok(next) => {
                    self.pending = Some(next);
                    break;
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        TerminalData::try_new(bytes)
    }
}

struct OutputStatistics {
    session: String,
    output_bytes: u64,
    frame_bytes: u64,
    compressed_frames: u64,
    raw_frames: u64,
    control_frames: u64,
    batch_bytes_max: usize,
}

impl Drop for OutputStatistics {
    fn drop(&mut self) {
        tracing::info!(
            session = %self.session,
            output_bytes = self.output_bytes,
            frame_bytes = self.frame_bytes,
            compressed_frames = self.compressed_frames,
            raw_frames = self.raw_frames,
            control_frames = self.control_frames,
            batch_bytes_max = self.batch_bytes_max,
            "terminal output traffic"
        );
    }
}

/// Control frames and mode acknowledgements precede queued output. Coalescing only drains
/// available reads, so neither keystrokes nor the first output waits for a batching timer.
pub(super) async fn forward_output(
    pty_output: Receiver<PtyOutput>,
    mut control: Receiver<TerminalServerFrame>,
    mut writer: StreamWriter,
    stop: CancellationToken,
    mut mode: TerminalBandwidthMode,
    session: String,
) -> Option<StreamWriter> {
    let mut output = OutputQueue {
        receiver: pty_output,
        pending: None,
    };
    let mut statistics = OutputStatistics {
        session,
        output_bytes: 0,
        frame_bytes: 0,
        compressed_frames: 0,
        raw_frames: 0,
        control_frames: 0,
        batch_bytes_max: 0,
    };
    loop {
        let frame = tokio::select! {
            biased;
            () = stop.cancelled() => return Some(writer),
            _ = writer.get_mut().stopped() => return None,
            Some(frame) = control.recv() => frame,
            next = output.next() => match next {
                Some(PtyOutput::Data(data)) => TerminalServerFrame::Output(if mode == TerminalBandwidthMode::Low { output.coalesce(data).ok()? } else { data }),
                Some(PtyOutput::Failed) => return None,
                None => break,
            },
        };
        let encoded = if let TerminalServerFrame::Output(data) = &frame {
            statistics.output_bytes += data.len() as u64;
            statistics.batch_bytes_max = statistics.batch_bytes_max.max(data.len());
            let encoded = encode_terminal_output(data, mode);
            statistics.compressed_frames += u64::from(encoded.compressed);
            statistics.raw_frames += u64::from(!encoded.compressed);
            encoded.bytes.into()
        } else {
            if let TerminalServerFrame::BandwidthMode(accepted) = frame {
                mode = accepted;
                tracing::info!(session = %statistics.session, ?mode, "terminal bandwidth mode changed");
            }
            statistics.control_frames += 1;
            server_frame(&frame)
        };
        statistics.frame_bytes += encoded.len() as u64 + 4;
        tokio::select! {
            () = stop.cancelled() => return Some(writer),
            sent = writer.send(encoded) => { if sent.is_err() { return None; } }
        }
    }
    let _ = tokio::time::timeout(Duration::from_millis(limits::CLOSE_GRACE_MS), async {
        writer
            .send(server_frame(&TerminalServerFrame::Ended))
            .await?;
        writer.close().await
    })
    .await;
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic, reason = "unexpected test fixtures fail the test")]
    use super::*;

    #[test]
    fn coalescing_reuses_exclusively_owned_output() {
        let bytes = vec![1; 8192];
        let pointer = bytes.as_ptr();
        let first = TerminalData::try_new(bytes).unwrap();
        let (_sender, receiver) = tokio::sync::mpsc::channel(1);
        let mut queue = OutputQueue {
            receiver,
            pending: None,
        };

        let batch = queue.coalesce(first).unwrap();

        assert_eq!(batch.as_bytes(), &[1; 8192]);
        assert_eq!(batch.as_bytes().as_ptr(), pointer);
    }

    #[tokio::test]
    async fn coalescing_preserves_shared_output() {
        for bytes in [
            bytes::Bytes::from(b"first".to_vec()),
            bytes::Bytes::from_static(b"first"),
        ] {
            let first = TerminalData::try_new(bytes).unwrap();
            let retained = first.clone();
            let (sender, receiver) = tokio::sync::mpsc::channel(1);
            sender
                .send(PtyOutput::Data(
                    TerminalData::try_new(b"second".to_vec()).unwrap(),
                ))
                .await
                .unwrap();
            let mut queue = OutputQueue {
                receiver,
                pending: None,
            };

            assert_eq!(queue.coalesce(first).unwrap().as_bytes(), b"firstsecond");
            assert_eq!(retained.as_bytes(), b"first");
        }
    }

    #[tokio::test]
    async fn coalescing_preserves_overflow_and_eof_without_waiting() {
        let (sender, receiver) = tokio::sync::mpsc::channel(8);
        for byte in 1..=5 {
            sender
                .send(PtyOutput::Data(
                    TerminalData::try_new(vec![byte; 8000]).unwrap(),
                ))
                .await
                .unwrap();
        }
        drop(sender);
        let mut queue = OutputQueue {
            receiver,
            pending: None,
        };
        let Some(PtyOutput::Data(first)) = queue.next().await else {
            panic!("missing first output");
        };
        let batch = queue.coalesce(first).unwrap();
        assert_eq!(batch.len(), 32000);
        assert_eq!(
            batch.as_bytes(),
            (1..=4)
                .flat_map(|byte| vec![byte; 8000])
                .collect::<Vec<_>>()
        );
        let Some(PtyOutput::Data(last)) = queue.next().await else {
            panic!("missing last output");
        };
        assert_eq!(queue.coalesce(last).unwrap().as_bytes(), &[5; 8000]);
        assert!(queue.next().await.is_none());
    }
}
