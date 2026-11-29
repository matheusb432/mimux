//! Echoes each heartbeat a client sends on the stream it opened for them, so the client can tell a
//! connection that stopped answering from an idle one; the connection's own idle timeout ends the
//! stream once the client goes away.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_wire::pb;
use prost::Message as _;

use super::{StreamSocket, reset_stream};

/// How long an echo may wait for the client to take it before the stream ends.
const ECHO_SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) async fn echo(mut socket: StreamSocket) {
    while let Some(frame) = socket.reader.next().await {
        let frame = match frame {
            Ok(frame) => frame,
            Err(error) => {
                tracing::debug!(%error, "reading a connection heartbeat failed");
                return;
            }
        };
        let Ok(heartbeat) = pb::ConnectionHeartbeat::decode(frame) else {
            tracing::warn!("a client sent an unreadable connection heartbeat");
            reset_stream(&mut socket.writer);
            return;
        };
        let echo = bytes::Bytes::from(heartbeat.encode_to_vec());
        match tokio::time::timeout(ECHO_SEND_TIMEOUT, socket.writer.send(echo)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::debug!(%error, "echoing a connection heartbeat failed");
                return;
            }
            Err(_elapsed) => {
                tracing::info!(
                    timeout_s = ECHO_SEND_TIMEOUT.as_secs(),
                    "connection heartbeat stream ended: the client took no echo in time"
                );
                return;
            }
        }
    }
}
