use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_client::streaming::StreamConnection;
use mimux_models::{SessionName, connections::ConfiguredServerPort};
use mimux_wire::{
    pb,
    terminal::{
        TerminalClientFrame, TerminalData, TerminalHello, TerminalRejection, TerminalServerFrame,
        TerminalServerFrameDecoder, TerminalStreamState, TerminalTarget, TerminalVisibility,
        encode_terminal_client_frame, encode_terminal_hello,
    },
};
use tokio::signal::unix::{SignalKind, signal};

use super::tty::Tty;
use crate::{error::Error, output::Outcome};

const DETACH: u8 = 0x1d;

enum AttachmentEnd {
    Detached,
    Ended,
    Rejected(TerminalRejection),
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    session: SessionName,
) -> Result<Outcome, Error> {
    let terminal = Tty::open().map_err(|error| Error::InvalidInvocation(format!("{error:#}")))?;
    let mut hangup = signal(SignalKind::hangup()).map_err(|error| unavailable(&error))?;
    let mut terminate = signal(SignalKind::terminate()).map_err(|error| unavailable(&error))?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|error| unavailable(&error))?;
    let mut transport = None;
    let result = tokio::select! {
        result = attach(port, &session, &terminal, &mut transport) => result,
        _ = hangup.recv() => Ok(AttachmentEnd::Detached),
        _ = terminate.recv() => Ok(AttachmentEnd::Detached),
        _ = interrupt.recv() => Ok(AttachmentEnd::Detached),
    };
    close_transport(&mut transport).await;
    match result.map_err(|error| Error::Unavailable(format!("{error:#}")))? {
        AttachmentEnd::Detached | AttachmentEnd::Ended => Ok(Outcome::success("")),
        AttachmentEnd::Rejected(rejection) => Err(Error::Unavailable(format!(
            "terminal rejected: {}",
            describe(&rejection)
        ))),
    }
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

fn describe(rejection: &TerminalRejection) -> String {
    match rejection {
        TerminalRejection::SessionNotFound { session_name } => {
            format!("session {session_name} does not exist")
        }
        TerminalRejection::SessionInspectionFailed => "inspecting the session failed".to_owned(),
        TerminalRejection::OpenFailed => "opening the terminal failed".to_owned(),
        TerminalRejection::HostUnavailable(unavailable) => {
            let timestamp = |time: mimux_models::RemoteHostTime| {
                jiff::Timestamp::from_millisecond(time.unix_millis()).ok()
            };
            let state = crate::terminal::host_state(
                unavailable.host(),
                unavailable.cause(),
                unavailable.since().and_then(timestamp),
            );
            match unavailable.last_reached().and_then(timestamp) {
                Some(reached) => format!("{state} (last reached {reached})"),
                None => state,
            }
        }
    }
}

