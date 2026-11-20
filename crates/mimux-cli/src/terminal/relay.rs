//! `mimux terminal relay`: a terminal stream of this machine's server for another host's Mimux,
//! which runs it through `ssh` to show one of this machine's sessions on its tabs.

use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use mimux_client::{request, streaming::StreamConnection};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::{
    pb,
    streaming::FRAME_BYTES_MAX,
    terminal::{TerminalTarget, decode_terminal_hello},
};
use prost::{Message as _, bytes::Bytes};
use tokio::{io::AsyncWrite, sync::mpsc};

use super::stdio_frames;
use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

pub(super) async fn run(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let mut input = stdio_frames::input_frames(FRAME_BYTES_MAX, "a terminal frame");
    let hello = input.recv().await.ok_or_else(|| {
        Error::InvalidInvocation("standard input ended before the terminal hello".to_owned())
    })??;
    let hello = local_hello(&hello)?;
    let client = rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let unavailable =
        |error: mimux_client::streaming::StreamError| Error::Unavailable(error.to_string());
    let connection = StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}"))
        .await
        .map_err(unavailable)?;
    let result = match connection
        .open(pb::stream_open::Request::Terminal(hello))
        .await
    {
        Ok(stream) => {
            let (outgoing, incoming) = stream.split();
            relay(input, tokio::io::stdout(), incoming, outgoing).await
        }
        Err(error) => Err(unavailable(error)),
    };
    connection.close().await;
    result.map(|()| Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr: String::new(),
    })
}

/// Decodes the hello, which may name only a session of this machine, so a relay never reaches
/// on to another host.
fn local_hello(encoded: &[u8]) -> Result<pb::TerminalClientHello, Error> {
    let invalid = |error: &dyn std::fmt::Display| Error::InvalidInvocation(error.to_string());
    let hello = pb::TerminalClientHello::decode(encoded).map_err(|error| invalid(&error))?;
    match decode_terminal_hello(hello.clone())
        .map_err(|error| invalid(&error))?
        .target
    {
        TerminalTarget::Named(session) if session.host().is_none() => Ok(hello),
        _ => Err(Error::InvalidInvocation(
            "a relay shows only a named session of this machine".to_owned(),
        )),
    }
}

/// Passes client frames from `input` to the server and the server's frames to `output`, until
/// either side ends. A server that ends the stream ends the relay successfully; the frames it
/// sent tell whether the session ended.
async fn relay(
    mut input: mpsc::Receiver<Result<Vec<u8>, Error>>,
    mut output: impl AsyncWrite + Unpin,
    mut incoming: impl Stream<Item = std::io::Result<Bytes>> + Unpin,
    mut outgoing: impl Sink<Bytes, Error = std::io::Error> + Unpin,
) -> Result<(), Error> {
    loop {
        tokio::select! {
            frame = input.recv() => {
                let Some(frame) = frame else { return Ok(()) };
                outgoing.send(Bytes::from(frame?)).await.map_err(|error| {
                    Error::Unavailable(format!("the server stopped reading the terminal: {error}"))
                })?;
            }
            frame = incoming.next() => {
                let frame = match frame {
                    None => return Ok(()),
                    Some(Ok(frame)) => frame,
                    Some(Err(error)) => {
                        return Err(Error::Unavailable(format!("the terminal stream failed: {error}")));
                    }
                };
                if stdio_frames::write_frame(&mut output, &frame).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use mimux_models::{HostSession, RemoteHost, SessionName};
    use mimux_wire::terminal::{
        TerminalDimensions, TerminalHello, TerminalVisibility, encode_terminal_hello,
    };

    use super::*;

    fn hello(target: TerminalTarget) -> Vec<u8> {
        encode_terminal_hello(&TerminalHello {
            held_recent_files: None,
            target,
            dimensions: TerminalDimensions::try_new(80, 24).unwrap(),
            visibility: TerminalVisibility::Shown,
            output_cadence: None,
        })
        .encode_to_vec()
    }

    fn work() -> SessionName {
        SessionName::try_new("work".to_owned()).unwrap()
    }

    #[test]
    fn hellos_name_only_this_machines_sessions() {
        let local = hello(TerminalTarget::Named(HostSession::local(work())));
        assert_eq!(
            local_hello(&local).unwrap().encode_to_vec(),
            local,
            "the server receives the hello as sent"
        );
        let remote = hello(TerminalTarget::Named(HostSession::remote(
            RemoteHost::try_new("studio".to_owned()).unwrap(),
            work(),
        )));
        for refused in [remote, hello(TerminalTarget::Picker), vec![0xff]] {
            assert!(matches!(
                local_hello(&refused),
                Err(Error::InvalidInvocation(_))
            ));
        }
    }

    #[tokio::test]
    async fn server_frames_reach_the_output_until_the_server_ends_the_stream() {
        let (_input_frames, input) = mpsc::channel(1);
        let incoming = futures_util::stream::iter([Ok(Bytes::from_static(&[7])), Ok(Bytes::new())]);
        let outgoing = futures_util::sink::drain().sink_map_err(|never| match never {});
        let mut output = Vec::new();
        relay(input, &mut output, incoming, outgoing).await.unwrap();
        assert_eq!(output, [0, 0, 0, 1, 7, 0, 0, 0, 0]);
    }

    #[tokio::test]
    async fn a_failed_server_stream_fails_the_relay() {
        let (_input_frames, input) = mpsc::channel(1);
        let incoming = futures_util::stream::iter([Err(std::io::Error::other("reset"))]);
        let outgoing = futures_util::sink::drain().sink_map_err(|never| match never {});
        let result = relay(input, Vec::new(), incoming, outgoing).await;
        assert!(matches!(result, Err(Error::Unavailable(_))));
    }
}
