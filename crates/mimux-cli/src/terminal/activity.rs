//! `mimux terminal activity watch`: this machine's terminal activity for another host's Mimux,
//! which runs it through `ssh` to follow the sessions it shows from here.

use std::io::Read as _;

use clap::{Args, Subcommand};
use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use mimux_client::request;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::{
    pb,
    terminal_activity::{
        self, TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX, TerminalActivityClientFrame,
        TerminalActivityFrameDeflater,
    },
};
use prost::bytes::Bytes;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt as _},
    sync::mpsc,
};

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

/// Bounds the subscriptions read ahead of the server stream.
const INPUT_FRAMES_QUEUE_MAX: usize = 4;

#[derive(Debug, Args)]
pub(super) struct Arguments {
    #[command(subcommand)]
    command: ActivityCommand,
}

#[derive(Debug, Subcommand)]
enum ActivityCommand {
    /// Stream the activity of this machine's sessions that standard input subscribes to, until
    /// it closes. Both directions carry length-prefixed activity stream frames; output frames
    /// may be compressed.
    #[command(hide = true)]
    Watch,
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    match arguments.command {
        ActivityCommand::Watch => watch(port).await,
    }
}

async fn watch(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let origin = format!("http://127.0.0.1:{port}");
    let unavailable =
        |error: mimux_client::streaming::StreamError| Error::Unavailable(error.to_string());
    let connection = mimux_client::streaming::StreamConnection::connect(bootstrap, &origin)
        .await
        .map_err(unavailable)?;
    let stream = connection
        .open(pb::stream_open::Request::Activity(true))
        .await
        .map_err(unavailable)?;
    let (outgoing, incoming) = stream.split();
    let result = relay(input_frames(), tokio::io::stdout(), incoming, outgoing).await;
    connection.close().await;
    result.map(|()| Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr: String::new(),
    })
}

/// Reads standard input's length-prefixed frames on a detached thread, since Tokio's standard
/// input reads block runtime shutdown until they return. The channel closes at the end of input,
/// after reporting a frame past its bound.
fn input_frames() -> mpsc::Receiver<Result<Vec<u8>, Error>> {
    let (frames, received) = mpsc::channel(INPUT_FRAMES_QUEUE_MAX);
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        loop {
            let mut length = [0; 4];
            if input.read_exact(&mut length).is_err() {
                return;
            }
            let length = u32::from_be_bytes(length) as usize;
            if length > TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX {
                let _ = frames.blocking_send(Err(Error::InvalidInvocation(format!(
                    "an activity subscription of {length} bytes exceeds \
                     {TERMINAL_ACTIVITY_CLIENT_FRAME_BYTES_MAX}"
                ))));
                return;
            }
            let mut frame = vec![0; length];
            if input.read_exact(&mut frame).is_err() || frames.blocking_send(Ok(frame)).is_err() {
                return;
            }
        }
    });
    received
}

