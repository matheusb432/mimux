//! The stream task: attaches a tab terminal to its server stream, pumps bytes both ways, and
//! reattaches after transport losses as [`Reattachment`] decides. A tab on another host lets its
//! attachment go once hidden past [`HiddenGrace`]'s period, unless its connector's
//! [`HiddenRemoteStream`] keeps it attached, then reattaches only while shown; it reattaches only
//! while the server does not report its host unreachable.

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_client::{
    MimuxClient, RpcError, request,
    streaming::{ClientStream, StreamConnection, StreamError},
};
use mimux_models::{
    HostSession, RemoteHostSessions, RemoteHostUnavailable, connections::ConnectionOrigin,
};
use mimux_wire::{
    pb,
    terminal::{
        AttachedTerminal, DecodeTerminalFrameError, TerminalClientFrame, TerminalData,
        TerminalDimensions, TerminalHello, TerminalRejection, TerminalServerFrame,
        TerminalServerFrameDecoder, TerminalStreamState, TerminalTarget, TerminalVisibility,
        encode_terminal_client_frame, encode_terminal_hello,
    },
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::{
    AttachmentState, ControlClickOwner,
    attachment_timing::{AttachmentStep, AttachmentTiming},
    reattachment::{
        AttachmentEnd, Finish, HiddenGrace, HiddenRemoteStream, NextStep, Reattachment,
        host_answers_again, host_listing, host_may_answer,
    },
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
    /// The configured hosts the server last reported, which reattachments to them wait for.
    remote_hosts: watch::Receiver<Vec<RemoteHostSessions>>,
    hidden_remote: HiddenRemoteStream,
}

impl TerminalStreamConnector {
    /// `origin` is the server origin the stream transport presents, such as
    /// `http://127.0.0.1:<port>` for the local server.
    #[must_use]
    pub fn new(client: MimuxClient, origin: ConnectionOrigin) -> Self {
        // Without reports, which `with_remote_hosts` supplies, no host holds a reattachment back.
        let (_reports, remote_hosts) = watch::channel(Vec::new());
        Self {
            client,
            origin,
            remote_hosts,
            hidden_remote: HiddenRemoteStream::default(),
        }
    }

    /// Holds reattachments to a host back while `remote_hosts` reports it unreachable.
    #[must_use]
    pub fn with_remote_hosts(
        mut self,
        remote_hosts: watch::Receiver<Vec<RemoteHostSessions>>,
    ) -> Self {
        self.remote_hosts = remote_hosts;
        self
    }

    /// The client the streams' server answers through.
    #[must_use]
    pub const fn client(&self) -> &MimuxClient {
        &self.client
    }

    /// Whether hidden tabs on other hosts let their attachments go after the grace period.
    #[must_use]
    pub const fn with_hidden_remote_stream(mut self, hidden_remote: HiddenRemoteStream) -> Self {
        self.hidden_remote = hidden_remote;
        self
    }

    async fn open(
        &self,
        hello: &TerminalHello,
        timing: &mut AttachmentTiming,
    ) -> Result<OpenedStream, AttachError> {
        let bootstrap = self
            .client
            .connections()
            .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
            .await
            .map_err(RpcError::from)?
            .into_inner();
        timing.finish(AttachmentStep::Bootstrapped);
        let connection = StreamConnection::connect(bootstrap, self.origin.as_str()).await?;
        timing.finish(AttachmentStep::Connected);
        let stream = connection
            .open(pb::stream_open::Request::Terminal(encode_terminal_hello(
                hello,
            )))
            .await?;
        timing.finish(AttachmentStep::Opened);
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
    /// The server refused the attachment because the session's host is not answering.
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
}

impl From<RemoteHostUnavailable> for AttachError {
    fn from(unavailable: RemoteHostUnavailable) -> Self {
        Self::HostUnavailable(Box::new(unavailable))
    }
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
    /// The terminal the current attachment shows; each attachment starts on its session's own.
    pub(super) attached_terminal: watch::Sender<AttachedTerminal>,
    /// Who answers a plain Ctrl+click, as the latest attachment's multiplexer decides; it holds
    /// while the stream reattaches.
    pub(super) control_click: watch::Sender<ControlClickOwner>,
    /// When the stream first attached.
    pub(super) first_attached: Arc<OnceLock<std::time::Instant>>,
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
    let shown = *channels.visibility.borrow() == TerminalVisibility::Shown;
    let mut gate = ReattachGate {
        grace: HiddenGrace::new(
            &target,
            connector.hidden_remote,
            shown,
            Instant::now().into_std(),
        ),
        remote_hosts: connector.remote_hosts.clone(),
        remote_hosts_open: true,
    };
    loop {
        channels
            .attachment
            .send_replace(AttachmentState::Connecting);
        let end = channels.attach(&connector, &target, &mut gate.grace).await;
        match reattachment.after(end) {
            NextStep::Finish(finish) => return finish,
            NextStep::Resume => {
                tracing::debug!(session = %target, "hidden terminal detached");
                channels.attachment.send_replace(AttachmentState::Paused);
                let wait = ReattachWait {
                    retry_at: None,
                    refusal: None,
                };
                if let Some(finish) = channels
                    .wait_to_reattach(wait, &target, &mut gate, &mut reattachment)
                    .await
                {
                    return finish;
                }
            }
            NextStep::Reattach { delay, cause } => {
                tracing::info!(session = %target, error = %cause, ?delay, "terminal attachment lost");
                let retry_at = Instant::now() + delay;
                let wait = ReattachWait {
                    retry_at: Some(retry_at),
                    refusal: match &cause {
                        AttachError::HostUnavailable(unavailable) => {
                            Some(unavailable.as_ref().clone())
                        }
                        _ => None,
                    },
                };
                channels
                    .attachment
                    .send_replace(AttachmentState::Disconnected {
                        cause: Arc::new(cause),
                        retry_at: retry_at.into_std(),
                    });
                if let Some(finish) = channels
                    .wait_to_reattach(wait, &target, &mut gate, &mut reattachment)
                    .await
                {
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
        grace: &mut HiddenGrace,
    ) -> Attempt {
        let hello = TerminalHello {
            phone: false,
            resize_notifications: true,
            held_recent_files: None,
            target: TerminalTarget::Named(target.clone()),
            dimensions: *self.dimensions.borrow_and_update(),
            visibility: *self.visibility.borrow_and_update(),
            output_cadence: None,
        };
        grace.set_shown(
            hello.visibility == TerminalVisibility::Shown,
            Instant::now().into_std(),
        );
        let mut timing = AttachmentTiming::start();
        let opened = {
            let open = open_attachment(connector, &hello, &mut timing);
            tokio::pin!(open);
            // Discarding input during the handshake, as `discard_queued_input` would after it,
            // keeps the terminal thread from waiting for room in its queue.
            loop {
                tokio::select! {
                    biased;
                    () = self.close.cancelled() => return AttachmentEnd::CloseRequested,
                    () = self.output.closed() => return AttachmentEnd::TerminalStopped,
                    opened = &mut open => break opened,
                    Some(_) = self.input.recv() => {}
                    Some(_) = self.replies.recv() => {}
                }
            }
        };
        let (opened, stream_state, decoder) = match opened {
            Ok(Handshake::Accepted {
                opened,
                stream_state,
                control_click,
                decoder,
            }) => {
                self.control_click.send_if_modified(|owner| {
                    std::mem::replace(owner, control_click) != control_click
                });
                (opened, stream_state, decoder)
            }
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
        self.first_attached.get_or_init(std::time::Instant::now);
        self.attachment.send_replace(AttachmentState::Attached);
        let mut attached = Attached {
            dimensions: hello.dimensions,
            visibility: hello.visibility,
            pending: (stream_state == TerminalStreamState::Fresh).then_some(EngineInput::Reset),
            started: Instant::now(),
            decoder,
            timing: Some(timing),
        };
        let end = self.pump(&mut stream, &mut attached, target, grace).await;
        self.show_attached_terminal(AttachedTerminal::Session);
        connection.close().await;
        end
    }

    fn show_attached_terminal(&self, attached: AttachedTerminal) {
        self.attached_terminal
            .send_if_modified(|shown| std::mem::replace(shown, attached) != attached);
    }

    /// Input typed before this attachment's handshake must not reach the new session.
    fn discard_queued_input(&mut self) {
        while self.input.try_recv().is_ok() {}
        while self.replies.try_recv().is_ok() {}
    }

    async fn pump(
        &mut self,
        stream: &mut ClientStream,
        attached: &mut Attached,
        target: &HostSession,
        grace: &mut HiddenGrace,
    ) -> Attempt {
        let mut dimensions_open = true;
        let mut visibility_open = true;
        loop {
            let outgoing = tokio::select! {
                biased;
                () = self.close.cancelled() => return AttachmentEnd::CloseRequested,
                () = self.output.closed() => return AttachmentEnd::TerminalStopped,
                () = sleep_until_some(grace.release_at()) => return AttachmentEnd::Released,
                permit = self.output.reserve(), if attached.pending.is_some() => {
                    let (Ok(permit), Some(input)) = (permit, attached.pending.take()) else {
                        return AttachmentEnd::TerminalStopped;
                    };
                    permit.send(input);
                    continue;
                }
                frame = stream.next(), if attached.pending.is_none() => {
                    match receive(&mut attached.decoder, frame) {
                        Ok(Received::Output(data)) => {
                            if let Some(timing) = attached.timing.take() {
                                timing.report_first_output(target);
                            }
                            attached.pending = Some(EngineInput::Output(data));
                        }
                        Ok(Received::Resize(dimensions)) => {
                            attached.pending = Some(EngineInput::Resize(dimensions));
                        }
                        Ok(Received::Attached(shown)) => self.show_attached_terminal(shown),
                        Ok(Received::Ignored) => {}
                        Ok(Received::Ended) => return AttachmentEnd::SessionEnded,
                        Ok(Received::Rejected(rejection)) => return AttachmentEnd::Rejected(rejection),
                        Err(cause) => return attached.lost(cause),
                    }
                    continue;
                }
                Some(data) = self.input.recv() => TerminalClientFrame::Input(data),
                Some(data) = self.replies.recv() => TerminalClientFrame::AutomaticInput(data),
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
                    grace.set_shown(
                        visibility == TerminalVisibility::Shown,
                        Instant::now().into_std(),
                    );
                    if visibility == attached.visibility {
                        continue;
                    }
                    attached.visibility = visibility;
                    TerminalClientFrame::Visibility(visibility.into())
                }
            };
            let encoded = Bytes::from(encode_terminal_client_frame(&outgoing));
            let sent = tokio::select! {
                biased;
                () = self.close.cancelled() => return AttachmentEnd::CloseRequested,
                sent = tokio::time::timeout(SEND_TIMEOUT, stream.send(encoded)) => sent,
            };
            match sent {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return attached.lost(AttachError::Io(error)),
                Err(_) => return attached.lost(AttachError::SendTimeout),
            }
        }
    }

    /// Waits until the wait's retry time, or at once without one, and then until `gate` admits
    /// another attachment, or for an explicit retry, discarding input meanwhile; a host that
    /// answers again ends the wait at once and starts `reattachment`'s backoff again. Returns a
    /// finish when the tab terminal closes or its terminal thread stops first.
    async fn wait_to_reattach(
        &mut self,
        wait: ReattachWait,
        target: &HostSession,
        gate: &mut ReattachGate,
        reattachment: &mut Reattachment,
    ) -> Option<Finish> {
        self.retry.borrow_and_update();
        let mut retry_open = true;
        let mut visibility_open = true;
        let mut due = wait.retry_at.is_none();
        let delay = sleep_until_some(wait.retry_at.map(Instant::into_std));
        tokio::pin!(delay);
        let host_listing_of = |gate: &ReattachGate| {
            target
                .host()
                .and_then(|host| host_listing(&gate.remote_hosts.borrow(), host))
        };
        let mut previous = host_listing_of(gate);
        loop {
            let current = host_listing_of(gate);
            let answers =
                host_answers_again(previous.as_ref(), current.as_ref(), wait.refusal.as_ref());
            if answers && !due {
                tracing::debug!(session = %target, "the terminal's host answers again");
            }
            if answers {
                reattachment.host_answers();
                due = true;
            }
            previous = current;
            if due && gate.admits(target) {
                return None;
            }
            tokio::select! {
                biased;
                () = self.close.cancelled() => return Some(Finish::Closed),
                () = self.output.closed() => return Some(Finish::TerminalStopped),
                () = &mut delay, if !due => due = true,
                changed = self.retry.changed(), if retry_open => {
                    if changed.is_ok() {
                        return None;
                    }
                    retry_open = false;
                }
                changed = self.visibility.changed(), if visibility_open => {
                    if changed.is_err() {
                        visibility_open = false;
                        continue;
                    }
                    let shown = *self.visibility.borrow_and_update() == TerminalVisibility::Shown;
                    gate.grace.set_shown(shown, Instant::now().into_std());
                    if shown && !gate.admits(target) {
                        tracing::warn!(
                            session = %target,
                            "a shown terminal waits until the server reaches its host again"
                        );
                    }
                }
                changed = gate.remote_hosts.changed(), if gate.remote_hosts_open => {
                    gate.remote_hosts_open = changed.is_ok();
                }
                Some(_) = self.input.recv() => {}
                Some(_) = self.replies.recv() => {}
            }
        }
    }
}

/// When a tab terminal attaches next, and the server's refusal of its last attempt, if it refused.
struct ReattachWait {
    retry_at: Option<Instant>,
    refusal: Option<RemoteHostUnavailable>,
}

/// What holds a tab terminal's next attachment back besides its backoff.
struct ReattachGate {
    grace: HiddenGrace,
    remote_hosts: watch::Receiver<Vec<RemoteHostSessions>>,
    remote_hosts_open: bool,
}

impl ReattachGate {
    fn admits(&mut self, target: &HostSession) -> bool {
        let host_answers = target
            .host()
            .is_none_or(|host| host_may_answer(&self.remote_hosts.borrow_and_update(), host));
        host_answers && self.grace.admits_reattachment()
    }
}

/// Sleeps until `at`, or forever without it.
async fn sleep_until_some(at: Option<std::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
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
    /// Continues the compression history the handshake started.
    decoder: TerminalServerFrameDecoder,
    /// The attempt's steps, until its first output reports them.
    timing: Option<AttachmentTiming>,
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
        control_click: ControlClickOwner,
        decoder: TerminalServerFrameDecoder,
    },
    Rejected(TerminalRejection),
}

async fn open_attachment(
    connector: &TerminalStreamConnector,
    hello: &TerminalHello,
    timing: &mut AttachmentTiming,
) -> Result<Handshake, AttachError> {
    let mut opened = connector.open(hello, timing).await?;
    let frame = tokio::time::timeout(HANDSHAKE_TIMEOUT, opened.stream.next())
        .await
        .map_err(|_| AttachError::HandshakeTimeout)?
        .ok_or(AttachError::Closed)??;
    timing.finish(AttachmentStep::Answered);
    let mut decoder = TerminalServerFrameDecoder::default();
    match decoder.decode(frame)? {
        TerminalServerFrame::Hello {
            stream_state,
            multiplexer,
            ..
        } => Ok(Handshake::Accepted {
            opened,
            stream_state,
            control_click: ControlClickOwner::for_attachment(&hello.target, multiplexer),
            decoder,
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

#[derive(Debug, PartialEq)]
enum Received {
    Output(TerminalData),
    Resize(TerminalDimensions),
    Attached(AttachedTerminal),
    Ignored,
    Ended,
    Rejected(TerminalRejection),
}

fn receive(
    decoder: &mut TerminalServerFrameDecoder,
    frame: Option<std::io::Result<Bytes>>,
) -> Result<Received, AttachError> {
    let frame = frame.ok_or(AttachError::Closed)??;
    Ok(match decoder.decode(frame)? {
        TerminalServerFrame::Output(data) => Received::Output(data),
        TerminalServerFrame::Resize(dimensions) => Received::Resize(dimensions),
        TerminalServerFrame::Ended => Received::Ended,
        TerminalServerFrame::Rejected { error } => Received::Rejected(error),
        TerminalServerFrame::Attached(shown) => Received::Attached(shown),
        TerminalServerFrame::Hello { .. } => return Err(AttachError::RepeatedHandshake),
        // Resume probes are a browser recovery feature this client does not request, and recent
        // files belong to the browser's quick-read.
        TerminalServerFrame::ResumeProbeAck(_) | TerminalServerFrame::RecentFiles(_) => {
            Received::Ignored
        }
    })
}

#[cfg(test)]
mod tests {
    use mimux_wire::terminal::{AttachedTerminal, TerminalServerFrame, TerminalServerFrameEncoder};

    use super::*;

    #[test]
    fn the_attached_terminal_reaches_the_tab_and_other_frames_keep_their_meaning() {
        let mut encoder = TerminalServerFrameEncoder::default();
        let mut decoder = TerminalServerFrameDecoder::default();
        let mut receive_frame = |frame: TerminalServerFrame| {
            let sent = encoder.encode(&frame).unwrap().bytes;
            receive(&mut decoder, Some(Ok(sent))).unwrap()
        };

        for attached in [AttachedTerminal::SCRATCH, AttachedTerminal::Session] {
            assert_eq!(
                receive_frame(TerminalServerFrame::Attached(attached)),
                Received::Attached(attached)
            );
        }
        let dimensions = TerminalDimensions::try_new(43, 58).unwrap();
        assert_eq!(
            receive_frame(TerminalServerFrame::Resize(dimensions)),
            Received::Resize(dimensions)
        );
        assert_eq!(
            receive_frame(TerminalServerFrame::ResumeProbeAck(1)),
            Received::Ignored
        );
        assert_eq!(receive_frame(TerminalServerFrame::Ended), Received::Ended);
    }
}
