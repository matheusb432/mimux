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
    TerminalClientFrame, TerminalDimensions, TerminalRejection, TerminalServerFrame,
    TerminalTarget, decode_terminal_client_frame, encode_terminal_server_frame,
};

use crate::{
    ECHO_TERM,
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
    let receive = async {
        loop {
            match socket.recv().await {
                Some(Ok(Message::Binary(encoded))) => {
                    let Ok(frame) = decode_terminal_client_frame(encoded) else {
                        return HelloOutcome::ProtocolViolation("invalid terminal hello");
                    };
                    return match frame {
                        TerminalClientFrame::Hello { target, dimensions } => {
                            HelloOutcome::Ready { target, dimensions }
                        }
                        _ => HelloOutcome::ProtocolViolation("terminal hello must be first"),
                    };
                }
                Some(Ok(Message::Text(_))) => {
                    return HelloOutcome::ProtocolViolation(
                        "terminal WebSocket requires binary application frames",
                    );
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_))) | None => return HelloOutcome::Closed,
                Some(Err(error)) => {
                    eprintln!("mimux-server: terminal hello receive failed: {error}");
                    return HelloOutcome::Closed;
                }
            }
        }
    };

    tokio::time::timeout(Duration::from_millis(HELLO_TIMEOUT_MS), receive)
        .await
        .unwrap_or(HelloOutcome::ProtocolViolation("terminal hello timed out"))
}

async fn close_terminal_error(socket: WebSocket, error: Error) -> anyhow::Result<()> {
    match error {
        Error::SessionNotFound { session_name } => {
            reject(socket, TerminalRejection::SessionNotFound { session_name }).await
        }
        Error::Terminal(error @ TerminalClientError::InspectSession { .. }) => {
            eprintln!("mimux-server: tmux session inspection failed: {error:#}");
            reject(socket, TerminalRejection::SessionInspectionFailed).await
        }
        Error::Terminal(error @ TerminalClientError::AttachSession { .. }) => {
            eprintln!("mimux-server: tmux session attach failed: {error:#}");
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

async fn accept_terminal_socket(
    mut socket: WebSocket,
    session: Box<dyn TerminalSession>,
    dimensions: TerminalDimensions,
    capture_label: String,
) -> anyhow::Result<()> {
    session.resize(dimensions.columns(), dimensions.rows());
    socket
        .send(Message::binary(encode_terminal_server_frame(
            &TerminalServerFrame::Hello,
        )))
        .await
        .context("failed to send terminal server hello")?;
    stream::bridge(socket, session, capture_label).await;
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
                accept_terminal_socket(socket, session, dimensions, "echo".to_owned()).await
            }
            Err(error) => {
                eprintln!("mimux-server: echo terminal open failed: {error:#}");
                reject(socket, TerminalRejection::OpenFailed).await
            }
        };
    }

    let terminal = state.terminal.clone();
    let open_session_name = session_name.clone();
    let opened = match tokio::task::spawn_blocking(move || {
        open_terminal::execute(
            OpenTerminal {
                session_name: open_session_name,
            },
            terminal.as_ref(),
        )
    })
    .await
    {
        Ok(Ok(opened)) => opened,
        Ok(Err(error)) => {
            close_terminal_error(socket, error).await?;
            return Ok(());
        }
        Err(error) => {
            eprintln!("mimux-server: terminal open task failed: {error}");
            reject(socket, TerminalRejection::OpenFailed).await?;
            return Ok(());
        }
    };
    let label = session_name.as_ref().to_string();
    accept_terminal_socket(socket, opened.session, dimensions, label).await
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
