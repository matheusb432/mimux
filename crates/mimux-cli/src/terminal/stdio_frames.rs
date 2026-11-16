//! Length-prefixed frames on standard input and output, which another host's Mimux exchanges
//! with this machine's through `ssh`: a big-endian `u32` length, then that many bytes.

use std::io::Read as _;

use tokio::{
    io::{AsyncWrite, AsyncWriteExt as _},
    sync::mpsc,
};

use crate::error::Error;

/// Bounds the frames read ahead of the server stream.
const INPUT_FRAMES_QUEUE_MAX: usize = 4;

/// Reads standard input's frames on a detached thread, since Tokio's standard input reads block
/// runtime shutdown until they return. The channel closes at the end of input, after reporting a
/// frame past `bytes_max`, which names it `frame_description`.
pub(super) fn input_frames(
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

/// Writes one frame and flushes it, so the reader sees it at once.
pub(super) async fn write_frame(
    output: &mut (impl AsyncWrite + Unpin),
    frame: &[u8],
) -> std::io::Result<()> {
    let length = u32::try_from(frame.len()).map_err(std::io::Error::other)?;
    output.write_all(&length.to_be_bytes()).await?;
    output.write_all(frame).await?;
    output.flush().await
}
