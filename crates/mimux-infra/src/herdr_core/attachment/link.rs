//! A long-lived `hc connect` in herdr-core's framed mode, which one attachment keeps for its
//! whole life: calls on the control channel, and the frames of the attach streams it opens,
//! which a reader thread hands to the attachment and credits once taken.

use std::{
    collections::HashMap,
    io::{BufRead as _, BufReader, Read, Write as _},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_models::terminal::dimensions::TerminalDimensions;
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{
    HerdrCore,
    connection::{request, result},
    frame::{FRAME_HEADER_BYTES, FrameChannel, FrameHeader, FrameKind, encode_frame},
};
use crate::multiplexer::driver::MultiplexerDriver as _;

/// Bounds the wait for a reply, which includes `hc connect` starting the core.
const CALL_WAIT: Duration = Duration::from_secs(5);
/// Bounds how long a closing link gets to end on its own before it is killed.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
const CLOSE_POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Bounds the hello reply, the one line before framed mode.
const HELLO_LINE_BYTES_MAX: u64 = 64 * 1024;

/// Receives the frames of the streams a link opened, on its reader thread.
pub(super) trait LinkStreams: Send + Sync {
    /// Takes bytes of stream `channel`; the link credits them once this returns, so a receiver
    /// that waits holds back the core.
    fn data(&self, channel: FrameChannel, bytes: Vec<u8>);
    fn resized(&self, channel: FrameChannel, dimensions: TerminalDimensions);
    /// The core closed stream `channel`.
    fn closed(&self, channel: FrameChannel, end: StreamEnd);
    /// The link ended before [`CoreLink::close`]: `hc connect` exited, as when the core stops
    /// or restarts, or herdr-core broke its protocol.
    fn lost(&self);
}

/// Why the core closed a stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum StreamEnd {
    /// Its terminal finished, for a reason such as `exited` or `killed`.
    Finished { reason: String },
    /// Its terminal lost its program and lives on, waiting for a new shell.
    Interrupted { reason: String },
    /// The core gave no reason, as when it answers the viewer's own close.
    Unexplained,
}

