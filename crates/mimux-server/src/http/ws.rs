//! WebSocket upgrade handler for terminal PTY streams.

use std::time::Duration;

use anyhow::Context as _;
use axum::{
    extract::{
        State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use mimux_application::{
    ports::{TerminalClientError, TerminalSession},
    terminal::open_terminal::{self, Error, OpenTerminal},
};
use mimux_models::terminal::SessionName;
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalDimensions, TerminalReconnectPolicy, TerminalRejection,
    TerminalServerFrame, TerminalTarget, decode_terminal_client_frame,
    encode_terminal_server_frame,
};

use crate::{
    ECHO_TERM,
    recent_files::RecentFileBridge,
    state::{AppState, StreamState},
    stream,
};

mod limits;

const HELLO_TIMEOUT_MS: u64 = 5_000;

enum HelloOutcome {
    Ready {
        target: TerminalTarget,
        dimensions: TerminalDimensions,
    },
    Closed,
    ProtocolViolation(&'static str),
}

async fn await_peer_close(socket: &mut WebSocket) -> anyhow::Result<()> {
    match tokio::time::timeout(
        Duration::from_millis(stream::limits::CLOSE_GRACE_MS),
        socket.recv(),
    )
    .await
    .context("timed out awaiting terminal peer close")?
    {
        Some(Ok(Message::Close(_))) | None => Ok(()),
        Some(Ok(_)) => anyhow::bail!("received a terminal message while awaiting peer close"),
        Some(Err(error)) => Err(error).context("failed while awaiting terminal peer close"),
    }
}

async fn reject(mut socket: WebSocket, error: TerminalRejection) -> anyhow::Result<()> {
    let frame = encode_terminal_server_frame(&TerminalServerFrame::Rejected { error });
    socket
        .send(Message::binary(frame))
        .await
        .context("failed to send terminal rejection")?;
    socket
        .send(Message::Close(None))
        .await
        .context("failed to close rejected terminal socket")?;
    await_peer_close(&mut socket).await
}

async fn close_protocol(mut socket: WebSocket, reason: &'static str) -> anyhow::Result<()> {
    socket
        .send(stream::protocol_close_message(reason))
        .await
        .context("failed to close invalid terminal socket")?;
    await_peer_close(&mut socket).await
}

async fn receive_hello(socket: &mut WebSocket) -> HelloOutcome {
    tokio::time::timeout(
        Duration::from_millis(HELLO_TIMEOUT_MS),
        receive_hello_until_outcome(socket),
    )
    .await
    .unwrap_or(HelloOutcome::ProtocolViolation("terminal hello timed out"))
}

async fn receive_hello_until_outcome(socket: &mut WebSocket) -> HelloOutcome {
    loop {
        if let Some(outcome) = classify_hello_message(socket.recv().await) {
            return outcome;
        }
    }
}

fn classify_hello_message(message: Option<Result<Message, axum::Error>>) -> Option<HelloOutcome> {
    match message {
        Some(Ok(Message::Binary(encoded))) => Some(decode_hello(encoded)),
        Some(Ok(Message::Text(_))) => Some(HelloOutcome::ProtocolViolation(
            "terminal WebSocket requires binary application frames",
        )),
        Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
        Some(Ok(Message::Close(_))) | None => Some(HelloOutcome::Closed),
        Some(Err(error)) => {
            eprintln!("mimux-server: terminal hello receive failed: {error}");
            Some(HelloOutcome::Closed)
        }
    }
}

fn decode_hello(encoded: bytes::Bytes) -> HelloOutcome {
    let Ok(frame) = decode_terminal_client_frame(encoded) else {
        return HelloOutcome::ProtocolViolation("invalid terminal hello");
    };
    match frame {
        TerminalClientFrame::Hello { target, dimensions } => {
            HelloOutcome::Ready { target, dimensions }
        }
        TerminalClientFrame::Input(_)
        | TerminalClientFrame::Resize(_)
        | TerminalClientFrame::HeartbeatAck => {
            HelloOutcome::ProtocolViolation("terminal hello must be first")
        }
    }
}

async fn close_terminal_error(socket: WebSocket, error: Error) -> anyhow::Result<()> {
    match error {
        Error::SessionNotFound { session_name } => {
            reject(socket, TerminalRejection::SessionNotFound { session_name }).await
        }
        Error::TargetUnavailable { session_name } => {
            eprintln!("mimux-server: terminal target is unavailable: {session_name}");
            reject(socket, TerminalRejection::OpenFailed).await
        }
        Error::Terminal(error @ TerminalClientError::Inspection(_)) => {
            eprintln!("mimux-server: terminal target inspection failed: {error:#}");
            reject(socket, TerminalRejection::SessionInspectionFailed).await
        }
        Error::Preparation(error) => {
            eprintln!("mimux-server: terminal target preparation failed: {error:#}");
            reject(socket, TerminalRejection::SessionInspectionFailed).await
        }
        Error::Terminal(
            error @ (TerminalClientError::Open(_)
            | TerminalClientError::Creation(_)
            | TerminalClientError::UnsupportedTarget { .. }),
        ) => {
            eprintln!("mimux-server: terminal target open failed: {error:#}");
            reject(socket, TerminalRejection::OpenFailed).await
        }
        Error::Worker(error) => {
            eprintln!("mimux-server: terminal open worker failed: {error}");
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

async fn accept_terminal_socket(
    mut socket: WebSocket,
    session: Box<dyn TerminalSession>,
    dimensions: TerminalDimensions,
    capture_label: String,
    reconnect_policy: TerminalReconnectPolicy,
    recent_files: Option<RecentFileBridge>,
) -> anyhow::Result<()> {
    session.resize(dimensions.columns(), dimensions.rows());
    socket
        .send(Message::binary(encode_terminal_server_frame(
            &TerminalServerFrame::Hello { reconnect_policy },
        )))
        .await
        .context("failed to send terminal server hello")?;
    if let Some(recent_files) = &recent_files {
        socket
            .send(Message::binary(encode_terminal_server_frame(
                &TerminalServerFrame::RecentFiles(recent_files.snapshot()),
            )))
            .await
            .context("failed to send terminal recent files")?;
    }
    stream::bridge(socket, session, capture_label, recent_files).await;
    Ok(())
}

async fn handle_named_terminal_socket(
    socket: WebSocket,
    state: AppState,
    session_name: SessionName,
    dimensions: TerminalDimensions,
) -> anyhow::Result<()> {
    let stream_state = state.stream.clone();
    if session_name.as_ref() == ECHO_TERM {
        return match stream::open_echo_session(&stream_state) {
            Ok(session) => {
                accept_terminal_socket(
                    socket,
                    session,
                    dimensions,
                    "echo".to_owned(),
                    TerminalReconnectPolicy::Explicit,
                    None,
                )
                .await
            }
            Err(error) => {
                eprintln!("mimux-server: echo terminal open failed: {error:#}");
                reject(socket, TerminalRejection::OpenFailed).await
            }
        };
    }

    let opened = match open_terminal::execute(
        OpenTerminal {
            session_name: session_name.clone(),
        },
        state.active_terminal_shell_lifecycle,
        &state.database,
        state.terminal.clone(),
    )
    .await
    {
        Ok(opened) => opened,
        Err(error) => {
            if matches!(&error, Error::SessionNotFound { .. }) {
                state.recent_file_sessions.remove(&session_name);
            }
            close_terminal_error(socket, error).await?;
            return Ok(());
        }
    };
    let label = session_name.as_ref().to_string();
    let recent_files = RecentFileBridge::new(
        session_name,
        state.file_system,
        state.recent_file_sessions.clone(),
    );
    accept_terminal_socket(
        socket,
        opened.session,
        dimensions,
        label,
        TerminalReconnectPolicy::Automatic,
        Some(recent_files),
    )
    .await
}

async fn handle_picker_terminal_socket(
    socket: WebSocket,
    stream_state: StreamState,
    dimensions: TerminalDimensions,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream_state.spec, &stream_state.cwd) {
        Ok(session) => {
            accept_terminal_socket(
                socket,
                Box::new(session),
                dimensions,
                stream::PICK_CAPTURE_LABEL.to_owned(),
                TerminalReconnectPolicy::Explicit,
                None,
            )
            .await
        }
        Err(error) => {
            eprintln!(
                "mimux-server: spawn '{}' failed: {error}",
                stream_state.spec.program
            );
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

async fn handle_terminal_socket(mut socket: WebSocket, state: AppState) -> anyhow::Result<()> {
    let (target, dimensions) = match receive_hello(&mut socket).await {
        HelloOutcome::Ready { target, dimensions } => (target, dimensions),
        HelloOutcome::Closed => return Ok(()),
        HelloOutcome::ProtocolViolation(reason) => {
            return close_protocol(socket, reason).await;
        }
    };

    match target {
        TerminalTarget::Named(session_name) => {
            handle_named_terminal_socket(socket, state, session_name, dimensions).await
        }
        TerminalTarget::Picker => {
            handle_picker_terminal_socket(socket, state.stream.clone(), dimensions).await
        }
    }
}

pub(crate) async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    limits::configure(ws).on_upgrade(move |socket| async move {
        if let Err(error) = handle_terminal_socket(socket, state).await {
            eprintln!("mimux-server: terminal websocket failed: {error:#}");
        }
    })
}
