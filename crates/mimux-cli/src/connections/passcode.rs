//! Reads a device passcode from standard input, without echoing it on a terminal.

use std::io::{BufRead as _, IsTerminal as _, Read as _};

use mimux_models::connections::device_lock::DevicePasscode;

use crate::error::Error;

/// Far beyond the longest passcode and its line ending, so a mistaken pipe is not read whole.
const PASSCODE_INPUT_BYTES_MAX: u64 = 64;

/// The exit code of a command Ctrl-C ended, as shells report it.
#[cfg(target_os = "linux")]
const INTERRUPTED_EXIT_CODE: i32 = 130;

pub(crate) async fn read() -> Result<DevicePasscode, Error> {
    let stdin = std::io::stdin();
    let input = if stdin.is_terminal() {
        read_hidden_line().await?
    } else {
        let mut input = String::new();
        stdin
            .lock()
            .take(PASSCODE_INPUT_BYTES_MAX)
            .read_to_string(&mut input)
            .map_err(|_| invalid())?;
        input
    };
    passcode_from_input(input)
}

/// The passcode in `input`, a line with or without its ending.
fn passcode_from_input(mut input: String) -> Result<DevicePasscode, Error> {
    if input.ends_with('\n') {
        input.pop();
        if input.ends_with('\r') {
            input.pop();
        }
    }
    DevicePasscode::parse(input).map_err(|_| invalid())
}

fn invalid() -> Error {
    Error::InvalidInvocation(format!(
        "Give a passcode of {} to {} digits on standard input.",
        DevicePasscode::DIGITS_MIN,
        DevicePasscode::DIGITS_MAX
    ))
}

/// Reads a line typed without echo, and shows typing again before returning or exiting, also
/// when Ctrl-C ends the command at the prompt.
#[cfg(target_os = "linux")]
async fn read_hidden_line() -> Result<String, Error> {
    use nix::sys::termios::{self, LocalFlags, SetArg};
    use tokio::signal::unix::{SignalKind, signal};

    let terminal_failed =
        |error: nix::Error| Error::Unexpected(format!("hiding the typed passcode failed: {error}"));
    // Handling Ctrl-C replaces its default, which ends the process before the guard below runs.
    let mut interrupt = signal(SignalKind::interrupt())
        .map_err(|error| Error::Unexpected(format!("watching for Ctrl-C failed: {error}")))?;
    let stdin = std::io::stdin();
    let shown = termios::tcgetattr(&stdin).map_err(terminal_failed)?;
    let mut hidden = shown.clone();
    hidden.local_flags.remove(LocalFlags::ECHO);
    hidden.local_flags.insert(LocalFlags::ECHONL);
    eprint!("Passcode: ");
    termios::tcsetattr(&stdin, SetArg::TCSAFLUSH, &hidden).map_err(terminal_failed)?;
    let restore = std::mem::DropGuard::new(shown, |shown| {
        let _ = termios::tcsetattr(std::io::stdin(), SetArg::TCSANOW, &shown);
    });
    let read = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .take(PASSCODE_INPUT_BYTES_MAX)
            .read_line(&mut line)
            .map(|_| line)
    });
    let read = tokio::select! {
        read = read => Some(read),
        _ = interrupt.recv() => None,
    };
    drop(restore);
    let Some(read) = read else {
        eprintln!();
        std::process::exit(INTERRUPTED_EXIT_CODE);
    };
    // Ctrl-C keeps ending the command after the prompt, as it would without the handler.
    tokio::spawn(async move {
        interrupt.recv().await;
        std::process::exit(INTERRUPTED_EXIT_CODE);
    });
    read.map_err(|_| Error::Unexpected("reading the passcode stopped".to_owned()))?
        .map_err(|_| invalid())
}

#[cfg(not(target_os = "linux"))]
async fn read_hidden_line() -> Result<String, Error> {
    Err(Error::InvalidInvocation(
        "Pipe the passcode in on standard input.".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_passcode_is_its_line_without_the_line_ending() {
        for input in ["1234", "1234\n", "1234\r\n"] {
            assert_eq!(
                passcode_from_input(input.to_owned())
                    .map(|passcode| passcode.expose().to_owned())
                    .ok(),
                Some("1234".to_owned()),
                "{input:?}"
            );
        }
        for input in [
            "",
            "\n",
            "123\n",
            "1234\n\n",
            " 1234",
            "12a4",
            "1234567890123",
        ] {
            assert!(
                matches!(
                    passcode_from_input(input.to_owned()),
                    Err(Error::InvalidInvocation(_))
                ),
                "{input:?}"
            );
        }
    }
}
