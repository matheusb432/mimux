use std::{
    io::{self, Read as _},
    process::ChildStdout,
    sync::mpsc::{self, Receiver},
    thread,
};

pub(super) const OUTPUT_BYTES_MAX: usize = 1024 * 1024;

const READ_BUFFER_BYTES: usize = 16 * 1024;

pub(super) enum OutputRead {
    Bytes(Vec<u8>),
    TooLarge,
    Failed(io::Error),
}

pub(super) fn start(stdout: ChildStdout) -> io::Result<Receiver<OutputRead>> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let reader = thread::Builder::new()
        .name("loom-output".into())
        .spawn(move || {
            let _ = sender.send(read(stdout));
        })?;
    drop(reader);

    Ok(receiver)
}

fn read(mut stdout: ChildStdout) -> OutputRead {
    let mut bytes = Vec::with_capacity(READ_BUFFER_BYTES);
    let mut buffer = [0; READ_BUFFER_BYTES];

    loop {
        let count = match stdout.read(&mut buffer) {
            Ok(count) => count,
            Err(error) => return OutputRead::Failed(error),
        };
        if count == 0 {
            return OutputRead::Bytes(bytes);
        }
        let Some(bytes_remaining) = OUTPUT_BYTES_MAX.checked_sub(bytes.len()) else {
            return OutputRead::TooLarge;
        };
        if count > bytes_remaining {
            return OutputRead::TooLarge;
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}