impl StreamEnd {
    fn decode(payload: &[u8]) -> Self {
        /// The reason the core closes a stream with, as its terminal record holds it.
        #[derive(Deserialize)]
        struct CloseReason {
            reason: String,
            /// Null while the terminal lives on.
            finished_ms: Option<u64>,
        }
        match serde_json::from_slice::<CloseReason>(payload) {
            Ok(CloseReason {
                reason,
                finished_ms: Some(_),
            }) => Self::Finished { reason },
            Ok(CloseReason {
                reason,
                finished_ms: None,
            }) => Self::Interrupted { reason },
            Err(_) => Self::Unexplained,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum CallError {
    #[error("{0}")]
    Refused(String),
    #[error("the link to herdr-core ended or did not answer in time")]
    Lost,
}

/// Runs on the link's reader with a call's result, before the reader reads the frames after
/// it, such as the first paint of the stream an attach opened.
pub(super) type ResultHook = Box<dyn FnOnce(&Value) + Send>;

struct PendingCall {
    reply: SyncSender<Result<Value, String>>,
    on_result: Option<ResultHook>,
}

#[derive(Default)]
struct Calls {
    next_id: u64,
    pending: HashMap<u64, PendingCall>,
    /// Set once the reader ended; later calls fail at once.
    ended: bool,
}

pub(super) struct CoreLink {
    child: Mutex<Child>,
    /// None once the link closes.
    input: Mutex<Option<ChildStdin>>,
    calls: Mutex<Calls>,
    streams: OnceLock<Weak<dyn LinkStreams>>,
    reader: Mutex<Option<JoinHandle<()>>>,
    closing: AtomicBool,
    takes_automatic_input: AtomicBool,
    resize_notifications: AtomicBool,
}

impl CoreLink {
    /// Starts `hc connect`, which starts the core when none runs, and switches it to framed
    /// mode.
    ///
    /// Returns an error when hc does not start or the core does not switch in time.
    pub(super) fn open(driver: &HerdrCore) -> anyhow::Result<Arc<Self>> {
        let mut child = driver
            .command(None)
            .arg("connect")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting hc connect")?;
        let input = child.stdin.take().context("hc connect has no input")?;
        let output = child.stdout.take().context("hc connect has no output")?;
        let link = Arc::new(Self {
            child: Mutex::new(child),
            input: Mutex::new(Some(input)),
            calls: Mutex::new(Calls::default()),
            streams: OnceLock::new(),
            reader: Mutex::new(None),
            closing: AtomicBool::new(false),
            takes_automatic_input: AtomicBool::new(false),
            resize_notifications: AtomicBool::new(false),
        });
        let hello = link.hello(output);
        match hello {
            Ok(hello) => {
                let features = hello["features"].as_array().map_or(&[][..], Vec::as_slice);
                link.takes_automatic_input.store(
                    features.iter().any(|feature| feature == "automatic_input"),
                    Ordering::Relaxed,
                );
                link.resize_notifications.store(
                    features
                        .iter()
                        .any(|feature| feature == "resize_notifications"),
                    Ordering::Relaxed,
                );
                Ok(link)
            }
            Err(error) => {
                link.close();
                Err(error)
            }
        }
    }

    /// Hands the frames of the streams this link opens to `streams` from here on.
    pub(super) fn serve(&self, streams: Weak<dyn LinkStreams>) {
        let _ = self.streams.set(streams);
    }

    pub(super) fn resize_notifications(&self) -> bool {
        self.resize_notifications.load(Ordering::Relaxed)
    }

    /// Whether the core takes automatic input, which a stream may also need to confirm.
    pub(super) fn takes_automatic_input(&self) -> bool {
        self.takes_automatic_input.load(Ordering::Relaxed)
    }

    fn hello(self: &Arc<Self>, output: ChildStdout) -> anyhow::Result<Value> {
        let (id, reply) = self
            .register(None)
            .context("the link ended before its hello")?;
        // The connection reads lines until the hello's reply switches it to frames.
        self.write(
            &[
                request(id, "hello", &json!({ "framed": true })).as_slice(),
                b"\n",
            ]
            .concat(),
        )
        .context("greeting herdr-core")?;
        let reader_link = Arc::clone(self);
        let reader = std::thread::Builder::new()
            .name("herdr-core link".to_owned())
            .spawn(move || reader_link.read(BufReader::new(output)))?;
        *lock(&self.reader) = Some(reader);
        let hello = self
            .wait(id, &reply)
            .map_err(anyhow::Error::from)
            .context("greeting herdr-core")?;
        anyhow::ensure!(
            hello["framed"] == true,
            "herdr-core did not switch the connection to frames"
        );
        Ok(hello)
    }

    /// Calls the API's `method` and returns its result, running `on_result` on the reader as
    /// it reads the result.
    ///
    /// A call that the core does not answer in time ends the link, so its late answer cannot act.
    pub(super) fn call(
        &self,
        method: &str,
        params: &Value,
        on_result: Option<ResultHook>,
    ) -> Result<Value, CallError> {
        let (id, reply) = self.register(on_result).ok_or(CallError::Lost)?;
        if self
            .send(
                FrameChannel::CONTROL,
                FrameKind::Data,
                &request(id, method, params),
            )
            .is_err()
        {
            lock(&self.calls).pending.remove(&id);
            return Err(CallError::Lost);
        }
        self.wait(id, &reply)
    }

    fn register(
        &self,
        on_result: Option<ResultHook>,
    ) -> Option<(u64, std::sync::mpsc::Receiver<Result<Value, String>>)> {
        let mut calls = lock(&self.calls);
        if calls.ended {
            return None;
        }
        calls.next_id += 1;
        let id = calls.next_id;
        let (reply, receiver) = sync_channel(1);
        calls.pending.insert(id, PendingCall { reply, on_result });
        Some((id, receiver))
    }

    fn wait(
        &self,
        id: u64,
        reply: &std::sync::mpsc::Receiver<Result<Value, String>>,
    ) -> Result<Value, CallError> {
        match reply.recv_timeout(CALL_WAIT) {
            Ok(Ok(result)) => Ok(result),
            Ok(Err(refusal)) => Err(CallError::Refused(refusal)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(CallError::Lost),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.calls).pending.remove(&id);
                tracing::warn!("herdr-core did not answer in time; ending its link");
                self.kill();
                Err(CallError::Lost)
            }
        }
    }

    /// Sends one frame.
    ///
    /// Returns an error once the link closed or `hc connect` stopped reading.
    pub(super) fn send(
        &self,
        channel: FrameChannel,
        kind: FrameKind,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        self.write(&encode_frame(channel, kind, payload)?)
    }

    fn write(&self, bytes: &[u8]) -> anyhow::Result<()> {
        let mut input = lock(&self.input);
        let input = input.as_mut().context("the link to herdr-core closed")?;
        input.write_all(bytes)?;
        Ok(())
    }

    /// Reads the hello's reply line, then frames until the link ends.
    fn read(&self, mut output: BufReader<ChildStdout>) {
        let mut line = Vec::new();
        let greeted = output
            .by_ref()
            .take(HELLO_LINE_BYTES_MAX)
            .read_until(b'\n', &mut line)
            .is_ok_and(|_| line.ends_with(b"\n"));
        if greeted {
            self.answer(&line);
            while let Some((header, payload)) = read_frame(&mut output) {
                self.dispatch(header, payload);
            }
        }
        {
            let mut calls = lock(&self.calls);
            calls.ended = true;
            calls.pending.clear();
        }
        if !self.closing.load(Ordering::SeqCst)
            && let Some(streams) = self.streams()
        {
            streams.lost();
        }
    }

    fn dispatch(&self, header: FrameHeader, payload: Vec<u8>) {
        if header.channel == FrameChannel::CONTROL {
            if header.kind == FrameKind::Data {
                self.answer(&payload);
            }
            return;
        }
        let Some(streams) = self.streams() else {
            return;
        };
        match header.kind {
            FrameKind::Data => {
                let Ok(credit) = u32::try_from(payload.len()) else {
                    return;
                };
                streams.data(header.channel, payload);
                // A link that closed meanwhile has no stream left to credit.
                let _ = self.send(header.channel, FrameKind::Credit, &credit.to_le_bytes());
            }
            FrameKind::Resize => {
                if let [a, b, c, d] = *payload.as_slice()
                    && let Ok(size) = TerminalDimensions::try_new(
                        u16::from_le_bytes([a, b]).into(),
                        u16::from_le_bytes([c, d]).into(),
                    )
                    && size.fits_renderer()
                {
                    streams.resized(header.channel, size);
                } else {
                    streams.lost();
                }
            }
            FrameKind::Close => streams.closed(header.channel, StreamEnd::decode(&payload)),
            _ => {}
        }
    }

    /// Hands a reply to its call; notifications and replies to calls that gave up are dropped.
    fn answer(&self, message: &[u8]) {
        let Ok(message) = serde_json::from_slice::<Value>(message) else {
            return;
        };
        let Some(id) = message["id"].as_u64() else {
            return;
        };
        let Some(call) = lock(&self.calls).pending.remove(&id) else {
            return;
        };
        let answer = result(&message, id)
            .cloned()
            .map_err(|refusal| format!("{refusal:#}"));
        if let (Ok(result), Some(on_result)) = (&answer, call.on_result) {
            on_result(result);
        }
        let _ = call.reply.send(answer);
    }

    fn streams(&self) -> Option<Arc<dyn LinkStreams>> {
        self.streams.get().and_then(Weak::upgrade)
    }

    fn kill(&self) {
        let _ = lock(&self.child).kill();
    }

    /// Ends the link: closes its input, which detaches its streams, gives `hc connect` a moment
    /// to exit, kills it otherwise, and waits for the reader.
    pub(super) fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        // A writer blocked on a full pipe holds the input until the kill below fails its write.
        match self.input.try_lock() {
            Ok(mut input) => drop(input.take()),
            Err(std::sync::TryLockError::Poisoned(input)) => drop(input.into_inner().take()),
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
        {
            let mut child = lock(&self.child);
            let deadline = Instant::now() + CLOSE_WAIT;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                std::thread::sleep(CLOSE_POLL_INTERVAL);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let reader = lock(&self.reader).take();
        if let Some(reader) = reader {
            let _ = reader.join();
        }
    }
}

fn read_frame(output: &mut impl Read) -> Option<(FrameHeader, Vec<u8>)> {
    let mut header = [0; FRAME_HEADER_BYTES];
    output.read_exact(&mut header).ok()?;
    let header = FrameHeader::decode(header)
        .map_err(|error| {
            tracing::warn!(error = format!("{error:#}"), "herdr-core broke its framing");
        })
        .ok()?;
    let mut payload = vec![0; header.payload_bytes];
    output.read_exact(&mut payload).ok()?;
    Some((header, payload))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::StreamEnd;

    #[test]
    fn a_close_tells_a_finished_terminal_from_one_waiting_for_a_new_shell() {
        assert_eq!(
            StreamEnd::decode(
                br#"{"reason":"exited","exit_code":0,"signal":null,"finished_ms":17}"#
            ),
            StreamEnd::Finished {
                reason: "exited".to_owned()
            }
        );
        assert_eq!(
            StreamEnd::decode(
                br#"{"reason":"signaled","exit_code":null,"signal":9,"finished_ms":null}"#
            ),
            StreamEnd::Interrupted {
                reason: "signaled".to_owned()
            }
        );
        assert_eq!(StreamEnd::decode(b""), StreamEnd::Unexplained);
    }
}