/// Passes subscriptions from `input` to the server, asking for this machine's subscribed
/// sessions alone, and its frames to `output`, until `input` closes.
async fn relay(
    mut input: mpsc::Receiver<Result<Vec<u8>, Error>>,
    mut output: impl AsyncWrite + Unpin,
    mut incoming: impl Stream<Item = std::io::Result<Bytes>> + Unpin,
    mut outgoing: impl Sink<Bytes, Error = std::io::Error> + Unpin,
) -> Result<(), Error> {
    let mut deflater = TerminalActivityFrameDeflater::default();
    loop {
        tokio::select! {
            frame = input.recv() => {
                let Some(frame) = frame else { return Ok(()) };
                let frame = match terminal_activity::decode_client(&frame?) {
                    Ok(TerminalActivityClientFrame::Subscribe(subscriptions)) => {
                        terminal_activity::encode_host_subscription(&subscriptions)
                    }
                    Ok(TerminalActivityClientFrame::Refresh) => {
                        terminal_activity::encode_client(TerminalActivityClientFrame::Refresh)
                    }
                    Err(error) => return Err(Error::InvalidInvocation(error.to_string())),
                };
                outgoing.send(Bytes::from(frame)).await.map_err(|error| {
                    Error::Unavailable(format!("the server stopped reading activity: {error}"))
                })?;
            }
            frame = incoming.next() => {
                let Some(Ok(frame)) = frame else {
                    return Err(Error::Unavailable("the server ended the activity stream".to_owned()));
                };
                let frame = deflater
                    .deflate(frame.to_vec())
                    .map_err(|error| Error::Unexpected(error.to_string()))?;
                let length = u32::try_from(frame.len())
                    .map_err(|_| Error::Unexpected("an activity frame is too large".to_owned()))?;
                let written = async {
                    output.write_all(&length.to_be_bytes()).await?;
                    output.write_all(&frame).await?;
                    output.flush().await
                };
                if written.await.is_err() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use mimux_models::{
        RemoteHost,
        terminal_activity::{
            TerminalActivitySession, TerminalActivitySessionName, TerminalActivitySnapshot,
            TerminalActivitySubscriptions, TerminalAttentionVersion, TerminalSessionActivities,
            TerminalSessionActivity, TerminalTitle,
        },
    };
    use mimux_wire::terminal_activity::{
        DecodedClientFrame, TerminalActivityFrameInflater, decode_client_frame, decode_following,
    };

    use super::*;

    fn local(name: &str) -> TerminalActivitySession {
        TerminalActivitySession::local(
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn snapshot(revision: u64) -> TerminalActivitySnapshot {
        TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([(
                local("work"),
                TerminalSessionActivity {
                    attention: Some(TerminalAttentionVersion::new(3, revision)),
                    title: TerminalTitle::from_text("cargo test"),
                },
            )])
            .unwrap(),
        )
    }

    fn output_frames(mut output: &[u8]) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        while let Some((length, rest)) = output.split_first_chunk::<4>() {
            let (frame, rest) = rest.split_at(u32::from_be_bytes(*length) as usize);
            frames.push(frame.to_vec());
            output = rest;
        }
        frames
    }

    #[tokio::test]
    async fn subscriptions_ask_for_this_machines_sessions_alone_and_frames_reach_the_output() {
        let (input_frames, input) = mpsc::channel(4);
        let subscriptions = TerminalActivitySubscriptions::try_new(
            vec![
                local("work"),
                TerminalActivitySession::remote(
                    RemoteHost::try_new("studio".to_owned()).unwrap(),
                    TerminalActivitySessionName::try_new("lab".to_owned()).unwrap(),
                ),
            ],
            Some(local("work")),
        )
        .unwrap();
        input_frames
            .send(Ok(terminal_activity::encode_client(
                TerminalActivityClientFrame::Subscribe(subscriptions),
            )))
            .await
            .unwrap();
        let (server_frames, received) = mpsc::channel::<std::io::Result<Bytes>>(4);
        for revision in [1, 2] {
            server_frames
                .send(Ok(terminal_activity::encode(&snapshot(revision)).into()))
                .await
                .unwrap();
        }
        let sent = Arc::new(Mutex::new(Vec::new()));
        let outgoing = futures_util::sink::unfold(Arc::clone(&sent), |sent, frame: Bytes| async {
            sent.lock().unwrap().push(frame);
            Ok::<_, std::io::Error>(sent)
        });
        let incoming = futures_util::stream::unfold(received, |mut received| async {
            received.recv().await.map(|frame| (frame, received))
        });
        let mut output = Vec::new();
        let relaying = relay(input, &mut output, Box::pin(incoming), Box::pin(outgoing));
        let closing = async {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            drop(input_frames);
        };
        let (relayed, ()) = tokio::join!(relaying, closing);
        relayed.unwrap();

        let DecodedClientFrame {
            frame,
            subscribed_sessions_only,
            ..
        } = decode_client_frame(&sent.lock().unwrap()[0]).unwrap();
        assert!(subscribed_sessions_only);
        assert_eq!(
            frame,
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(vec![local("work")], Some(local("work")))
                    .unwrap()
            )
        );
        let mut inflater = TerminalActivityFrameInflater::default();
        let mut previous = TerminalActivitySnapshot::Unavailable;
        let frames = output_frames(&output);
        assert_eq!(frames.len(), 2);
        for (frame, revision) in frames.into_iter().zip([1, 2]) {
            previous = decode_following(&previous, &inflater.inflate(frame).unwrap()).unwrap();
            assert_eq!(previous, snapshot(revision));
        }
    }

    #[tokio::test]
    async fn an_ended_server_stream_or_invalid_subscription_fails() {
        let (_input_frames, input) = mpsc::channel(1);
        let ended = relay(
            input,
            Vec::new(),
            futures_util::stream::empty(),
            futures_util::sink::drain().sink_map_err(|never| match never {}),
        )
        .await;
        assert!(matches!(ended, Err(Error::Unavailable(_))));

        let (input_frames, input) = mpsc::channel(1);
        input_frames.send(Ok(vec![0xff, 0xff])).await.unwrap();
        let invalid = relay(
            input,
            Vec::new(),
            futures_util::stream::pending(),
            futures_util::sink::drain().sink_map_err(|never| match never {}),
        )
        .await;
        assert!(matches!(invalid, Err(Error::InvalidInvocation(_))));
    }
}
