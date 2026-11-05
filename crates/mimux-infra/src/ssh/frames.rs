//! Length-prefixed frames that another host's Mimux streams through `ssh`, and why such a stream
//! ended.

use std::{process::ExitStatus, time::Duration};

use anyhow::Context as _;
use tokio::{
    io::{AsyncRead, AsyncReadExt as _},
    process::{Child, ChildStderr},
};

use super::shown_stderr;

const STDERR_BYTES_READ_MAX: u64 = 4096;
/// Bounds how long an ended stream waits for `ssh` to exit and explain why.
const EXIT_WAIT_MAX: Duration = Duration::from_secs(2);

/// Reads one frame of a `stream` stream, or `None` at the end of the output between frames.
pub(super) async fn read_frame(
    output: &mut (impl AsyncRead + Unpin),
    bytes_max: usize,
    stream: &str,
) -> anyhow::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match output.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let length = usize::try_from(u32::from_be_bytes(length))?;
    anyhow::ensure!(
        length <= bytes_max,
        "an {stream} frame of {length} bytes exceeds {bytes_max}"
    );
    let mut frame = vec![0; length];
    output
        .read_exact(&mut frame)
        .await
        .with_context(|| format!("the {stream} stream ended within a frame"))?;
    Ok(Some(frame))
}

/// How a stream's `ssh` ended: its status, or `None` when it did not exit in time and was
/// killed, and what it wrote to its error output.
pub(super) struct EndedStream {
    pub(super) status: Option<std::io::Result<ExitStatus>>,
    pub(super) stderr: String,
}

pub(super) async fn ended_stream(child: &mut Child, errors: Option<ChildStderr>) -> EndedStream {
    let status = tokio::time::timeout(EXIT_WAIT_MAX, child.wait()).await.ok();
    let mut stderr = Vec::new();
    if let Some(errors) = errors {
        let _ = tokio::time::timeout(
            EXIT_WAIT_MAX,
            errors.take(STDERR_BYTES_READ_MAX).read_to_end(&mut stderr),
        )
        .await;
    }
    if status.is_none() {
        let _ = child.start_kill();
    }
    EndedStream {
        status,
        stderr: shown_stderr(&stderr),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_are_length_prefixed_and_bounded() {
        let read =
            |mut input: &'static [u8]| async move { read_frame(&mut input, 4, "test").await };
        let mut input: &[u8] = &[0, 0, 0, 2, 7, 8, 0, 0, 0, 0];
        assert_eq!(
            read_frame(&mut input, 4, "test").await.unwrap(),
            Some(vec![7, 8])
        );
        assert_eq!(
            read_frame(&mut input, 4, "test").await.unwrap(),
            Some(vec![])
        );
        assert_eq!(read_frame(&mut input, 4, "test").await.unwrap(), None);
        assert!(read(&[0, 0, 0, 3, 1]).await.is_err());
        assert!(read(&[0, 0, 0, 5, 1, 2, 3, 4, 5]).await.is_err());
    }
}
