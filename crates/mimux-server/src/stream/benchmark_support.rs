//! Benchmark-only adapters for comparing the retired raw terminal wire format with Protobuf.

use std::{path::PathBuf, time::Duration};

use axum::{
    Router,
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
    routing::get,
};
use futures_util::StreamExt as _;
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalReconnectPolicy, TerminalServerFrame,
    decode_terminal_client_frame, encode_terminal_server_frame,
};

pub use super::core::{BridgeCore, BridgeInput, BridgeOutput, BridgeStopReason, PeerFrame};
use super::{WireProtocol, bridge_with_protocol, limits, open_echo_session};
use crate::{ChildSpec, state::StreamState};

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BenchmarkProtocol {
    RawBaseline,
    Protobuf,
}

#[derive(Clone)]
struct BenchmarkState {
    protocol: BenchmarkProtocol,
    stream: StreamState,
}

/// Builds an isolated, benchmark-only echo route around the production PTY bridge.
pub fn terminal_echo_router(protocol: BenchmarkProtocol, cwd: PathBuf) -> Router {
    let state = BenchmarkState {
        protocol,
        stream: StreamState::new(
            ChildSpec {
                program: "cat".to_owned(),
                args: Vec::new(),
            },
            cwd,
        ),
    };
    Router::new()
        .route("/ws", get(terminal_echo_handler))
        .with_state(state)
}

async fn terminal_echo_handler(
    ws: WebSocketUpgrade,
    State(state): State<BenchmarkState>,
) -> Response {
    ws.read_buffer_size(limits::READ_BUFFER_BYTES)
        .max_frame_size(limits::MAX_FRAME_BYTES)
        .max_message_size(limits::MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| run_echo(socket, state))
}

async fn run_echo(mut socket: WebSocket, state: BenchmarkState) {
    let Ok(session) = open_echo_session(
        &state.stream,
        mimux_wire::terminal::TerminalDimensions::default(),
    ) else {
        let _ = socket.send(Message::Close(None)).await;
        return;
    };

    let protocol = match state.protocol {
        BenchmarkProtocol::RawBaseline => WireProtocol::RawBaseline,
        BenchmarkProtocol::Protobuf => {
            let hello = tokio::time::timeout(HELLO_TIMEOUT, socket.next()).await;
            let Ok(Some(Ok(Message::Binary(encoded)))) = hello else {
                let _ = socket
                    .send(super::protocol_close_message("terminal hello required"))
                    .await;
                return;
            };
            let Ok(TerminalClientFrame::Hello { dimensions, .. }) =
                decode_terminal_client_frame(encoded)
            else {
                let _ = socket
                    .send(super::protocol_close_message("invalid terminal hello"))
                    .await;
                return;
            };
            if session
                .resize(dimensions.columns(), dimensions.rows())
                .is_err()
            {
                return;
            }
            if socket
                .send(Message::binary(encode_terminal_server_frame(
                    &TerminalServerFrame::Hello {
                        reconnect_policy: TerminalReconnectPolicy::Explicit,
                        stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
                    },
                )))
                .await
                .is_err()
            {
                return;
            }
            WireProtocol::Protobuf
        }
    };

    bridge_with_protocol(
        socket,
        session,
        "benchmark-echo".to_owned(),
        protocol,
        None,
        crate::connections::ConnectionCancellation::default(),
    )
    .await;
}
