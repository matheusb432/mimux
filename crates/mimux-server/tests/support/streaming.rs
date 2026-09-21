//! Native protocol fixture for WebTransport server integration tests.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use mimux_wire::{
    pb,
    streaming::{StreamMessage, codec::FrameCodec},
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
        let configuration = wtransport::ClientConfig::builder()
            .with_bind_default()
            .with_server_certificate_hashes(hashes)
            .build();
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
        let mut stream = ClientStream {
            framed: tokio_util::codec::Framed::new(tokio::io::join(receive, send), FrameCodec),
            _session: self.0.clone(),
        };
        stream
            .send(StreamMessage::binary(
                pb::StreamOpen {
                    request: Some(request),
                }
                .encode_to_vec(),
            ))
            .await
            .map_err(unavailable)?;
        Ok(stream)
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
            Some(Ok(StreamMessage::Binary(bytes))) => T::decode(bytes)
                .map(Some)
                .map_err(|_| Status::data_loss("Invalid stream message.")),
            Some(Ok(StreamMessage::Error(error))) => Err(Status::with_details(
                tonic::Code::from_i32(error.code),
                error.message,
                error.details.into(),
            )),
            Some(Ok(StreamMessage::Close(_))) | None => Ok(None),
            Some(Err(error)) => Err(unavailable(error)),
        }
    }
}

impl Stream for ClientStream {
    type Item = io::Result<StreamMessage>;
    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.framed).poll_next(context)
    }
}
impl Sink<StreamMessage> for ClientStream {
    type Error = io::Error;
    fn poll_ready(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_ready(context)
    }
    fn start_send(mut self: Pin<&mut Self>, message: StreamMessage) -> io::Result<()> {
        Pin::new(&mut self.framed).start_send(message)
    }
    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_flush(context)
    }
    fn poll_close(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.framed).poll_close(context)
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
