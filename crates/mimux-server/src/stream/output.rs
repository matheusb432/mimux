use std::time::Duration;

use futures_util::SinkExt as _;
use mimux_wire::terminal::{
    TerminalData, TerminalOutputCadence, TerminalServerFrame, TerminalServerFrameEncoder,
};
use tokio::{
    sync::{
        mpsc::{Receiver, error::TryRecvError},
        watch,
    },
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::{PtyOutput, limits};
use crate::webtransport::StreamWriter;

mod pacing;

use pacing::{OutputPacing, OutputRelease};

const BATCH_BYTES_MAX: usize = 32 * 1024;
/// CAN: cancels an escape sequence that dropped output may have left unfinished on the peer.
const SEQUENCE_CANCEL: u8 = 0x18;

/// Whether the stream writes the output it reads, or drops it while its attachment withholds
/// output and will repaint its screen.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OutputGate {
    Open,
    Dropping,
}

/// Output bytes gathered for one frame.
enum Batch {
    /// Further reads would not fit, or the reader failed, so the batch goes out now.
    Full(Vec<u8>),
    Open(Vec<u8>),
}

/// Output the cadence holds until `release_at`.
struct HeldOutput {
    bytes: Vec<u8>,
    release_at: Instant,
}

/// Output read but not written: held for the cadence, or dropped behind the gate.
#[derive(Default)]
struct UnwrittenOutput {
    held: Option<HeldOutput>,
    /// Whether output was dropped since the last output written, which then starts with CAN.
    dropped: bool,
}

impl UnwrittenOutput {
    fn release_at(&self) -> Option<Instant> {
        self.held.as_ref().map(|held| held.release_at)
    }

    /// Drops held output along with `read_bytes` just read, and returns how many bytes it dropped.
    fn drop_output(&mut self, read_bytes: usize) -> u64 {
        self.dropped = true;
        let held_bytes = self.held.take().map_or(0, |held| held.bytes.len());
        (held_bytes + read_bytes) as u64
    }

