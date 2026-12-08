//! The passcode prompt hides typing on a terminal and shows it again however the command ends.

use std::{
    fs::File,
    process::{Child, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use nix::{
    pty::openpty,
    sys::{
        signal::{Signal, kill},
        termios::{LocalFlags, tcgetattr},
    },
    unistd::Pid,
};

use crate::support::{CliFixture, TestResult};

const DEADLINE: Duration = Duration::from_secs(5);
/// A well-formed device ID; the command reads the passcode before it looks for the device.
const DEVICE_ID: &str = "0123456789abcdef0123456789abcdef";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn echoes(terminal: &File) -> TestResult<bool> {
    Ok(tcgetattr(terminal)?.local_flags.contains(LocalFlags::ECHO))
}

/// Waits a bounded time for `condition`, returning whether it held.
fn eventually(mut condition: impl FnMut() -> TestResult<bool>) -> TestResult<bool> {
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        if condition()? {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(false)
}

fn exit_status(process: &mut Process) -> TestResult<Option<ExitStatus>> {
    let mut status = None;
    eventually(|| {
        status = process.0.try_wait()?;
        Ok(status.is_some())
    })?;
    Ok(status)
}

#[test]
fn ctrl_c_at_the_passcode_prompt_shows_typing_again() -> TestResult {
    let fixture = CliFixture::new()?;
    let pty = openpty(None, None)?;
    let terminal = File::from(pty.slave);
    let _controller = File::from(pty.master);
    let mut prompt = Process(
        fixture
            .command()?
            .args(["devices", "passcode", "set", DEVICE_ID])
            .stdin(terminal.try_clone()?)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    assert!(
        eventually(|| Ok(!echoes(&terminal)?))?,
        "the prompt did not hide typing"
    );

    kill(Pid::from_raw(i32::try_from(prompt.0.id())?), Signal::SIGINT)?;

    let status = exit_status(&mut prompt)?;
    assert_eq!(
        status.and_then(|status| status.code()),
        Some(130),
        "{status:?}"
    );
    assert!(echoes(&terminal)?, "typing stayed hidden");
    Ok(())
}
