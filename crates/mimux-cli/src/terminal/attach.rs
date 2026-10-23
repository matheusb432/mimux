use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_application::ghostty::require_tmux;
use mimux_client::{request, streaming::StreamConnection};
use mimux_models::{SessionName, connections::ConfiguredServerPort};
use mimux_wire::{
    pb,
    terminal::{
        TerminalBandwidthMode, TerminalClientFrame, TerminalData, TerminalHello, TerminalRejection,
        TerminalServerFrame, TerminalStreamState, TerminalTarget, TerminalVisibility,
        decode_terminal_server_frame, encode_terminal_client_frame, encode_terminal_hello,
    },
};
use tokio::signal::unix::{SignalKind, signal};

use super::tty::Tty;
use crate::{error::Error, output::Outcome, rpc::desktop_client::RpcDesktopClient};

const DETACH: u8 = 0x1d;

enum AttachmentEnd {
    Detached,
    Ended,
    Rejected(TerminalRejection),
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    session: SessionName,
    managed: bool,
) -> Result<Outcome, Error> {
    let terminal = Tty::open().map_err(|error| Error::InvalidInvocation(format!("{error:#}")))?;
    let mut hangup = signal(SignalKind::hangup()).map_err(|error| unavailable(&error))?;
    let mut terminate = signal(SignalKind::terminate()).map_err(|error| unavailable(&error))?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|error| unavailable(&error))?;
    let mut transport = None;
    let result = tokio::select! {
        result = attach_loop(port, &session, &terminal, managed, &mut transport) => result,
        _ = hangup.recv() => Ok(()),
        _ = terminate.recv() => Ok(()),
        _ = interrupt.recv() => Ok(()),
    };
    close_transport(&mut transport).await;
    result.map_err(|error| Error::Unavailable(format!("{error:#}")))?;
    Ok(Outcome::success(""))
}

async fn close_transport(transport: &mut Option<StreamConnection>) {
    if let Some(connection) = transport.as_ref() {
        connection.close().await;
    }
    // Retain the handle across the await so signal cancellation can finish closing it.
    *transport = None;
}

fn unavailable(error: &std::io::Error) -> Error {
    Error::Unavailable(format!(
        "installing terminal signal handling failed: {error}"
    ))
}

async fn attach_loop(
    port: ConfiguredServerPort,
    session: &SessionName,
    terminal: &Tty,
    managed: bool,
    transport: &mut Option<StreamConnection>,
) -> anyhow::Result<()> {
    let mut delay = Duration::from_millis(500);
    let mut create_missing = false;
    loop {
        let result = attach(port, session, terminal, managed, transport).await;
        close_transport(transport).await;
        let prompt = match result {
            Ok(AttachmentEnd::Detached) => return Ok(()),
            Ok(AttachmentEnd::Ended) if !managed => return Ok(()),
            Ok(AttachmentEnd::Ended) => {
                "Session ended. Enter reopens it; Ctrl+] detaches.".to_owned()
            }
            Ok(AttachmentEnd::Rejected(rejection)) if !managed => {
                anyhow::bail!("terminal rejected: {}", describe(&rejection))
            }
            Ok(AttachmentEnd::Rejected(TerminalRejection::SessionNotFound { .. }))
                if create_missing =>
            {
                create_missing = false;
                match create_session(port, session).await {
                    Ok(()) => continue,
                    Err(error) => format!(
                        "Creating {session} failed: {error:#}\r\nEnter retries; Ctrl+] detaches."
                    ),
                }
            }
            Ok(AttachmentEnd::Rejected(TerminalRejection::SessionNotFound { .. })) => {
                format!("Session {session} does not exist. Enter creates it; Ctrl+] detaches.")
            }
            Ok(AttachmentEnd::Rejected(rejection)) => format!(
                "Terminal rejected: {}.\r\nEnter retries; Ctrl+] detaches.",
                describe(&rejection)
            ),
            Err(error) if !managed => return Err(error),
            Err(error) => {
                terminal
                    .write(
                        format!(
                            "\r\nDisconnected: {error:#}\r\nReconnecting; Ctrl+] detaches.\r\n"
                        )
                        .as_bytes(),
                    )
                    .await?;
                let retry = tokio::time::sleep(delay);
                tokio::pin!(retry);
                let mut discarded = [0; 1024];
                loop {
                    tokio::select! {
                        () = &mut retry => break,
                        length = terminal.read(&mut discarded) => {
                            let length = length?;
                            if length == 0 || discarded[..length].contains(&DETACH) {
                                return Ok(());
                            }
                        }
                    }
                }
                delay = (delay * 2).min(Duration::from_secs(5));
                continue;
            }
        };
        terminal
            .write(format!("\r\n{prompt}\r\n").as_bytes())
            .await?;
        delay = Duration::from_millis(500);
        let mut input = [0; 1024];
        loop {
            let length = terminal.read(&mut input).await?;
            if length == 0 || input[..length].contains(&DETACH) {
                return Ok(());
            }
            if input[..length].contains(&b'\r') || input[..length].contains(&b'\n') {
                break;
            }
        }
        create_missing = true;
    }
}

