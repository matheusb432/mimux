//! Terminals on configured hosts, which each host's own Mimux shows through
//! `mimux terminal relay` there, whichever lifecycle keeps its sessions. This server bridges each
//! as one of its own terminal sessions: its output, the terminal it shows, and its end.

use std::{
    io::Read,
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::Duration,
};

use bytes::Bytes;
use mimux_application::ports::{
    RemoteTerminalClient, TerminalClientError, TerminalCompanionControl, TerminalIo,
    TerminalSession, TerminalVisibilityControl,
};
use mimux_infra::ssh::{
    SshRemoteHosts, SshTerminalRelay, SshTerminalRelayEnd, SshTerminalRelayEndKind,
    SshTerminalRelayInput, SshTerminalRelayOutput,
};
use mimux_models::{
    HostSession, RemoteHost, RemoteHostFailureKind, SessionName,
    terminal::{
        AttachedTerminal, TerminalView, TerminalVisibility, dimensions::TerminalDimensions,
    },
};
use mimux_wire::{
    streaming::FRAME_BYTES_MAX,
    terminal::{
        TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData, TerminalHello,
        TerminalRejection, TerminalServerFrame, TerminalServerFrameDecoder, TerminalTarget,
        encode_terminal_client_frame, encode_terminal_hello,
    },
};
use prost::Message as _;
use tokio::sync::watch;

/// Bounds how long the host may take to connect and open its terminal: `ssh`'s own connection
/// timeout, then the host's Mimux attaching the session.
const HELLO_WAIT_MAX: Duration = Duration::from_secs(25);
/// Bounds output read ahead of the bridge, about a megabyte of full frames; a full queue stops
/// reading the relay, which backpressures the host.
const OUTPUT_QUEUE_DEPTH: usize = 16;
const INPUT_QUEUE_DEPTH: usize = 32;

/// Opens configured hosts' terminals through their own Mimux.
#[derive(Clone)]
pub(crate) struct RelayedTerminals {
    hosts: SshRemoteHosts,
}

impl RelayedTerminals {
    pub(crate) const fn new(hosts: SshRemoteHosts) -> Self {
        Self { hosts }
    }
}

impl RemoteTerminalClient for RelayedTerminals {
    fn open(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let (process, input, output) = self
            .hosts
            .relay_terminal(host)
            .map_err(TerminalClientError::Open)?;
        open(
            host, session, dimensions, visibility, process, input, output,
        )
        .map(|session| Box::new(session) as Box<dyn TerminalSession>)
    }
}

/// What the relay's reader passes to the bridge.
enum RelayedOutput {
    Data(Bytes),
    /// The session ended or the host's Mimux detached it.
    Ended,
}

/// Why a relay did not open: the host never answered, as `failure` says, or it answered and
/// could not open it.
enum RelayOpenFailure {
    HostUnreachable {
        failure: RemoteHostFailureKind,
        reason: String,
    },
    Failed(String),
}

impl RelayOpenFailure {
    fn explained(self, detail: &impl std::fmt::Display) -> Self {
        match self {
            Self::HostUnreachable { failure, reason } => Self::HostUnreachable {
                failure,
                reason: format!("{reason} ({detail})"),
            },
            Self::Failed(reason) => Self::Failed(format!("{reason} ({detail})")),
        }
    }
}

impl From<SshTerminalRelayEnd> for RelayOpenFailure {
    fn from(end: SshTerminalRelayEnd) -> Self {
        match end.kind() {
            SshTerminalRelayEndKind::HostUnreachable => Self::HostUnreachable {
                failure: end.failure(),
                reason: end.into_reason(),
            },
            SshTerminalRelayEndKind::HostEnded | SshTerminalRelayEndKind::Closed => {
                Self::Failed(end.into_reason())
            }
        }
    }
}

