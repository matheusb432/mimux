//! Terminal PTY stream opening and handshake.

use std::time::Duration;

use anyhow::Context as _;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_application::{
    ports::{TerminalClientError, TerminalSession},
    terminal::open_terminal::{self, Error, OpenTerminal},
};
use mimux_models::terminal::SessionName;
use mimux_wire::{
    streaming::StreamMessage,
    terminal::{
        TerminalClientFrame, TerminalDimensions, TerminalReconnectPolicy, TerminalRejection,
        TerminalServerFrame, TerminalStreamState, TerminalTarget, decode_terminal_client_frame,
        encode_terminal_server_frame,
    },
};

use super::StreamSocket;
use crate::{
    ECHO_TERM,
    recent_files::RecentFileBridge,
    state::{AppState, StreamState},
    stream,
};

const HELLO_TIMEOUT_MS: u64 = 5_000;

enum HelloOutcome {
    Ready {
        target: TerminalTarget,
        dimensions: TerminalDimensions,
    },
    Closed,
    ProtocolViolation(&'static str),
}

async fn await_peer_close(socket: &mut StreamSocket) -> anyhow::Result<()> {
    match tokio::time::timeout(
        Duration::from_millis(stream::limits::CLOSE_GRACE_MS),
        socket.next(),
    )
    .await
    .context("timed out awaiting terminal peer close")?
    {
        Some(Ok(StreamMessage::Close(_))) | None => Ok(()),
        Some(Ok(_)) => anyhow::bail!("received a terminal message while awaiting peer close"),
        Some(Err(error)) => Err(error).context("failed while awaiting terminal peer close"),
    }
}

async fn reject(mut socket: StreamSocket, error: TerminalRejection) -> anyhow::Result<()> {
    let frame = encode_terminal_server_frame(&TerminalServerFrame::Rejected { error });
    socket
        .send(StreamMessage::binary(frame))
        .await
        .context("failed to send terminal rejection")?;
    socket
        .send(StreamMessage::Close(None))
        .await
        .context("failed to close rejected terminal socket")?;
    await_peer_close(&mut socket).await
}

async fn close_protocol(mut socket: StreamSocket, reason: &'static str) -> anyhow::Result<()> {
    socket
        .send(stream::protocol_close_message(reason))
        .await
        .context("failed to close invalid terminal socket")?;
    await_peer_close(&mut socket).await
}

async fn receive_hello(socket: &mut StreamSocket) -> HelloOutcome {
    match tokio::time::timeout(Duration::from_millis(HELLO_TIMEOUT_MS), socket.next()).await {
        Ok(Some(Ok(StreamMessage::Binary(encoded)))) => decode_hello(encoded),
        Ok(Some(Ok(StreamMessage::Error(_)))) => {
            HelloOutcome::ProtocolViolation("terminal stream requires binary application frames")
        }
        Ok(Some(Err(error))) => {
            tracing::warn!(%error, "terminal hello receive failed");
            HelloOutcome::Closed
        }
        Ok(Some(Ok(StreamMessage::Close(_))) | None) => HelloOutcome::Closed,
        Err(_) => HelloOutcome::ProtocolViolation("terminal hello timed out"),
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
        | TerminalClientFrame::ResumeProbe(_)
        | TerminalClientFrame::HeartbeatAck => {
            HelloOutcome::ProtocolViolation("terminal hello must be first")
        }
    }
}

async fn close_terminal_error(socket: StreamSocket, error: Error) -> anyhow::Result<()> {
    match error {
        Error::SessionNotFound { session_name } => {
            reject(socket, TerminalRejection::SessionNotFound { session_name }).await
        }
        Error::TargetUnavailable { session_name } => {
            tracing::warn!(session = %session_name, "terminal target is unavailable");
            reject(socket, TerminalRejection::OpenFailed).await
        }
        Error::Terminal(error @ TerminalClientError::Inspection(_)) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "terminal target inspection failed"
            );
            reject(socket, TerminalRejection::SessionInspectionFailed).await
        }
        Error::Preparation(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "terminal target preparation failed"
            );
            reject(socket, TerminalRejection::SessionInspectionFailed).await
        }
        Error::Terminal(
            error @ (TerminalClientError::Open(_)
            | TerminalClientError::Creation(_)
            | TerminalClientError::Deletion(_)
            | TerminalClientError::UnsupportedTarget { .. }),
        ) => {
            tracing::warn!(error = format!("{error:#}"), "terminal target open failed");
            reject(socket, TerminalRejection::OpenFailed).await
        }
        Error::Worker(error) => {
            tracing::error!(%error, "terminal open worker failed");
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

async fn accept_terminal_socket(
    mut socket: StreamSocket,
    session: Box<dyn TerminalSession>,
    capture_label: String,
    reconnect_policy: TerminalReconnectPolicy,
    stream_state: TerminalStreamState,
    recent_files: Option<RecentFileBridge>,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    socket
        .send(StreamMessage::binary(encode_terminal_server_frame(
            &TerminalServerFrame::Hello {
                reconnect_policy,
                stream_state,
                resume_probe_supported: true,
            },
        )))
        .await
        .context("failed to send terminal server hello")?;
    if let Some(recent_files) = &recent_files {
        socket
            .send(StreamMessage::binary(encode_terminal_server_frame(
                &TerminalServerFrame::RecentFiles(recent_files.snapshot()),
            )))
            .await
            .context("failed to send terminal recent files")?;
    }
    stream::bridge(socket, session, capture_label, recent_files, cancellation).await;
    Ok(())
}

async fn handle_named_terminal_socket(
    socket: StreamSocket,
    state: AppState,
    session_name: SessionName,
    dimensions: TerminalDimensions,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let stream_state = state.stream.clone();
    if session_name.as_ref() == ECHO_TERM {
        return match stream::open_echo_session(&stream_state, dimensions) {
            Ok(session) => {
                accept_terminal_socket(
                    socket,
                    session,
                    "echo".to_owned(),
                    TerminalReconnectPolicy::Explicit,
                    TerminalStreamState::Fresh,
                    None,
                    cancellation,
                )
                .await
            }
            Err(error) => {
                tracing::warn!(error = format!("{error:#}"), "echo terminal open failed");
                reject(socket, TerminalRejection::OpenFailed).await
            }
        };
    }

    let opened = match open_terminal::execute(
        OpenTerminal {
            session_name: session_name.clone(),
            dimensions,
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
        label,
        TerminalReconnectPolicy::Automatic,
        match state.active_terminal_shell_lifecycle {
            mimux_models::TerminalShellLifecycle::Tmux => TerminalStreamState::Fresh,
            mimux_models::TerminalShellLifecycle::Shell => TerminalStreamState::Continued,
        },
        Some(recent_files),
        cancellation,
    )
    .await
}

async fn handle_picker_terminal_socket(
    socket: StreamSocket,
    stream_state: StreamState,
    dimensions: TerminalDimensions,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream_state.spec, &stream_state.cwd, dimensions) {
        Ok(session) => {
            accept_terminal_socket(
                socket,
                Box::new(session),
                stream::PICK_CAPTURE_LABEL.to_owned(),
                TerminalReconnectPolicy::Explicit,
                TerminalStreamState::Fresh,
                None,
                cancellation,
            )
            .await
        }
        Err(error) => {
            tracing::warn!(
                program = %stream_state.spec.program,
                %error,
                "picker spawn failed"
            );
            reject(socket, TerminalRejection::OpenFailed).await
        }
    }
}

pub(super) async fn handle_terminal_socket(
    mut socket: StreamSocket,
    state: AppState,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let hello = tokio::select! {
        hello = receive_hello(&mut socket) => hello,
        () = cancellation.cancelled() => return Ok(()),
    };
    let (target, dimensions) = match hello {
        HelloOutcome::Ready { target, dimensions } => (target, dimensions),
        HelloOutcome::Closed => return Ok(()),
        HelloOutcome::ProtocolViolation(reason) => {
            return close_protocol(socket, reason).await;
        }
    };

    match target {
        TerminalTarget::Named(session_name) => {
            handle_named_terminal_socket(socket, state, session_name, dimensions, cancellation)
                .await
        }
        TerminalTarget::Picker => {
            handle_picker_terminal_socket(socket, state.stream.clone(), dimensions, cancellation)
                .await
        }
    }
}
