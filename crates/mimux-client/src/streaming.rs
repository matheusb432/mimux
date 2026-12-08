//! Native transport for the same bounded streams consumed by the browser.

use std::{
    io,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use bytes::Bytes;
use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use mimux_wire::{
    pb,
    streaming::{FRAME_BYTES_MAX, codec::FrameCodec},
};
use prost::Message as _;

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_millis(20);

#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error("the stream bootstrap contains no certificate hashes")]
    MissingCertificateHashes,
    #[error("invalid stream idle timeout: {0}")]
    IdleTimeout(#[from] wtransport::config::InvalidIdleTimeout),
    #[error("the stream bootstrap contains an invalid certificate hash")]
    InvalidCertificateHash,
    #[error("opening the stream connection timed out")]
    ConnectionTimeout,
    #[error("opening a stream timed out")]
    StreamTimeout,
    #[error("connecting the stream transport: {0}")]
    Connection(#[from] wtransport::error::ConnectingError),
    #[error("opening a stream: {0}")]
    Stream(#[from] wtransport::error::ConnectionError),
    #[error("initializing a stream: {0}")]
    StreamOpening(#[from] wtransport::error::StreamOpeningError),
    #[error("stream I/O: {0}")]
    Io(#[from] io::Error),
    #[error("decoding a stream message: {0}")]
    Message(#[from] prost::DecodeError),
}

struct Session {
    connection: wtransport::Connection,
    endpoint: wtransport::Endpoint<wtransport::endpoint::endpoint_side::Client>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.endpoint.close(wtransport::VarInt::from_u32(0), b"");
    }
}

#[derive(Clone)]
pub struct StreamConnection(Arc<Session>);

impl StreamConnection {
    /// Pins TLS to the certificate hashes returned by the authenticated bootstrap RPC.
    pub async fn connect(
        bootstrap: pb::OpenStreamConnectionResponse,
        origin: &str,
    ) -> Result<Self, StreamError> {
        let hashes = certificate_hashes(bootstrap.certificate_hashes)?;
        let configuration = wtransport::ClientConfig::builder()
            .with_bind_default()
            .with_server_certificate_hashes(hashes)
            .max_idle_timeout(Some(Duration::from_secs(10)))?
            .keep_alive_interval(Some(Duration::from_secs(2)))
            .build();
        let endpoint = wtransport::Endpoint::client(configuration)?;
        let options = wtransport::endpoint::ConnectOptions::builder(&bootstrap.url)
            .add_header("origin", origin)
            .build();
        let connection = tokio::time::timeout(OPEN_TIMEOUT, endpoint.connect(options))
            .await
            .map_err(|_| StreamError::ConnectionTimeout)??;
        Ok(Self(Arc::new(Session {
            connection,
            endpoint,
        })))
    }

    /// Closes all streams, including those held by clones, and briefly drains close packets.
    /// Call before stopping the runtime; dropping the last handle only schedules closure.
    pub async fn close(&self) {
        self.0.endpoint.close(wtransport::VarInt::from_u32(0), b"");
        // Ghostty waits for each tab process to exit, so a lost peer must not delay shutdown.
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, self.0.endpoint.wait_idle()).await;
    }

    pub async fn open(
        &self,
        request: pb::stream_open::Request,
    ) -> Result<ClientStream, StreamError> {
        let (send, receive) = tokio::time::timeout(OPEN_TIMEOUT, async {
            self.0
                .connection
                .open_bi()
                .await
                .map_err(StreamError::from)?
                .await
                .map_err(StreamError::from)
        })
        .await
        .map_err(|_| StreamError::StreamTimeout)??;
        let mut stream = ClientStream {
            framed: tokio_util::codec::Framed::new(
                tokio::io::join(receive, send),
                FrameCodec::new(FRAME_BYTES_MAX),
            ),
            _session: Arc::clone(&self.0),
        };
        tokio::time::timeout(
            OPEN_TIMEOUT,
            stream.send(Bytes::from(
                pb::StreamOpen {
                    request: Some(request),
                    feed_compression: false,
                }
                .encode_to_vec(),
            )),
        )
        .await
        .map_err(|_| StreamError::StreamTimeout)??;
        Ok(stream)
    }
}

fn certificate_hashes(
    hashes: Vec<Vec<u8>>,
) -> Result<Vec<wtransport::tls::Sha256Digest>, StreamError> {
    if hashes.is_empty() {
        return Err(StreamError::MissingCertificateHashes);
    }
    hashes
        .into_iter()
        .map(|bytes| {
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| StreamError::InvalidCertificateHash)?;
            Ok(wtransport::tls::Sha256Digest::new(bytes))
        })
        .collect()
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
    pub async fn message<T: prost::Message + Default>(&mut self) -> Result<Option<T>, StreamError> {
        self.next()
            .await
            .transpose()?
            .map(T::decode)
            .transpose()
            .map_err(StreamError::from)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_requires_well_formed_certificate_pins() {
        assert!(matches!(
            certificate_hashes(vec![]),
            Err(StreamError::MissingCertificateHashes)
        ));
        assert!(matches!(
            certificate_hashes(vec![vec![0; 31]]),
            Err(StreamError::InvalidCertificateHash)
        ));
        assert_eq!(certificate_hashes(vec![vec![0; 32]]).unwrap().len(), 1);
    }
}