/// Sends the hello and waits for the host's own hello, so a failed connection opens no terminal:
/// a host that did not answer is reported as unreachable, and other failures as a failed open,
/// which its client retries.
fn open(
    host: &RemoteHost,
    session: &SessionName,
    dimensions: TerminalDimensions,
    visibility: TerminalVisibility,
    mut process: SshTerminalRelay,
    input: SshTerminalRelayInput,
    output: SshTerminalRelayOutput,
) -> Result<RelayedTerminal, TerminalClientError> {
    let input = Arc::new(Mutex::new(input));
    let hello = encode_terminal_hello(&TerminalHello {
        held_recent_files: None,
        target: TerminalTarget::Named(HostSession::local(session.clone())),
        dimensions,
        visibility,
        output_cadence: None,
    })
    .encode_to_vec();
    let (handshakes, handshake) = mpsc::sync_channel(1);
    let (data, received) = mpsc::sync_channel(OUTPUT_QUEUE_DEPTH);
    let (attached, attached_updates) = watch::channel(AttachedTerminal::Session);
    let failed = |process: SshTerminalRelay, failure: RelayOpenFailure| {
        process.shutdown();
        let attempt = format!("opening {session} on {host}");
        let error = match failure {
            RelayOpenFailure::HostUnreachable { failure, reason } => {
                tracing::debug!(%host, %session, %reason, "terminal relay did not open");
                TerminalClientError::HostUnreachable {
                    failure,
                    error: anyhow::anyhow!(reason).context(attempt),
                }
            }
            RelayOpenFailure::Failed(reason) => {
                tracing::debug!(%host, %session, %reason, "terminal relay did not open");
                TerminalClientError::Open(anyhow::anyhow!(reason).context(attempt))
            }
        };
        Err(error)
    };
    if let Err(error) = std::thread::Builder::new()
        .name(format!("relay-{host}"))
        .spawn(move || pump_output(output, &handshakes, &data, &attached))
    {
        return failed(
            process,
            RelayOpenFailure::Failed(format!("starting its reader failed: {error}")),
        );
    }
    if let Err(error) = write_frame(&input, &hello) {
        let failure = RelayOpenFailure::from(process.end()).explained(&error);
        return failed(process, failure);
    }
    match handshake.recv_timeout(HELLO_WAIT_MAX) {
        Ok(Ok(())) => {}
        Ok(Err(rejection)) => {
            return failed(process, RelayOpenFailure::Failed(describe(&rejection)));
        }
        // `ssh` gives up connecting well within the wait, so a relay still silent then reached the
        // host, whose Mimux sent nothing.
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return failed(
                process,
                RelayOpenFailure::HostUnreachable {
                    failure: RemoteHostFailureKind::MimuxSilent,
                    reason: format!("its Mimux sent no answer within {HELLO_WAIT_MAX:?}"),
                },
            );
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            let failure = RelayOpenFailure::from(process.end());
            return failed(process, failure);
        }
    }
    let (sender, inputs) = tokio::sync::mpsc::channel(INPUT_QUEUE_DEPTH);
    let pumped = Arc::clone(&input);
    if let Err(error) = std::thread::Builder::new()
        .name(format!("relay-input-{host}"))
        .spawn(move || pump_input(inputs, &pumped))
    {
        return failed(
            process,
            RelayOpenFailure::Failed(format!("starting its writer failed: {error}")),
        );
    }
    Ok(RelayedTerminal {
        process: Some(process),
        input,
        io: Some(TerminalIo::new(
            Box::new(RelayedOutputReader {
                received,
                pending: Bytes::new(),
                ended: false,
            }),
            sender,
        )),
        attached: attached_updates,
    })
}

fn describe(rejection: &TerminalRejection) -> String {
    match rejection {
        TerminalRejection::SessionNotFound { session_name } => {
            format!("the host has no session {session_name}")
        }
        TerminalRejection::SessionInspectionFailed => {
            "the host could not inspect its sessions".to_owned()
        }
        TerminalRejection::OpenFailed => "the host could not open the terminal".to_owned(),
        TerminalRejection::HostUnavailable(unavailable) => format!(
            "the host could not reach {}, where the session runs",
            unavailable.host()
        ),
    }
}

/// Reads the host's frames until the relay ends: its hello or rejection to `handshakes`, then
/// output and its end to `data`, and the terminal it shows to `attached`. Ending without
/// [`RelayedOutput::Ended`] means the relay was lost.
fn pump_output(
    mut output: SshTerminalRelayOutput,
    handshakes: &mpsc::SyncSender<Result<(), TerminalRejection>>,
    data: &mpsc::SyncSender<RelayedOutput>,
    attached: &watch::Sender<AttachedTerminal>,
) {
    let mut decoder = TerminalServerFrameDecoder::default();
    let mut greeted = false;
    loop {
        let frame = match output.read_frame(FRAME_BYTES_MAX) {
            Ok(Some(frame)) => frame,
            Ok(None) => return,
            Err(error) => {
                tracing::debug!(error = %error, "reading a terminal relay failed");
                return;
            }
        };
        let frame = match decoder.decode(frame.as_slice()) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(error = %error, "a terminal relay sent an invalid frame");
                return;
            }
        };
        match frame {
            TerminalServerFrame::Hello { .. } if !greeted => {
                greeted = true;
                if handshakes.send(Ok(())).is_err() {
                    return;
                }
            }
            TerminalServerFrame::Rejected { error } if !greeted => {
                let _ = handshakes.send(Err(error));
                return;
            }
            TerminalServerFrame::Hello { .. } | TerminalServerFrame::Rejected { .. } => return,
            _ if !greeted => return,
            TerminalServerFrame::Output(output) => {
                if data.send(RelayedOutput::Data(output.into_bytes())).is_err() {
                    return;
                }
            }
            TerminalServerFrame::Attached(terminal) => {
                attached.send_replace(terminal);
            }
            TerminalServerFrame::Ended => {
                let _ = data.send(RelayedOutput::Ended);
                return;
            }
            // Recent files name the host's paths, and this server answers its own resume probes.
            TerminalServerFrame::RecentFiles(_) | TerminalServerFrame::ResumeProbeAck(_) => {}
        }
    }
}

