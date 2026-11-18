use std::{
    io::{self, BufRead as _, BufReader, Read as _},
    process::{ChildStderr, ChildStdout},
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
};

use serde_json::Value;

const RESPONSE_LINE_BYTES_MAX: usize = 1024 * 1024;
const RESPONSE_QUEUE_CAPACITY: usize = 4;
const RESPONSE_READER_THREAD_NAME: &str = "pwf-codex-app-server-reader";
const STDERR_TAIL_BYTES_MAX: usize = 2048;
const STDERR_READER_THREAD_NAME: &str = "pwf-codex-app-server-stderr";

pub(super) enum ReaderFailure {
    Transport(String),
    Malformed(String),
    ResponseLineBytesLimitExceeded { bytes_max: usize },
    Closed,
}

pub(super) fn start_response_reader(
    stdout: ChildStdout,
) -> io::Result<Receiver<Result<Value, ReaderFailure>>> {
    let (response_sender, responses) = mpsc::sync_channel(RESPONSE_QUEUE_CAPACITY);
    thread::Builder::new()
        .name(RESPONSE_READER_THREAD_NAME.to_string())
        .spawn(move || read_responses(stdout, &response_sender))?;
    Ok(responses)
}

/// Keeps reading so that a talkative app-server never blocks on a full pipe, retains only the end,
/// and delivers it when the process closes stderr.
pub(super) fn start_stderr_tail(mut stderr: ChildStderr) -> io::Result<Receiver<Vec<u8>>> {
    let (tail_sender, tail_receiver) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name(STDERR_READER_THREAD_NAME.to_string())
        .spawn(move || {
            let mut tail = Vec::new();
            let mut buffer = [0; 1024];
            while let Ok(bytes_read @ 1..) = stderr.read(&mut buffer) {
                tail.extend_from_slice(&buffer[..bytes_read]);
                tail.drain(..tail.len().saturating_sub(STDERR_TAIL_BYTES_MAX));
            }
            let _ = tail_sender.send(tail);
        })?;
    Ok(tail_receiver)
}

fn read_responses(stdout: ChildStdout, response_sender: &SyncSender<Result<Value, ReaderFailure>>) {
    let mut stdout = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        let response = match read_response_line(&mut stdout, &mut line) {
            Ok(true) => serde_json::from_slice(&line)
                .map_err(|error| ReaderFailure::Malformed(error.to_string())),
            Ok(false) => Err(ReaderFailure::Closed),
            Err(error) => Err(error),
        };
        let reader_failed = response.is_err();
        if response_sender.send(response).is_err() || reader_failed {
            return;
        }
    }
}

/// Fills `line` with the next response line; returns `false` at end of stream with no bytes.
fn read_response_line(
    stdout: &mut BufReader<ChildStdout>,
    line: &mut Vec<u8>,
) -> Result<bool, ReaderFailure> {
    line.clear();
    loop {
        let available = stdout
            .fill_buf()
            .map_err(|error| ReaderFailure::Transport(error.to_string()))?;
        if available.is_empty() {
            return Ok(!line.is_empty());
        }
        let newline_index = available.iter().position(|byte| *byte == b'\n');
        let bytes_consumed =
            newline_index.map_or(available.len(), |newline_index| newline_index + 1);
        let content_length = newline_index.unwrap_or(bytes_consumed);
        let bytes_remaining = RESPONSE_LINE_BYTES_MAX + 1 - line.len();
        let bytes_copied = content_length.min(bytes_remaining);
        line.extend_from_slice(&available[..bytes_copied]);
        let newline_found = newline_index.is_some();
        stdout.consume(bytes_consumed);

        if line.len() > RESPONSE_LINE_BYTES_MAX {
            return Err(ReaderFailure::ResponseLineBytesLimitExceeded {
                bytes_max: RESPONSE_LINE_BYTES_MAX,
            });
        }
        if newline_found {
            return Ok(true);
        }
    }
}
