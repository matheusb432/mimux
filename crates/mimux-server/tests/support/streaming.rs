//! Native protocol fixture for WebTransport server integration tests.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use mimux_models::RecentFiles;
use mimux_wire::{
    feed_frames::FeedCompression,
    pb,
    streaming::{FRAME_BYTES_MAX, codec::FrameCodec},
    terminal::{TerminalServerFrame, TerminalServerFrameDecoder, encode_terminal_server_frame},
};
use prost::Message as _;
use tonic::Status;

struct Session {
    connection: wtransport::Connection,
    _endpoint: wtransport::Endpoint<wtransport::endpoint::endpoint_side::Client>,
}

#[derive(Clone)]
pub struct StreamConnection(Arc<Session>);

impl StreamConnection {
    pub async fn connect(
        bootstrap: pb::OpenStreamConnectionResponse,
        origin: &str,
    ) -> Result<Self, Status> {
        Self::connect_with(
            bootstrap,
            origin,
            wtransport::config::QuicTransportConfig::default(),
        )
        .await
    }

    /// Connects as a client that lets the server have no more than `bytes` unread on each stream,
    /// so a client that stops reading holds the rest back on the server.
    pub async fn connect_holding_back(
        bootstrap: pb::OpenStreamConnectionResponse,
        origin: &str,
        bytes: u32,
    ) -> Result<Self, Status> {
        let mut transport = wtransport::config::QuicTransportConfig::default();
        transport.stream_receive_window(wtransport::quinn::VarInt::from_u32(bytes));
        Self::connect_with(bootstrap, origin, transport).await
    }

    async fn connect_with(
        bootstrap: pb::OpenStreamConnectionResponse,
        origin: &str,
        transport: wtransport::config::QuicTransportConfig,
    ) -> Result<Self, Status> {
        let hashes = bootstrap
            .certificate_hashes
            .into_iter()
            .map(|bytes| {
                let bytes: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| Status::data_loss("Invalid certificate hash."))?;
                Ok(wtransport::tls::Sha256Digest::new(bytes))
            })
            .collect::<Result<Vec<_>, Status>>()?;
        let mut configuration = wtransport::ClientConfig::builder()
            .with_bind_default()
            .with_server_certificate_hashes(hashes)
            .build();
        configuration
            .quic_config_mut()
            .transport_config(Arc::new(transport));
        let endpoint = wtransport::Endpoint::client(configuration).map_err(unavailable)?;
        let options = wtransport::endpoint::ConnectOptions::builder(&bootstrap.url)
            .add_header("origin", origin)
            .build();
        let connection = tokio::time::timeout(Duration::from_secs(5), endpoint.connect(options))
            .await
            .map_err(|_| Status::deadline_exceeded("Connecting WebTransport timed out."))?
            .map_err(unavailable)?;
        Ok(Self(Arc::new(Session {
            connection,
            _endpoint: endpoint,
        })))
    }

    pub async fn open(&self, request: pb::stream_open::Request) -> Result<ClientStream, Status> {
        self.open_with(request, FeedCompression::Off).await
    }

    /// Opens a stream whose feed updates come as `compression` frames them.
    pub async fn open_with(
        &self,
        request: pb::stream_open::Request,
        compression: FeedCompression,
    ) -> Result<ClientStream, Status> {
        let mut stream = self.open_raw().await?;
        stream
            .send(Bytes::from(
                pb::StreamOpen {
                    request: Some(request),
                    feed_compression: compression.is_requested(),
                }
                .encode_to_vec(),
            ))
            .await
            .map_err(unavailable)?;
        Ok(stream)
    }

    /// The notice the server sends on a stream of its own, such as that its box goes down.
    pub async fn notice(&self) -> mimux_wire::host_power::StreamConnectionNotice {
        let stream =
            tokio::time::timeout(Duration::from_secs(5), self.0.connection.accept_uni()).await;
        assert!(stream.is_ok(), "the server sent no notice");
        let mut stream = stream.unwrap().unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 256];
        while let Some(read) = stream.read(&mut buffer).await.unwrap() {
            bytes.extend_from_slice(&buffer[..read]);
        }
        mimux_wire::host_power::decode_stream_connection_notice(&bytes).unwrap()
    }

    /// Resolves once the server closed the connection.
    pub async fn closed(&self) {
        self.0.connection.closed().await;
    }

    /// Opens a stream without sending its [`pb::StreamOpen`] frame.
    pub async fn open_raw(&self) -> Result<ClientStream, Status> {
        let (send, receive) = tokio::time::timeout(Duration::from_secs(5), async {
            self.0
                .connection
                .open_bi()
                .await
                .map_err(unavailable)?
                .await
                .map_err(unavailable)
        })
        .await
        .map_err(|_| Status::deadline_exceeded("Opening a stream timed out."))??;
        Ok(ClientStream {
            framed: tokio_util::codec::Framed::new(
                tokio::io::join(receive, send),
                FrameCodec::new(FRAME_BYTES_MAX),
            ),
            _session: self.0.clone(),
        })
    }
}

