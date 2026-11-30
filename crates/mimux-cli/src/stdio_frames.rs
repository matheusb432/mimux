//! Length-prefixed frames on standard input and output, which another host's Mimux exchanges
//! with this machine's through `ssh`: a big-endian `u32` length, then that many bytes.

use std::{
    io::{self, Read as _},
    time::Duration,
};

use futures_util::{Sink, SinkExt as _, Stream, StreamExt as _};
use prost::bytes::Bytes;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt as _},
    sync::{mpsc, oneshot},
};

use crate::error::Error;

/// Bounds handing one input frame to the server stream.
const INPUT_FRAME_SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Bounds the frames read ahead of the server stream.
const INPUT_FRAMES_QUEUE_MAX: usize = 4;

/// Reads standard input's frames on a detached thread, since Tokio's standard input reads block
/// runtime shutdown until they return. The channel closes at the end of input, after reporting a
/// frame past `bytes_max`, which names it `frame_description`.
pub(crate) fn input_frames(
    bytes_max: usize,
    frame_description: &'static str,
) -> mpsc::Receiver<Result<Vec<u8>, Error>> {
    let (frames, received) = mpsc::channel(INPUT_FRAMES_QUEUE_MAX);
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        loop {
            let mut length = [0; 4];
            if input.read_exact(&mut length).is_err() {
                return;
            }
            let length = u32::from_be_bytes(length) as usize;
            if length > bytes_max {
                let _ = frames.blocking_send(Err(Error::InvalidInvocation(format!(
                    "{frame_description} of {length} bytes exceeds {bytes_max}"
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

/// Writes one frame and flushes it, so the reader sees it at once. The length and the frame go
/// in one write, since each write to Tokio's standard output is a trip to its blocking pool.
pub(crate) async fn write_frame(
    output: &mut (impl AsyncWrite + Unpin),
    frame: &[u8],
) -> io::Result<()> {
    let length = u32::try_from(frame.len()).map_err(io::Error::other)?;
    let mut framed = Vec::with_capacity(size_of_val(&length) + frame.len());
    framed.extend_from_slice(&length.to_be_bytes());
    framed.extend_from_slice(frame);
    output.write_all(&framed).await?;
    output.flush().await
}

/// Resolves once standard input reaches its end. Tokio's standard input reads block runtime
/// shutdown until they return, so a detached thread reads it instead; the process exits without
/// waiting for that thread.
pub(crate) fn input_closure() -> oneshot::Receiver<()> {
    let (closed, closure) = oneshot::channel();
    std::thread::spawn(move || {
        let mut discarded = [0; 256];
        let mut input = io::stdin().lock();
        while matches!(input.read(&mut discarded), Ok(read) if read > 0) {}
        let _ = closed.send(());
    });
    closure
}

/// Why [`forward_until_input_closes`] stopped.
#[derive(Debug)]
pub(crate) enum ForwardEnd {
    /// Standard input or output closed: whoever reads the frames left.
    ReaderLeft,
    /// The server ended the stream, after a frame when `answered`, and through `failure` when it
    /// failed rather than closed.
    StreamEnded {
        answered: bool,
        failure: Option<io::Error>,
    },
}

/// Sends standard input's frames, `input`, as `outgoing`, and writes `incoming` to `output` as
/// length-prefixed frames, until standard input closes, the output's reader leaves, or the server
/// ends the stream.
pub(crate) async fn exchange_until_input_closes(
    mut input: mpsc::Receiver<Result<Vec<u8>, Error>>,
    mut output: impl AsyncWrite + Unpin,
    mut incoming: impl Stream<Item = io::Result<Bytes>> + Unpin,
    mut outgoing: impl Sink<Bytes, Error = io::Error> + Unpin,
) -> Result<ForwardEnd, Error> {
    let mut answered = false;
    loop {
        tokio::select! {
            frame = input.recv() => {
                let Some(frame) = frame else { return Ok(ForwardEnd::ReaderLeft) };
                let sent = tokio::time::timeout(
                    INPUT_FRAME_SEND_TIMEOUT,
                    outgoing.send(Bytes::from(frame?)),
                )
                .await
                .unwrap_or_else(|elapsed| Err(elapsed.into()));
                if let Err(failure) = sent {
                    return Ok(ForwardEnd::StreamEnded { answered, failure: Some(failure) });
                }
            }
            frame = incoming.next() => match frame {
                None => return Ok(ForwardEnd::StreamEnded { answered, failure: None }),
                Some(Err(failure)) => {
                    return Ok(ForwardEnd::StreamEnded { answered, failure: Some(failure) });
                }
                Some(Ok(frame)) => {
                    answered = true;
                    if write_frame(&mut output, &frame).await.is_err() {
                        return Ok(ForwardEnd::ReaderLeft);
                    }
                }
            },
        }
    }
}

/// Writes `frames` to standard output as length-prefixed frames until standard input closes, its
/// reader leaves, or the server ends the stream.
pub(crate) async fn forward_until_input_closes(
    mut frames: impl Stream<Item = io::Result<Bytes>> + Unpin,
) -> ForwardEnd {
    let mut input_closed = input_closure();
    let mut output = tokio::io::stdout();
    let mut answered = false;
    loop {
        tokio::select! {
            _ = &mut input_closed => return ForwardEnd::ReaderLeft,
            frame = frames.next() => match frame {
                None => return ForwardEnd::StreamEnded { answered, failure: None },
                Some(Err(failure)) => {
                    return ForwardEnd::StreamEnded { answered, failure: Some(failure) };
                }
                Some(Ok(frame)) => {
                    answered = true;
                    if write_frame(&mut output, &frame).await.is_err() {
                        return ForwardEnd::ReaderLeft;
                    }
                }
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use futures_util::{sink, stream};

    use super::*;

    #[tokio::test]
    async fn an_exchange_carries_frames_both_ways_until_standard_input_closes() {
        let (input, received_input) = mpsc::channel(1);
        let (sent, mut received_sent) = mpsc::channel(1);
        let outgoing = Box::pin(sink::unfold(
            sent,
            async |sent: mpsc::Sender<Bytes>, frame: Bytes| {
                sent.send(frame).await.map_err(io::Error::other)?;
                Ok::<_, io::Error>(sent)
            },
        ));
        let incoming = stream::iter([Ok(Bytes::from_static(b"list"))]).chain(stream::pending());
        let mut output = Vec::new();
        let exchange = exchange_until_input_closes(received_input, &mut output, incoming, outgoing);
        let peer = async {
            input.send(Ok(b"took it".to_vec())).await.unwrap();
            let forwarded = received_sent.recv().await.unwrap();
            drop(input);
            forwarded
        };
        let (end, forwarded) = tokio::join!(exchange, peer);
        assert!(matches!(end.unwrap(), ForwardEnd::ReaderLeft));
        assert_eq!(forwarded, Bytes::from_static(b"took it"));
        assert_eq!(output, b"\0\0\0\x04list");
    }

    #[tokio::test]
    async fn a_stream_the_server_ends_tells_whether_it_answered() {
        for (frames, answered) in [(vec![], false), (vec![Ok(Bytes::new())], true)] {
            let (_input, received_input) = mpsc::channel(1);
            let end = exchange_until_input_closes(
                received_input,
                tokio::io::sink(),
                stream::iter(frames),
                sink::drain().sink_map_err(|never| match never {}),
            )
            .await
            .unwrap();
            assert!(matches!(
                end,
                ForwardEnd::StreamEnded { answered: told, failure: None } if told == answered
            ));
        }
    }
}