async fn attach(
    port: ConfiguredServerPort,
    session: &SessionName,
    terminal: &Tty,
    transport: &mut Option<StreamConnection>,
) -> anyhow::Result<AttachmentEnd> {
    let client = crate::rpc::connect(port).await?;
    let transport = transport.insert(
        crate::rpc::open_stream_connection(&client, port)
            .await
            .context("opening terminal transport")?,
    );
    // Listening before reading the size keeps a resize during the handshake.
    let mut resize = signal(SignalKind::window_change())?;
    let mut stream = transport
        .open(pb::stream_open::Request::Terminal(encode_terminal_hello(
            &TerminalHello {
                phone: false,
                resize_notifications: false,
                held_recent_files: None,
                target: TerminalTarget::Named(mimux_models::HostSession::local(session.clone())),
                dimensions: Tty::dimensions()?,
                visibility: TerminalVisibility::Shown,
                output_cadence: None,
            },
        )))
        .await?;
    let hello = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .context("the terminal handshake timed out")?
        .context("terminal stream closed before its handshake")??;
    let mut decoder = TerminalServerFrameDecoder::default();
    match decoder.decode(hello)? {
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
            _ = resize.recv() => match Tty::dimensions() {
                Ok(dimensions) => TerminalClientFrame::Resize(dimensions),
                // A terminal reports no size for a moment while it reflows; the next resize follows.
                Err(_) => continue,
            },
            frame = stream.next() => {
                let frame = frame.context("terminal connection closed")??;
                match decoder.decode(frame)? {
                    TerminalServerFrame::Output(output) => terminal.write(output.as_bytes()).await?,
                    TerminalServerFrame::Ended => return Ok(AttachmentEnd::Ended),
                    TerminalServerFrame::Rejected { error } => return Ok(AttachmentEnd::Rejected(error)),
                    TerminalServerFrame::RecentFiles(_)
                    | TerminalServerFrame::ResumeProbeAck(_)
                    | TerminalServerFrame::Resize(_)
                    | TerminalServerFrame::Attached(_) => {}
                    TerminalServerFrame::Hello { .. } => anyhow::bail!("terminal repeated its handshake"),
                }
                continue;
            }
        };
        tokio::time::timeout(
            Duration::from_secs(15),
            stream.send(Bytes::from(encode_terminal_client_frame(&outgoing))),
        )
        .await
        .context("the server stopped reading terminal input")??;
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, RemoteHostConnection, RemoteHostTime, RemoteHostUnavailable};

    use super::*;

    #[test]
    fn an_unavailable_host_is_named_with_when_it_was_last_reached() {
        let unavailable = |last_seen| {
            TerminalRejection::HostUnavailable(RemoteHostUnavailable::new(
                RemoteHost::try_new("notebook".to_owned()).unwrap(),
                "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                mimux_models::RemoteHostUnavailableCause::NotAnswering,
                RemoteHostConnection::try_new(last_seen, None, None).unwrap(),
            ))
        };
        assert_eq!(
            describe(&unavailable(Some(RemoteHostTime::from_unix_millis(
                1_700_000_000_000
            )))),
            "notebook is not answering (last reached 2023-11-14T22:13:20Z)"
        );
        assert_eq!(describe(&unavailable(None)), "notebook is not answering");
        let asleep = TerminalRejection::HostUnavailable(RemoteHostUnavailable::new(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "Tailscale holds notebook as offline".to_owned(),
            mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostConnection::try_new(
                None,
                None,
                Some(RemoteHostTime::from_unix_millis(1_700_000_000_000)),
            )
            .unwrap(),
        ));
        assert_eq!(
            describe(&asleep),
            "notebook has been asleep or off since 2023-11-14T22:13:20Z"
        );
        for (cause, expected) in [
            (
                mimux_models::RemoteHostUnavailableCause::MimuxNotAnswering,
                "notebook is on, but its Mimux is not answering",
            ),
            (
                mimux_models::RemoteHostUnavailableCause::NetworkUnreachable,
                "notebook cannot be reached over the network",
            ),
        ] {
            let rejection = TerminalRejection::HostUnavailable(RemoteHostUnavailable::new(
                RemoteHost::try_new("notebook".to_owned()).unwrap(),
                String::new(),
                cause,
                RemoteHostConnection::default(),
            ));
            assert_eq!(describe(&rejection), expected);
        }
        let announced = |cause| {
            describe(&TerminalRejection::HostUnavailable(
                RemoteHostUnavailable::new(
                    RemoteHost::try_new("notebook".to_owned()).unwrap(),
                    "notebook announced it is going to sleep".to_owned(),
                    cause,
                    RemoteHostConnection::try_new(
                        None,
                        None,
                        Some(RemoteHostTime::from_unix_millis(1_700_000_000_000)),
                    )
                    .unwrap(),
                ),
            ))
        };
        assert_eq!(
            announced(mimux_models::RemoteHostUnavailableCause::WentToSleep {
                reason: mimux_models::RemoteHostSleepReason::Idle,
            }),
            "notebook went to sleep at 2023-11-14T22:13:20Z (idle)"
        );
        assert_eq!(
            announced(mimux_models::RemoteHostUnavailableCause::WentToSleep {
                reason: mimux_models::RemoteHostSleepReason::Unknown,
            }),
            "notebook went to sleep at 2023-11-14T22:13:20Z"
        );
        assert_eq!(
            announced(mimux_models::RemoteHostUnavailableCause::ShutDown {
                kind: mimux_models::RemoteHostShutdownKind::Reboot,
            }),
            "notebook began restarting at 2023-11-14T22:13:20Z"
        );
        assert_eq!(
            announced(mimux_models::RemoteHostUnavailableCause::ShutDown {
                kind: mimux_models::RemoteHostShutdownKind::PowerOff,
            }),
            "notebook shut down at 2023-11-14T22:13:20Z"
        );
    }
}
