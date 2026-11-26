//! Length-prefixed frames on standard input and output, which another host's Mimux exchanges
//! with this machine's through `ssh`: a big-endian `u32` length, then that many bytes.

use std::io::{self, Read as _};

use futures_util::{Stream, StreamExt as _};
use prost::bytes::Bytes;
use tokio::{
    io::{AsyncWrite, AsyncWriteExt as _},
    sync::{mpsc, oneshot},
};

use crate::error::Error;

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