/// Writes input to the host until the bridge drops its sender or the relay stops reading.
fn pump_input(
    mut inputs: tokio::sync::mpsc::Receiver<Vec<u8>>,
    input: &Mutex<SshTerminalRelayInput>,
) {
    while let Some(bytes) = inputs.blocking_recv() {
        for chunk in bytes.chunks(TERMINAL_DATA_BYTES_MAX) {
            let Ok(data) = TerminalData::try_new(Bytes::copy_from_slice(chunk)) else {
                continue;
            };
            let frame = encode_terminal_client_frame(&TerminalClientFrame::Input(data));
            if write_frame(input, &frame).is_err() {
                return;
            }
        }
    }
}

fn write_frame(input: &Mutex<SshTerminalRelayInput>, frame: &[u8]) -> std::io::Result<()> {
    input
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .write_frame(frame)
}

/// The relay's output: the host's terminal bytes, ending at the host's `Ended` and failing when
/// the relay was lost, so the bridge closes without announcing an end and its client reattaches.
struct RelayedOutputReader {
    received: mpsc::Receiver<RelayedOutput>,
    pending: Bytes,
    ended: bool,
}

impl Read for RelayedOutputReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if !self.pending.is_empty() {
                let length = buffer.len().min(self.pending.len());
                buffer[..length].copy_from_slice(&self.pending.split_to(length));
                return Ok(length);
            }
            if self.ended {
                return Ok(0);
            }
            match self.received.recv() {
                Ok(RelayedOutput::Data(data)) => self.pending = data,
                Ok(RelayedOutput::Ended) => self.ended = true,
                Err(mpsc::RecvError) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionAborted,
                        "the terminal relay to the host ended",
                    ));
                }
            }
        }
    }
}

struct RelayedTerminal {
    process: Option<SshTerminalRelay>,
    input: Arc<Mutex<SshTerminalRelayInput>>,
    io: Option<TerminalIo>,
    attached: watch::Receiver<AttachedTerminal>,
}

impl TerminalSession for RelayedTerminal {
    fn take_io(&mut self) -> Option<TerminalIo> {
        self.io.take()
    }

    fn visibility_control(&self) -> Arc<dyn TerminalVisibilityControl> {
        Arc::new(RelayedVisibility {
            input: Arc::clone(&self.input),
        })
    }

    fn attached_terminal(&self) -> Option<watch::Receiver<AttachedTerminal>> {
        Some(self.attached.clone())
    }

    fn companion_control(&self) -> Option<Arc<dyn TerminalCompanionControl>> {
        Some(Arc::new(RelayedCompanions {
            input: Arc::clone(&self.input),
        }))
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        let frame = encode_terminal_client_frame(&TerminalClientFrame::Resize(dimensions));
        Ok(write_frame(&self.input, &frame)?)
    }

    fn shutdown(mut self: Box<Self>) {
        if let Some(process) = self.process.take() {
            process.shutdown();
        }
    }
}

/// Passes a viewer's show requests to the host's Mimux, whose own attachment shows the terminal
/// when it keeps companions and ignores them otherwise.
struct RelayedCompanions {
    input: Arc<Mutex<SshTerminalRelayInput>>,
}

impl TerminalCompanionControl for RelayedCompanions {
    fn show(&self, attached: AttachedTerminal) -> anyhow::Result<()> {
        let frame = encode_terminal_client_frame(&TerminalClientFrame::Show(attached));
        Ok(write_frame(&self.input, &frame)?)
    }
}

/// Passes a viewer's view to the host's Mimux, which applies it to its own attachment and
/// withholds its output when that attachment can repaint.
struct RelayedVisibility {
    input: Arc<Mutex<SshTerminalRelayInput>>,
}

impl TerminalVisibilityControl for RelayedVisibility {
    fn set_view(&self, view: TerminalView) -> anyhow::Result<()> {
        let frame = encode_terminal_client_frame(&TerminalClientFrame::Visibility(view));
        Ok(write_frame(&self.input, &frame)?)
    }
}