    /// What output read now follows: held output and its release time, or CAN after dropped
    /// output.
    fn take_prefix(&mut self) -> (Option<Vec<u8>>, Option<Instant>) {
        match self.held.take() {
            Some(held) => (Some(held.bytes), Some(held.release_at)),
            None if std::mem::take(&mut self.dropped) => (Some(vec![SEQUENCE_CANCEL]), None),
            None => (None, None),
        }
    }
}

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

    /// Appends `data` and the reads already queued to `held`, up to the frame bound, without
    /// waiting for more.
    fn gather(&mut self, held: Option<Vec<u8>>, data: TerminalData) -> Batch {
        let mut bytes = match held {
            None => Vec::from(data.into_bytes()),
            Some(mut held) if held.len() + data.len() <= BATCH_BYTES_MAX => {
                held.extend_from_slice(data.as_bytes());
                held
            }
            Some(held) => {
                self.pending = Some(PtyOutput::Data(data));
                return Batch::Full(held);
            }
        };
        while bytes.len() < BATCH_BYTES_MAX {
            match self.receiver.try_recv() {
                Ok(PtyOutput::Data(next)) if bytes.len() + next.len() <= BATCH_BYTES_MAX => {
                    bytes.extend_from_slice(next.as_bytes());
                }
                Ok(next) => {
                    self.pending = Some(next);
                    return Batch::Full(bytes);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
        if bytes.len() < BATCH_BYTES_MAX {
            Batch::Open(bytes)
        } else {
            Batch::Full(bytes)
        }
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
    dropped_bytes: u64,
}

impl OutputStatistics {
    const fn new(session: String) -> Self {
        Self {
            session,
            output_bytes: 0,
            frame_bytes: 0,
            compressed_frames: 0,
            raw_frames: 0,
            control_frames: 0,
            batch_bytes_max: 0,
            dropped_bytes: 0,
        }
    }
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
            dropped_bytes = self.dropped_bytes,
            "terminal output traffic"
        );
    }
}

/// Resolves at `release_at`, or never without held output.
async fn held_output_due(release_at: Option<Instant>) {
    match release_at {
        Some(release_at) => tokio::time::sleep_until(release_at).await,
        None => std::future::pending().await,
    }
}

/// What the output task writes and when.
pub(super) struct OutputPolicy {
    resize_notifications: bool,
    cadence: Option<TerminalOutputCadence>,
    /// When the peer last sent input, which releases held output under a cadence.
    input_last_at: watch::Receiver<Option<Instant>>,
    gate: watch::Receiver<OutputGate>,
}

impl OutputPolicy {
    /// The policy, and the sender the bridge records the peer's input in.
    pub(super) fn new(
        cadence: Option<TerminalOutputCadence>,
        gate: watch::Receiver<OutputGate>,
        resize_notifications: bool,
    ) -> (watch::Sender<Option<Instant>>, Self) {
        let (input_last_at, receiver) = watch::channel(None);
        (
            input_last_at,
            Self {
                cadence,
                resize_notifications,
                input_last_at: receiver,
                gate,
            },
        )
    }

    fn drops_output(&self) -> bool {
        *self.gate.borrow() == OutputGate::Dropping
    }
}

/// Control frames precede queued output. Coalescing drains available reads, and only a cadence
/// holds output for a timer, which neither keystrokes' echo nor output after a quiet period waits
/// for. Output read while the gate drops it, held output included, never goes out; the first
/// output after it starts with CAN.
pub(super) async fn forward_output(
    pty_output: Receiver<PtyOutput>,
    mut control: Receiver<TerminalServerFrame>,
    mut writer: StreamWriter,
    stop: CancellationToken,
    mut frame_encoder: TerminalServerFrameEncoder,
    session: String,
    policy: OutputPolicy,
) -> Option<StreamWriter> {
    let mut output = OutputQueue {
        receiver: pty_output,
        pending: None,
    };
    let mut pacing = OutputPacing::new(policy.cadence);
    let mut unwritten = UnwrittenOutput::default();
    let mut statistics = OutputStatistics::new(session);
    loop {
        let frame = tokio::select! {
            biased;
            () = stop.cancelled() => return Some(writer),
            _ = writer.get_mut().stream_mut().stopped() => return None,
            Some(frame) = control.recv() => frame,
            () = held_output_due(unwritten.release_at()) => {
                if policy.drops_output() {
                    statistics.dropped_bytes += unwritten.drop_output(0);
                    continue;
                }
                let held = unwritten.held.take()?;
                TerminalServerFrame::Output(TerminalData::try_new(held.bytes).ok()?)
            }
            next = output.next() => match next {
                Some(PtyOutput::Data(data)) => {
                    if policy.drops_output() {
                        statistics.dropped_bytes += unwritten.drop_output(data.len());
                        continue;
                    }
                    let (prefix, release_at) = unwritten.take_prefix();
                    let bytes = match output.gather(prefix, data) {
                        Batch::Full(bytes) => bytes,
                        Batch::Open(bytes) => {
                            let input_last_at = *policy.input_last_at.borrow();
                            match pacing.release(Instant::now(), input_last_at) {
                                OutputRelease::Now => bytes,
                                OutputRelease::At(due) => {
                                    unwritten.held = Some(HeldOutput {
                                        bytes,
                                        release_at: release_at.unwrap_or(due),
                                    });
                                    continue;
                                }
                            }
                        }
                    };
                    TerminalServerFrame::Output(TerminalData::try_new(bytes).ok()?)
                }
                Some(PtyOutput::Resize(size)) => {
                    if !policy.resize_notifications || policy.drops_output() {
                        continue;
                    }
                    // A paced frame still belongs to the old grid.
                    if let Some(held) = unwritten.held.take() {
                        output.pending = Some(PtyOutput::Resize(size));
                        TerminalServerFrame::Output(TerminalData::try_new(held.bytes).ok()?)
                    } else {
                        TerminalServerFrame::Resize(size)
                    }
                }
                Some(PtyOutput::Failed) => return None,
                None => break,
            },
        };
        if let TerminalServerFrame::Output(data) = &frame {
            pacing.record_output(Instant::now());
            statistics.output_bytes += data.len() as u64;
            statistics.batch_bytes_max = statistics.batch_bytes_max.max(data.len());
        } else {
            statistics.control_frames += 1;
        }
        let encoded = match frame_encoder.encode(&frame) {
            Ok(encoded) => encoded,
            Err(error) => {
                tracing::error!(session = %statistics.session, %error, "terminal frame encoding failed");
                return None;
            }
        };
        statistics.compressed_frames += u64::from(encoded.compressed);
        statistics.raw_frames += u64::from(!encoded.compressed);
        statistics.frame_bytes += encoded.bytes.len() as u64 + 4;
        tokio::select! {
            () = stop.cancelled() => return Some(writer),
            sent = writer.send(encoded.bytes) => { if sent.is_err() { return None; } }
        }
    }
    let _ = tokio::time::timeout(Duration::from_millis(limits::CLOSE_GRACE_MS), async {
        if let Some(held) = unwritten.held
            && let Ok(data) = TerminalData::try_new(held.bytes)
            && let Ok(last) = frame_encoder.encode(&TerminalServerFrame::Output(data))
        {
            writer.send(last.bytes).await?;
        }
        if let Ok(ended) = frame_encoder.encode(&TerminalServerFrame::Ended) {
            writer.send(ended.bytes).await?;
        }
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

        let Batch::Open(batch) = queue.gather(None, first) else {
            panic!("a lone read fills no batch");
        };

        assert_eq!(batch, [1; 8192]);
        assert_eq!(batch.as_ptr(), pointer);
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

            assert!(matches!(
                queue.gather(None, first),
                Batch::Open(batch) if batch == b"firstsecond"
            ));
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
        let Batch::Full(batch) = queue.gather(None, first) else {
            panic!("an overflowing read fills the batch");
        };
        assert_eq!(
            batch,
            (1..=4)
                .flat_map(|byte| vec![byte; 8000])
                .collect::<Vec<_>>()
        );
        let Some(PtyOutput::Data(last)) = queue.next().await else {
            panic!("missing last output");
        };
        assert!(matches!(
            queue.gather(None, last),
            Batch::Open(batch) if batch == [5; 8000]
        ));
        assert!(queue.next().await.is_none());
    }

    #[tokio::test]
    async fn held_output_takes_reads_up_to_the_frame_bound() {
        let (_sender, receiver) = tokio::sync::mpsc::channel(1);
        let mut queue = OutputQueue {
            receiver,
            pending: None,
        };
        let read = |byte| TerminalData::try_new(vec![byte; 16 * 1024]).unwrap();

        let Batch::Open(held) = queue.gather(Some(b"spin".to_vec()), read(1)) else {
            panic!("a read that fits leaves the batch open");
        };
        assert_eq!(held.len(), 4 + 16 * 1024);
        let Batch::Full(full) = queue.gather(Some(held.clone()), read(2)) else {
            panic!("a read that does not fit fills the batch");
        };
        assert_eq!(full, held);
        let Some(PtyOutput::Data(kept)) = queue.next().await else {
            panic!("the read that did not fit stays queued");
        };
        assert_eq!(kept, read(2));
    }
}
