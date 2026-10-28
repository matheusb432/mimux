//! Terminal PTY stream opening and handshake.

use std::time::Duration;

use anyhow::Context as _;
use futures_util::SinkExt as _;
use mimux_application::{
    ports::{TerminalClientError, TerminalSession},
    terminal::{
        open_remote_terminal::{self, OpenRemoteTerminal, OpenRemoteTerminalError},
        open_terminal::{self, Error, OpenTerminal},
    },
};
use mimux_models::{RemoteHost, terminal::SessionName};
use mimux_wire::{
    pb,
    terminal::{
        TerminalBandwidthMode, TerminalDimensions, TerminalHello, TerminalReconnectPolicy,
        TerminalRejection, TerminalServerFrame, TerminalStreamState, TerminalTarget,
        TerminalVisibility, decode_terminal_hello,
    },
};

use super::{StreamSocket, reset_stream};
use crate::{
    ECHO_TERM,
    recent_files::RecentFileBridge,
    state::{AppState, StreamState},
    stream::{self, server_frame},
};

async fn reject(mut socket: StreamSocket, error: TerminalRejection) -> anyhow::Result<()> {
    let frame = server_frame(&TerminalServerFrame::Rejected { error });
    tokio::time::timeout(
        Duration::from_millis(stream::limits::CLOSE_GRACE_MS),
        async {
            socket.writer.send(frame).await?;
            socket.writer.close().await
        },
    )
    .await
    .context("timed out sending terminal rejection")?
    .context("failed to send terminal rejection")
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
            | TerminalClientError::AlreadyExists { .. }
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

struct TerminalStreamPolicy {
    reconnect: TerminalReconnectPolicy,
    state: TerminalStreamState,
    bandwidth: TerminalBandwidthMode,
}

async fn accept_terminal_socket(
    mut socket: StreamSocket,
    session: Box<dyn TerminalSession>,
    capture_label: String,
    policy: TerminalStreamPolicy,
    recent_files: Option<RecentFileBridge>,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    socket
        .writer
        .send(server_frame(&TerminalServerFrame::Hello {
            reconnect_policy: policy.reconnect,
            stream_state: policy.state,
            bandwidth_mode: Some(policy.bandwidth),
        }))
        .await
        .context("failed to send terminal server hello")?;
    if let Some(recent_files) = &recent_files {
        socket
            .writer
            .send(server_frame(&TerminalServerFrame::RecentFiles(
                recent_files.snapshot(),
            )))
            .await
            .context("failed to send terminal recent files")?;
    }
    tracing::info!(session = %capture_label, mode = ?policy.bandwidth, "terminal bandwidth mode negotiated");
    stream::bridge(
        socket,
        session,
        capture_label,
        recent_files,
        cancellation,
        policy.bandwidth,
    )
    .await;
    Ok(())
}

async fn handle_named_terminal_socket(
    socket: StreamSocket,
    state: AppState,
    session_name: SessionName,
    dimensions: TerminalDimensions,
    visibility: TerminalVisibility,
    cancellation: crate::connections::ConnectionCancellation,
    bandwidth_mode: TerminalBandwidthMode,
) -> anyhow::Result<()> {
    let stream_state = state.stream.clone();
    if session_name.as_ref() == ECHO_TERM {
        return match stream::open_echo_session(&stream_state, dimensions) {
            Ok(session) => {
                accept_terminal_socket(
                    socket,
                    session,
                    "echo".to_owned(),
                    TerminalStreamPolicy {
                        reconnect: TerminalReconnectPolicy::Explicit,
                        state: TerminalStreamState::Fresh,
                        bandwidth: bandwidth_mode,
                    },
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
            visibility,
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
    let recent_files = match RecentFileBridge::new(session_name, &state).await {
        Ok(recent_files) => recent_files,
        Err(error) => {
            close_terminal_error(socket, Error::Preparation(error)).await?;
            return Ok(());
        }
    };
    accept_terminal_socket(
        socket,
        opened.session,
        label,
        TerminalStreamPolicy {
            reconnect: TerminalReconnectPolicy::Automatic,
            state: match state.active_terminal_shell_lifecycle {
                mimux_models::TerminalShellLifecycle::Multiplexer(_) => TerminalStreamState::Fresh,
                mimux_models::TerminalShellLifecycle::Shell => TerminalStreamState::Continued,
            },
            bandwidth: bandwidth_mode,
        },
        Some(recent_files),
        cancellation,
    )
    .await
}

/// Relays a session on a configured host. Its quick-read paths, activity, and directories live on
/// that host, so the stream reports none of them.
async fn handle_remote_terminal_socket(
    socket: StreamSocket,
    state: AppState,
    host: RemoteHost,
    session_name: SessionName,
    dimensions: TerminalDimensions,
    cancellation: crate::connections::ConnectionCancellation,
    bandwidth_mode: TerminalBandwidthMode,
) -> anyhow::Result<()> {
    let label = format!("{host}:{session_name}");
    // Held through publication, so this observation cannot replace a newer create or delete's.
    let host_operation = state.remote_hosts.lock_host_operation(&host).await;
    let opened = open_remote_terminal::execute(
        OpenRemoteTerminal {
            host,
            session_name,
            dimensions,
        },
        &state.remote_hosts.snapshot(),
        &state.remote_hosts.client,
    )
    .await
    .map(|opened| {
        if let Some(observation) = opened.observation {
            state.remote_hosts.record_observation(observation);
        }
        opened.session
    });
    drop(host_operation);
    let session = match opened {
        Ok(session) => session,
        Err(OpenRemoteTerminalError::SessionNotFound(session)) => {
            return reject(
                socket,
                TerminalRejection::SessionNotFound {
                    session_name: session.name().clone(),
                },
            )
            .await;
        }
        Err(error) => {
            tracing::warn!(
                session = %label,
                error = format!("{error:#}"),
                "remote terminal open failed"
            );
            return reject(socket, TerminalRejection::OpenFailed).await;
        }
    };
    accept_terminal_socket(
        socket,
        session,
        label,
        TerminalStreamPolicy {
            reconnect: TerminalReconnectPolicy::Automatic,
            state: TerminalStreamState::Fresh,
            bandwidth: bandwidth_mode,
        },
        None,
        cancellation,
    )
    .await
}

async fn handle_picker_terminal_socket(
    socket: StreamSocket,
    stream_state: StreamState,
    dimensions: TerminalDimensions,
    cancellation: crate::connections::ConnectionCancellation,
    bandwidth_mode: TerminalBandwidthMode,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream_state.spec, &stream_state.cwd, dimensions) {
        Ok(session) => {
            accept_terminal_socket(
                socket,
                Box::new(session),
                stream::PICK_CAPTURE_LABEL.to_owned(),
                TerminalStreamPolicy {
                    reconnect: TerminalReconnectPolicy::Explicit,
                    state: TerminalStreamState::Fresh,
                    bandwidth: bandwidth_mode,
                },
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
    hello: pb::TerminalClientHello,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let TerminalHello {
        target,
        dimensions,
        bandwidth_mode,
        visibility,
    } = match decode_terminal_hello(hello) {
        Ok(hello) => hello,
        Err(error) => {
            tracing::warn!(%error, "invalid terminal hello");
            reset_stream(&mut socket.writer);
            return Ok(());
        }
    };

    match target {
        TerminalTarget::Named(session) => match session.host() {
            Some(host) => {
                handle_remote_terminal_socket(
                    socket,
                    state.clone(),
                    host.clone(),
                    session.name().clone(),
                    dimensions,
                    cancellation,
                    bandwidth_mode,
                )
                .await
            }
            None => {
                handle_named_terminal_socket(
                    socket,
                    state,
                    session.name().clone(),
                    dimensions,
                    visibility,
                    cancellation,
                    bandwidth_mode,
                )
                .await
            }
        },
        TerminalTarget::Picker => {
            handle_picker_terminal_socket(
                socket,
                state.stream.clone(),
                dimensions,
                cancellation,
                bandwidth_mode,
            )
            .await
        }
    }
}