fn describe(rejection: &TerminalRejection) -> String {
    match rejection {
        TerminalRejection::SessionNotFound { session_name } => {
            format!("session {session_name} does not exist")
        }
        TerminalRejection::SessionInspectionFailed => "inspecting the session failed".to_owned(),
        TerminalRejection::OpenFailed => "opening the terminal failed".to_owned(),
    }
}

async fn create_session(port: ConfiguredServerPort, session: &SessionName) -> anyhow::Result<()> {
    let client = crate::rpc::connect(port).await?;
    client
        .terminal_sessions()
        .ensure_terminal_session(request(pb::EnsureTerminalSessionRequest {
            session_name: session.to_string(),
            host: None,
        }))
        .await?;
    Ok(())
}

async fn attach(
    port: ConfiguredServerPort,
    session: &SessionName,
    terminal: &Tty,
    managed: bool,
    transport: &mut Option<StreamConnection>,
) -> anyhow::Result<AttachmentEnd> {
    let client = crate::rpc::connect(port).await?;
    if managed {
        require_tmux::execute((), &RpcDesktopClient::new(port, client.clone())).await?;
    }
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await?
        .into_inner();
    let transport = transport.insert(
        StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}"))
            .await
            .context("opening terminal transport")?,
    );
    let mut stream = transport
        .open(pb::stream_open::Request::Terminal(encode_terminal_hello(
            &TerminalHello {
                target: TerminalTarget::Named(mimux_models::HostSession::local(session.clone())),
                dimensions: Tty::dimensions()?,
                bandwidth_mode: TerminalBandwidthMode::Standard,
                visibility: TerminalVisibility::Shown,
            },
        )))
        .await?;
    let hello = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await?
        .context("terminal stream closed before its handshake")??;
    match decode_terminal_server_frame(hello)? {
        TerminalServerFrame::Hello { stream_state, .. } => {
            if stream_state == TerminalStreamState::Fresh {
                terminal.write(b"\x1bc").await?;
            }
        }
        TerminalServerFrame::Rejected { error } => {
            return Ok(AttachmentEnd::Rejected(error));
        }
        _ => anyhow::bail!("terminal returned an invalid handshake"),
    }
    terminal.discard_input()?;
    let mut resize = signal(SignalKind::window_change())?;
    let mut input = [0; 8192];
    loop {
        let outgoing = tokio::select! {
            length = terminal.read(&mut input) => {
                let length = length?;
                if length == 0 || input[..length].contains(&DETACH) {
                    return Ok(AttachmentEnd::Detached);
                }
                TerminalClientFrame::Input(TerminalData::try_new(Bytes::copy_from_slice(&input[..length]))?)
            }
            _ = resize.recv() => TerminalClientFrame::Resize(Tty::dimensions()?),
            frame = stream.next() => {
                let frame = frame.context("terminal connection closed")??;
                match decode_terminal_server_frame(frame)? {
                    TerminalServerFrame::Output(output) => terminal.write(output.as_bytes()).await?,
                    TerminalServerFrame::Ended => return Ok(AttachmentEnd::Ended),
                    TerminalServerFrame::Rejected { error } => return Ok(AttachmentEnd::Rejected(error)),
                    TerminalServerFrame::RecentFiles(_) | TerminalServerFrame::ResumeProbeAck(_)
                    | TerminalServerFrame::BandwidthMode(_) => {}
                    TerminalServerFrame::Hello { .. } => anyhow::bail!("terminal repeated its handshake"),
                }
                continue;
            }
        };
        tokio::time::timeout(
            Duration::from_secs(15),
            stream.send(Bytes::from(encode_terminal_client_frame(&outgoing))),
        )
        .await??;
    }
}
