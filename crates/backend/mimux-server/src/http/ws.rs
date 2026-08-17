//! WebSocket upgrade handler for terminal PTY streams.

use std::time::Duration;

use anyhow::Context as _;
use axum::{
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::Response,
};
use mimux_application::{
    ports::TerminalClientError,
    terminal::open_terminal::{self, Error, OpenTerminal},
};
use mimux_models::terminal::SessionName;
use mimux_wire::terminal::{
    TerminalRejection, TerminalServerMessage, TerminalWebSocketQuery,
    encode_terminal_server_message,
};

use crate::{
    ECHO_TERM,
    state::{AppState, StreamState},
    stream,
};

mod limits;

async fn reject(mut socket: WebSocket, error: TerminalRejection) -> anyhow::Result<()> {
    let frame = encode_terminal_server_message(&TerminalServerMessage::Rejected { error })
        .context("failed to encode terminal rejection")?;
    socket
        .send(Message::text(frame))
        .await
        .context("failed to send terminal rejection")?;
    socket
        .send(Message::Close(None))
        .await
        .context("failed to close rejected terminal socket")?;
    match tokio::time::timeout(
        Duration::from_millis(stream::limits::CLOSE_GRACE_MS),
        socket.recv(),
    )
    .await
    .context("timed out awaiting rejected terminal peer close")?
    {
        Some(Ok(Message::Close(_))) | None => Ok(()),
        Some(Ok(_)) => anyhow::bail!("received a terminal message while awaiting peer close"),
        Some(Err(error)) => Err(error).context("failed while awaiting peer close"),
    }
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

async fn handle_named_terminal_socket(
    socket: WebSocket,
    state: AppState,
    session_name: SessionName,
) -> anyhow::Result<()> {
    let stream = state.stream.clone();
    if session_name.as_ref() == ECHO_TERM {
        stream::echo_attach(socket, &stream).await;
        return Ok(());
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
    stream::bridge(socket, opened.session, label).await;
    Ok(())
}

async fn handle_fallback_terminal_socket(
    socket: WebSocket,
    stream: StreamState,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream.spec, &stream.cwd) {
        Ok(pty) => {
            stream::bridge(
                socket,
                Box::new(pty),
                stream::PICK_CAPTURE_LABEL.to_string(),
            )
            .await;
            Ok(())
        }
        Err(error) => {
            eprintln!(
                "mimux-server: spawn '{}' failed: {error}",
                stream.spec.program
            );
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

pub(crate) async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<TerminalWebSocketQuery>,
    State(state): State<AppState>,
) -> Response {
    let ws = limits::configure(ws);
    let stream = state.stream.clone();
    if let Some(session_name) = query.session_name {
        return ws.on_upgrade(move |socket| async move {
            if let Err(error) = handle_named_terminal_socket(socket, state, session_name).await {
                eprintln!("mimux-server: terminal websocket failed: {error:#}");
            }
        });
    }
    ws.on_upgrade(move |socket| async move {
        if let Err(error) = handle_fallback_terminal_socket(socket, stream).await {
            eprintln!("mimux-server: terminal websocket failed: {error:#}");
        }
    })
}
