//! Terminal PTY stream opening and handshake.

use std::time::{Duration, Instant};

use anyhow::Context as _;
use futures_util::SinkExt as _;
use mimux_application::{
    ports::{TerminalClientError, TerminalSession},
    terminal::{
        open_remote_terminal::{self, OpenRemoteTerminal, OpenRemoteTerminalError},
        open_terminal::{self, Error, OpenTerminal},
        remote_host_admission,
    },
};
use mimux_models::{
    RemoteHost, RemoteHostSignOfLife, TerminalMultiplexer,
    terminal::{SessionName, TerminalViewer},
};
use mimux_wire::{
    feed_fingerprint::FeedFingerprint,
    pb,
    terminal::{
        TerminalDimensions, TerminalHello, TerminalOutputCadence, TerminalRecentFilesUpdate,
        TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame,
        TerminalServerFrameEncoder, TerminalStreamState, TerminalTarget, decode_terminal_hello,
        recent_files_fingerprint,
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
            | TerminalClientError::HostUnreachable { .. }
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

/// What a terminal hello asks of the stream it opens.
struct TerminalOpening {
    resize_notifications: bool,
    dimensions: TerminalDimensions,
    viewer: TerminalViewer,
    output_cadence: Option<TerminalOutputCadence>,
    held_recent_files: Option<FeedFingerprint>,
}

/// A session's recent files and the fingerprint of the list the client says it holds, which the
/// stream's first list is left out for when they match.
struct HeldRecentFiles {
    bridge: RecentFileBridge,
    held: Option<FeedFingerprint>,
}

struct TerminalStreamPolicy {
    resize_notifications: bool,
    reconnect: TerminalReconnectPolicy,
    state: TerminalStreamState,
    multiplexer: Option<TerminalMultiplexer>,
    /// Records the stream's input as this machine's terminal in use, for sessions it runs.
    terminal_use: Option<crate::sleep_hold::TerminalUse>,
}

/// Shuts a session down off the async workers, since it waits for its process to exit.
async fn shutdown_session(session: Box<dyn TerminalSession>) {
    if let Err(error) = tokio::task::spawn_blocking(move || session.shutdown()).await {
        tracing::warn!(%error, "terminal shutdown worker failed");
    }
}

async fn accept_terminal_socket(
    mut socket: StreamSocket,
    session: Box<dyn TerminalSession>,
    capture_label: String,
    policy: TerminalStreamPolicy,
    recent_files: Option<HeldRecentFiles>,
    output_cadence: Option<TerminalOutputCadence>,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let resize_notifications = policy.resize_notifications;
    let terminal_use = policy.terminal_use.clone();
    let (encoder, recent_files, recent_files_sent) =
        match send_handshake(&mut socket, policy, recent_files).await {
            Ok(sent) => sent,
            Err(error) => {
                shutdown_session(session).await;
                return Err(error);
            }
        };
    stream::bridge(
        socket,
        session,
        stream::BridgeOutput {
            resize_notifications,
            capture_label,
            encoder,
            recent_files,
            recent_files_sent,
            output_cadence,
            terminal_use,
        },
        cancellation,
    )
    .await;
    Ok(())
}

/// Sends the server hello and, unless the client holds them, the session's recent files; returns
/// the encoder that continues their compression history and the recent files sent.
async fn send_handshake(
    socket: &mut StreamSocket,
    policy: TerminalStreamPolicy,
    recent_files: Option<HeldRecentFiles>,
) -> anyhow::Result<(
    TerminalServerFrameEncoder,
    Option<RecentFileBridge>,
    mimux_models::RecentFiles,
)> {
    let mut encoder = TerminalServerFrameEncoder::default();
    let hello = encoder.encode(&TerminalServerFrame::Hello {
        reconnect_policy: policy.reconnect,
        stream_state: policy.state,
        multiplexer: policy.multiplexer,
    })?;
    socket
        .writer
        .send(hello.bytes)
        .await
        .context("failed to send terminal server hello")?;
    let (recent_files, recent_files_sent) = match recent_files {
        Some(HeldRecentFiles { bridge, held }) => {
            let snapshot = bridge.snapshot();
            if held != Some(recent_files_fingerprint(&snapshot)) {
                let frame = encoder.encode(&TerminalServerFrame::RecentFiles(
                    TerminalRecentFilesUpdate::Replaced(snapshot.clone()),
                ))?;
                socket
                    .writer
                    .send(frame.bytes)
                    .await
                    .context("failed to send terminal recent files")?;
            }
            (Some(bridge), snapshot)
        }
        None => (None, mimux_models::RecentFiles::default()),
    };
    Ok((encoder, recent_files, recent_files_sent))
}

async fn handle_named_terminal_socket(
    socket: StreamSocket,
    state: AppState,
    session_name: SessionName,
    opening: TerminalOpening,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let TerminalOpening {
        resize_notifications,
        dimensions,
        viewer,
        output_cadence,
        held_recent_files,
    } = opening;
    let stream_state = state.stream.clone();
    if session_name.as_ref() == ECHO_TERM {
        return match stream::open_echo_session(&stream_state, dimensions) {
            Ok(session) => {
                accept_terminal_socket(
                    socket,
                    session,
                    "echo".to_owned(),
                    TerminalStreamPolicy {
                        resize_notifications,
                        reconnect: TerminalReconnectPolicy::Explicit,
                        state: TerminalStreamState::Fresh,
                        multiplexer: None,
                        terminal_use: Some(state.sleep_holds.terminal_use()),
                    },
                    None,
                    output_cadence,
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

    let started = std::time::Instant::now();
    let opened = open_terminal::execute(
        OpenTerminal {
            session_name: session_name.clone(),
            dimensions,
            viewer,
        },
        state.active_terminal_shell_lifecycle,
        &state.database,
        state.terminal.clone(),
    )
    .await;
    tracing::info!(
        session = %session_name.as_ref(),
        open_ms = started.elapsed().as_millis(),
        opened = opened.is_ok(),
        "local terminal open finished"
    );
    let opened = match opened {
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
            shutdown_session(opened.session).await;
            close_terminal_error(socket, Error::Preparation(error)).await?;
            return Ok(());
        }
    };
    accept_terminal_socket(
        socket,
        opened.session,
        label,
        TerminalStreamPolicy {
            resize_notifications,
            reconnect: TerminalReconnectPolicy::Automatic,
            state: match state.active_terminal_shell_lifecycle {
                mimux_models::TerminalShellLifecycle::Multiplexer(_) => TerminalStreamState::Fresh,
                mimux_models::TerminalShellLifecycle::Shell => TerminalStreamState::Continued,
            },
            multiplexer: state.active_terminal_shell_lifecycle.multiplexer(),
            terminal_use: Some(state.sleep_holds.terminal_use()),
        },
        Some(HeldRecentFiles {
            bridge: recent_files,
            held: held_recent_files,
        }),
        output_cadence,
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
    opening: TerminalOpening,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    let TerminalOpening {
        resize_notifications,
        dimensions,
        viewer,
        output_cadence,
        held_recent_files: _,
    } = opening;
    let label = format!("{host}:{session_name}");
    // Decided before the host lock, which a scan of a host that is not answering holds for seconds.
    if let Err(error) = remote_host_admission::admit(&host, &state.remote_hosts.snapshot()) {
        return refuse_remote_terminal(socket, &state, &label, error.into()).await;
    }
    let started = Instant::now();
    // Held through publication, so this observation cannot replace a newer create or delete's.
    let host_operation = state.remote_hosts.lock_host_operation(&host).await;
    let locked = Instant::now();
    let opened = match open_remote_terminal::execute(
        OpenRemoteTerminal {
            host: host.clone(),
            session_name,
            dimensions,
            viewer,
        },
        &state.remote_hosts.snapshot(),
        &state.remote_hosts.client,
        &crate::remote_hosts::RelayedTerminals::new(state.remote_hosts.clone()),
    )
    .await
    {
        Ok(opened) => {
            if let Some(observation) = opened.observation {
                state.remote_hosts.record_observation(observation, locked);
            }
            state
                .remote_hosts
                .observe_sign_of_life(&host, RemoteHostSignOfLife::TerminalOpened);
            Ok(opened.session)
        }
        Err(OpenRemoteTerminalError::Terminal(TerminalClientError::HostUnreachable {
            failure,
            error,
        })) => {
            tracing::warn!(session = %label, error = format!("{error:#}"), "remote terminal host is not answering");
            Err(state
                .remote_hosts
                .record_unreachable(&host, locked, failure, &error)
                .await
                .map_or(
                    OpenRemoteTerminalError::Terminal(TerminalClientError::HostUnreachable {
                        failure,
                        error,
                    }),
                    |unavailable| OpenRemoteTerminalError::HostUnavailable(Box::new(unavailable)),
                ))
        }
        Err(error) => Err(error),
    };
    drop(host_operation);
    tracing::info!(
        session = %label,
        host_lock_wait_ms = locked.duration_since(started).as_millis(),
        open_ms = locked.elapsed().as_millis(),
        opened = opened.is_ok(),
        "remote terminal open finished"
    );
    let session = match opened {
        Ok(session) => session,
        Err(error) => return refuse_remote_terminal(socket, &state, &label, error).await,
    };
    accept_terminal_socket(
        socket,
        session,
        label,
        TerminalStreamPolicy {
            resize_notifications,
            reconnect: TerminalReconnectPolicy::Automatic,
            state: TerminalStreamState::Fresh,
            multiplexer: None,
            terminal_use: None,
        },
        None,
        output_cadence,
        cancellation,
    )
    .await
}

/// Answers an attachment to a configured host's session that did not open.
async fn refuse_remote_terminal(
    socket: StreamSocket,
    state: &AppState,
    label: &str,
    error: OpenRemoteTerminalError,
) -> anyhow::Result<()> {
    match error {
        OpenRemoteTerminalError::SessionNotFound(session) => {
            reject(
                socket,
                TerminalRejection::SessionNotFound {
                    session_name: session.name().clone(),
                },
            )
            .await
        }
        OpenRemoteTerminalError::HostUnavailable(unavailable) => {
            tracing::debug!(
                session = %label,
                reason = unavailable.reason(),
                "refusing a terminal on a host that is not answering"
            );
            // Tried even while Tailscale holds it as gone, so a host that answers again is listed
            // as running within the requested spacing.
            state.remote_hosts.request_attempt();
            reject(socket, TerminalRejection::HostUnavailable(*unavailable)).await
        }
        error @ OpenRemoteTerminalError::UnknownHost(_) => {
            tracing::warn!(session = %label, %error, "remote terminal host is not configured");
            reject(socket, TerminalRejection::OpenFailed).await
        }
        error => {
            tracing::warn!(
                session = %label,
                error = ?error,
                "remote terminal open failed"
            );
            // Closing before the hello keeps the previous screen and permits reconnecting.
            Ok(())
        }
    }
}

async fn handle_picker_terminal_socket(
    socket: StreamSocket,
    stream_state: StreamState,
    dimensions: TerminalDimensions,
    output_cadence: Option<TerminalOutputCadence>,
    cancellation: crate::connections::ConnectionCancellation,
) -> anyhow::Result<()> {
    match mimux_infra::pty::PtyProcess::spawn(&stream_state.spec, &stream_state.cwd, dimensions) {
        Ok(session) => {
            accept_terminal_socket(
                socket,
                Box::new(session),
                stream::PICK_CAPTURE_LABEL.to_owned(),
                TerminalStreamPolicy {
                    resize_notifications: false,
                    reconnect: TerminalReconnectPolicy::Explicit,
                    state: TerminalStreamState::Fresh,
                    multiplexer: None,
                    terminal_use: None,
                },
                None,
                output_cadence,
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
        resize_notifications,
        target,
        dimensions,
        visibility,
        phone,
        output_cadence,
        held_recent_files,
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
                    TerminalOpening {
                        resize_notifications,
                        dimensions,
                        viewer: TerminalViewer { visibility, phone },
                        output_cadence,
                        held_recent_files,
                    },
                    cancellation,
                )
                .await
            }
            None => {
                handle_named_terminal_socket(
                    socket,
                    state,
                    session.name().clone(),
                    TerminalOpening {
                        resize_notifications,
                        dimensions,
                        viewer: TerminalViewer { visibility, phone },
                        output_cadence,
                        held_recent_files,
                    },
                    cancellation,
                )
                .await
            }
        },
        TerminalTarget::Picker => {
            handle_picker_terminal_socket(
                socket,
                state.stream.clone(),
                dimensions,
                output_cadence,
                cancellation,
            )
            .await
        }
    }
}
