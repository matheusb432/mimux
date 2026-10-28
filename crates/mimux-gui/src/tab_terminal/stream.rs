//! The stream task: attaches a tab terminal to its server stream, pumps bytes both ways, and
//! reattaches after transport losses as [`Reattachment`] decides.

use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_client::{
    MimuxClient, RpcError, request,
    streaming::{ClientStream, StreamConnection, StreamError},
};
use mimux_models::{HostSession, RecentFiles, connections::ConnectionOrigin};
use mimux_wire::{
    pb,
    terminal::{
        DecodeTerminalFrameError, TerminalBandwidthMode, TerminalClientFrame, TerminalData,
        TerminalDimensions, TerminalHello, TerminalRejection, TerminalServerFrame,
        TerminalStreamState, TerminalTarget, TerminalVisibility, decode_terminal_server_frame,
        encode_terminal_client_frame, encode_terminal_hello,
    },
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::{
    AttachmentState,
    reattachment::{AttachmentEnd, Finish, NextStep, Reattachment},
    replace_if_changed,
    terminal_thread::EngineInput,
};

/// Bounds the server's answer to an opened terminal stream, which includes starting `ssh` for a
/// session on another host.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Bounds one frame send; a peer that stops reading for this long counts as lost.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);

/// Opens terminal streams through an authenticated client supplied by the composition root.
#[derive(Clone)]
pub struct TerminalStreamConnector {
    client: MimuxClient,
    origin: ConnectionOrigin,
}

impl TerminalStreamConnector {
    /// `origin` is the server origin the stream transport presents, such as
    /// `http://127.0.0.1:<port>` for the local server.
    #[must_use]
    pub fn new(client: MimuxClient, origin: ConnectionOrigin) -> Self {
        Self { client, origin }
    }

    async fn open(&self, hello: &TerminalHello) -> Result<OpenedStream, AttachError> {
        let bootstrap = self
            .client
            .connections()
            .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        let connection = StreamConnection::connect(bootstrap, self.origin.as_str()).await?;
        let stream = connection
            .open(pb::stream_open::Request::Terminal(encode_terminal_hello(
                hello,
            )))
            .await?;
        Ok(OpenedStream { connection, stream })
    }
}

struct OpenedStream {
    connection: StreamConnection,
    stream: ClientStream,
}

/// Why an attachment's transport failed; the tab terminal reattaches after any of these.
#[derive(Debug, thiserror::Error)]
pub enum AttachError {
    #[error("requesting a stream connection: {0}")]
    Bootstrap(#[from] RpcError),
    #[error(transparent)]
    Stream(#[from] StreamError),
    #[error("the terminal did not answer its handshake in time")]
    HandshakeTimeout,
    #[error("the terminal stream closed without ending the session")]
    Closed,
    #[error("terminal stream I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("the terminal sent an invalid frame: {0}")]
    Decode(#[from] DecodeTerminalFrameError),
    #[error("the terminal repeated its handshake")]
    RepeatedHandshake,
    #[error("the terminal answered with an unexpected frame instead of its handshake")]
    UnexpectedHandshake,
    #[error("sending to the terminal timed out")]
    SendTimeout,
}

/// The stream task's ends of the tab terminal's channels.
pub(super) struct StreamChannels {
    pub(super) output: mpsc::Sender<EngineInput>,
    pub(super) input: mpsc::Receiver<TerminalData>,
    pub(super) replies: mpsc::Receiver<TerminalData>,
    pub(super) dimensions: watch::Receiver<TerminalDimensions>,
    pub(super) visibility: watch::Receiver<TerminalVisibility>,
    pub(super) retry: watch::Receiver<()>,
    pub(super) close: CancellationToken,
    pub(super) attachment: watch::Sender<AttachmentState>,
    pub(super) recent_files: watch::Sender<RecentFiles>,
}

type Attempt = AttachmentEnd<AttachError>;

/// Attaches and reattaches until the session ends, the server rejects it, the owner closes the
/// tab terminal, or the terminal thread stops.
pub(super) async fn run(
    connector: TerminalStreamConnector,
    target: HostSession,
    channels: &mut StreamChannels,
) -> Finish {
    let mut reattachment = Reattachment::for_target(&target);
    loop {
        channels
            .attachment
            .send_replace(AttachmentState::Connecting);
        let end = channels.attach(&connector, &target).await;
        match reattachment.after(end) {
            NextStep::Finish(finish) => return finish,
            NextStep::Reattach { delay, cause } => {
                tracing::info!(session = %target, error = %cause, ?delay, "terminal attachment lost");
                let retry_at = Instant::now() + delay;
                channels
                    .attachment
                    .send_replace(AttachmentState::Disconnected {
                        cause: Arc::new(cause),
                        retry_at: retry_at.into_std(),
                    });
                if let Some(finish) = channels.wait_to_reattach(retry_at).await {
                    return finish;
                }
            }
        }
    }
}

impl StreamChannels {
    async fn attach(
        &mut self,
        connector: &TerminalStreamConnector,
        target: &HostSession,
    ) -> Attempt {
        let hello = TerminalHello {
            target: TerminalTarget::Named(target.clone()),
            dimensions: *self.dimensions.borrow_and_update(),
            bandwidth_mode: TerminalBandwidthMode::Standard,
            visibility: *self.visibility.borrow_and_update(),
        };
        let opened = tokio::select! {
            biased;
            () = self.close.cancelled() => return AttachmentEnd::CloseRequested,
            () = self.output.closed() => return AttachmentEnd::TerminalStopped,
            opened = open_attachment(connector, &hello) => opened,
        };
        let (opened, stream_state) = match opened {
            Ok(Handshake::Accepted {
                opened,
                stream_state,
            }) => (opened, stream_state),
            Ok(Handshake::Rejected(rejection)) => return AttachmentEnd::Rejected(rejection),
            Err(cause) => {
                return AttachmentEnd::Lost {
                    attached_for: None,
                    cause,
                };
            }
        };
        let OpenedStream {
            connection,
            mut stream,
        } = opened;
        self.discard_queued_input();
        self.attachment.send_replace(AttachmentState::Attached);
        let mut attached = Attached {
            dimensions: hello.dimensions,
            visibility: hello.visibility,
            pending: (stream_state == TerminalStreamState::Fresh).then_some(EngineInput::Reset),
            started: Instant::now(),
        };
        let end = self.pump(&mut stream, &mut attached).await;
        connection.close().await;
        end
    }

    /// Input typed before this attachment's handshake must not reach the new session.
    fn discard_queued_input(&mut self) {
        while self.input.try_recv().is_ok() {}
        while self.replies.try_recv().is_ok() {}
    }

    async fn pump(&mut self, stream: &mut ClientStream, attached: &mut Attached) -> Attempt {
        let mut dimensions_open = true;
        let mut visibility_open = true;
        loop {
            let outgoing = tokio::select! {
                biased;
                () = self.close.cancelled() => return AttachmentEnd::CloseRequested,
                () = self.output.closed() => return AttachmentEnd::TerminalStopped,
                permit = self.output.reserve(), if attached.pending.is_some() => {
                    let (Ok(permit), Some(input)) = (permit, attached.pending.take()) else {
                        return AttachmentEnd::TerminalStopped;
                    };
                    permit.send(input);
                    continue;
                }
                frame = stream.next(), if attached.pending.is_none() => {
                    match receive(frame) {
                        Ok(Received::Output(data)) => attached.pending = Some(EngineInput::Output(data)),
                        Ok(Received::RecentFiles(files)) => {
                            self.recent_files.send_if_modified(|current| replace_if_changed(current, files));
                        }
                        Ok(Received::Ignored) => {}
                        Ok(Received::Ended) => return AttachmentEnd::SessionEnded,
                        Ok(Received::Rejected(rejection)) => return AttachmentEnd::Rejected(rejection),
                        Err(cause) => return attached.lost(cause),
                    }
                    continue;
                }
                Some(data) = self.input.recv() => TerminalClientFrame::Input(data),
                Some(data) = self.replies.recv() => TerminalClientFrame::Input(data),
                changed = self.dimensions.changed(), if dimensions_open => {
                    if changed.is_err() {
                        dimensions_open = false;
                        continue;
                    }
                    let dimensions = *self.dimensions.borrow_and_update();
                    if dimensions == attached.dimensions {
                        continue;
                    }
                    attached.dimensions = dimensions;
                    TerminalClientFrame::Resize(dimensions)
                }
                changed = self.visibility.changed(), if visibility_open => {
                    if changed.is_err() {
                        visibility_open = false;
                        continue;
                    }
                    let visibility = *self.visibility.borrow_and_update();
                    if visibility == attached.visibility {
                        continue;
                    }
                    attached.visibility = visibility;
                    TerminalClientFrame::Visibility(visibility)
                }
            };
            let encoded = Bytes::from(encode_terminal_client_frame(&outgoing));
            match tokio::time::timeout(SEND_TIMEOUT, stream.send(encoded)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return attached.lost(AttachError::Io(error)),
                Err(_) => return attached.lost(AttachError::SendTimeout),
            }
        }
    }

    /// Waits until `retry_at` or an explicit retry, discarding input meanwhile; returns a finish
    /// when the tab terminal closes or its terminal thread stops first.
    async fn wait_to_reattach(&mut self, retry_at: Instant) -> Option<Finish> {
        self.retry.borrow_and_update();
        let mut retry_open = true;
        let delay = tokio::time::sleep_until(retry_at);
        tokio::pin!(delay);
        loop {
            tokio::select! {
                biased;
                () = self.close.cancelled() => return Some(Finish::Closed),
                () = self.output.closed() => return Some(Finish::TerminalStopped),
                () = &mut delay => return None,
                changed = self.retry.changed(), if retry_open => {
                    if changed.is_ok() {
                        return None;
                    }
                    retry_open = false;
                }
                Some(_) = self.input.recv() => {}
                Some(_) = self.replies.recv() => {}
            }
        }
    }
}

/// The state of one attachment after its handshake.
struct Attached {
    dimensions: TerminalDimensions,
    visibility: TerminalVisibility,
    /// Stream input waiting for room in the engine's queue; the stream is not read meanwhile, so
    /// a slow engine backpressures the server.
    pending: Option<EngineInput>,
    started: Instant,
}

impl Attached {
    fn lost(&self, cause: AttachError) -> Attempt {
        AttachmentEnd::Lost {
            attached_for: Some(self.started.elapsed()),
            cause,
        }
    }
}

enum Handshake {
    Accepted {
        opened: OpenedStream,
        stream_state: TerminalStreamState,
    },
    Rejected(TerminalRejection),
}

async fn open_attachment(
    connector: &TerminalStreamConnector,
    hello: &TerminalHello,
) -> Result<Handshake, AttachError> {
    let mut opened = connector.open(hello).await?;
    let frame = tokio::time::timeout(HANDSHAKE_TIMEOUT, opened.stream.next())
        .await
        .map_err(|_| AttachError::HandshakeTimeout)?
        .ok_or(AttachError::Closed)??;
    match decode_terminal_server_frame(frame)? {
        TerminalServerFrame::Hello { stream_state, .. } => Ok(Handshake::Accepted {
            opened,
            stream_state,
        }),
        TerminalServerFrame::Rejected { error } => {
            opened.connection.close().await;
            Ok(Handshake::Rejected(error))
        }
        _ => {
            opened.connection.close().await;
            Err(AttachError::UnexpectedHandshake)
        }
    }
}

enum Received {
    Output(TerminalData),
    /// The session's whole recent-file list, replacing the previous one.
    RecentFiles(RecentFiles),
    Ignored,
    Ended,
    Rejected(TerminalRejection),
}

fn receive(frame: Option<std::io::Result<Bytes>>) -> Result<Received, AttachError> {
    let frame = frame.ok_or(AttachError::Closed)??;
    Ok(match decode_terminal_server_frame(frame)? {
        TerminalServerFrame::Output(data) => Received::Output(data),
        TerminalServerFrame::RecentFiles(files) => Received::RecentFiles(files),
        TerminalServerFrame::Ended => Received::Ended,
        TerminalServerFrame::Rejected { error } => Received::Rejected(error),
        TerminalServerFrame::Hello { .. } => return Err(AttachError::RepeatedHandshake),
        // Resume probes and bandwidth changes are browser recovery features this client does not
        // request.
        TerminalServerFrame::ResumeProbeAck(_) | TerminalServerFrame::BandwidthMode(_) => {
            Received::Ignored
        }
    })
}