fn unavailable(error: impl std::fmt::Display) -> Status {
    Status::unavailable(error.to_string())
}

type FramedStream = tokio_util::codec::Framed<
    tokio::io::Join<wtransport::RecvStream, wtransport::SendStream>,
    FrameCodec,
>;

pub struct ClientStream {
    framed: FramedStream,
    _session: Arc<Session>,
}

impl ClientStream {
    pub async fn message<T: prost::Message + Default>(&mut self) -> Result<Option<T>, Status> {
        match self.next().await {
            Some(Ok(bytes)) => T::decode(bytes)
                .map(Some)
                .map_err(|_| Status::data_loss("Invalid stream message.")),
            None => Ok(None),
            Some(Err(error)) => Err(unavailable(error)),
        }
    }
}

impl Stream for ClientStream {
    type Item = io::Result<Bytes>;
    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.framed).poll_next(context)
    }
}
impl Sink<Bytes> for ClientStream {
    type Error = io::Error;
    fn poll_ready(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_ready(context)
    }
    fn start_send(mut self: Pin<&mut Self>, frame: Bytes) -> io::Result<()> {
        Pin::new(&mut self.framed).start_send(frame)
    }
    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_flush(context)
    }
    fn poll_close(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_close(context)
    }
}

/// The `u32` length before each frame on a stream.
const FRAME_LENGTH_PREFIX_BYTES: u64 = 4;

/// A terminal stream that yields each server frame without its stream compression, so tests can
/// decode frames one at a time with `decode_terminal_server_frame`.
pub struct TerminalClientStream {
    stream: ClientStream,
    decoder: TerminalServerFrameDecoder,
    recent_files: RecentFiles,
    received: ReceivedFrames,
}

/// The server frames a stream received, as they crossed the connection.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReceivedFrames {
    pub frames: u64,
    /// Compressed frames with their length prefixes.
    pub bytes: u64,
}

impl TerminalClientStream {
    #[must_use]
    pub fn new(stream: ClientStream) -> Self {
        Self {
            stream,
            decoder: TerminalServerFrameDecoder::default(),
            recent_files: RecentFiles::default(),
            received: ReceivedFrames::default(),
        }
    }

    #[must_use]
    pub const fn received(&self) -> ReceivedFrames {
        self.received
    }

    /// The recent files after every update received so far.
    #[must_use]
    pub fn recent_files(&self) -> &RecentFiles {
        &self.recent_files
    }
}

impl Stream for TerminalClientStream {
    type Item = io::Result<Bytes>;
    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        Pin::new(&mut this.stream)
            .poll_next(context)
            .map(|frame| frame.map(|frame| this.decode(frame?)))
    }
}

impl TerminalClientStream {
    fn decode(&mut self, encoded: Bytes) -> io::Result<Bytes> {
        self.received.frames += 1;
        self.received.bytes += encoded.len() as u64 + FRAME_LENGTH_PREFIX_BYTES;
        let frame = self
            .decoder
            .decode(encoded)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        if let TerminalServerFrame::RecentFiles(update) = &frame {
            update.clone().apply(&mut self.recent_files);
        }
        Ok(Bytes::from(encode_terminal_server_frame(&frame)))
    }
}
impl Sink<Bytes> for TerminalClientStream {
    type Error = io::Error;
    fn poll_ready(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_ready(context)
    }
    fn start_send(mut self: Pin<&mut Self>, frame: Bytes) -> io::Result<()> {
        Pin::new(&mut self.stream).start_send(frame)
    }
    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(context)
    }
    fn poll_close(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_close(context)
    }
}

pub struct Updates<T> {
    stream: ClientStream,
    message: std::marker::PhantomData<T>,
}
impl<T: prost::Message + Default> Updates<T> {
    #[must_use]
    pub fn new(stream: ClientStream) -> Self {
        Self {
            stream,
            message: std::marker::PhantomData,
        }
    }
    pub async fn message(&mut self) -> Result<Option<T>, Status> {
        self.stream.message().await
    }
}
