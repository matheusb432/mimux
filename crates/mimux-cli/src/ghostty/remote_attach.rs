//! A desktop tab's attachment to a session on another host, which outlasts lost connections.

use std::{
    io::{self, Write as _},
    os::fd::AsFd as _,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use clap::Args;
use mimux_infra::ssh::{SSH_FAILURE_EXIT_CODE, Ssh};
use mimux_models::{RemoteHost, SessionName};
use nix::{
    poll::{PollFd, PollFlags, PollTimeout, poll},
    sys::termios::{self, FlushArg, SetArg, Termios},
};

const RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const RETRY_DELAY_MAX: Duration = Duration::from_secs(15);
/// An attachment that lasted this long was connected, so its loss retries promptly again.
const CONNECTED_DURATION_MIN: Duration = Duration::from_secs(10);
/// Leaves the alternate screen and the input modes a remote tmux client enables, which a lost
/// connection cannot reset, before writing on the ordinary screen. Leaving restores the saved
/// cursor, so saving it first keeps the cursor in place when no client entered that screen.
const TERMINAL_MODES_RESET: &str = "\x1b7\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\
                                    \x1b[?1006l\x1b[?1004l\x1b[?2004l\x1b[>4;0m\x1b[<u\x1b[0m\
                                    \x1b[?25h\r\n";

#[derive(Debug, Args)]
pub(super) struct RemoteAttachArgs {
    /// SSH host alias that runs the session.
    #[arg(value_parser = parse_host)]
    host: RemoteHost,
    /// Tmux session on that host.
    #[arg(value_parser = parse_session)]
    session: SessionName,
}

fn parse_host(value: &str) -> Result<RemoteHost, String> {
    RemoteHost::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_session(value: &str) -> Result<SessionName, String> {
    SessionName::try_new(value.to_owned())
        .map_err(|_| "a session name holds only ASCII letters, digits, `_`, and `-`".to_owned())
}

/// Attaches with `ssh -t`, retrying until tmux exits successfully, such as when the user
/// detaches or the session ends. Closing the tab or Ctrl+C while waiting ends the attempts.
pub(super) async fn run(arguments: RemoteAttachArgs) -> anyhow::Result<()> {
    tokio::task::spawn_blocking(move || attach(&arguments.host, &arguments.session))
        .await
        .context("remote attachment stopped unexpectedly")?
}

fn attach(host: &RemoteHost, session: &SessionName) -> anyhow::Result<()> {
    let stdin = io::stdin();
    let modes = termios::tcgetattr(stdin.as_fd()).ok();
    let mut input = RetryInput::Terminal;
    let mut delay = RETRY_DELAY_MIN;
    loop {
        // Keys pressed while waiting must not reach the remote session.
        let _ = termios::tcflush(stdin.as_fd(), FlushArg::TCIFLUSH);
        let started = Instant::now();
        let status = Ssh::default()
            .attach_tmux_session(host, session)
            .status()
            .context("starting ssh")?;
        restore_modes(modes.as_ref());
        if status.success() {
            return Ok(());
        }
        if started.elapsed() >= CONNECTED_DURATION_MIN {
            delay = RETRY_DELAY_MIN;
        }
        let cause = if status.code() == Some(SSH_FAILURE_EXIT_CODE) {
            format!("Disconnected from {host}.")
        } else {
            format!("tmux on {host} could not attach {session} ({status}).")
        };
        let mut stdout = io::stdout().lock();
        write!(
            stdout,
            "{TERMINAL_MODES_RESET}\x1b[33m◌ {cause}\x1b[0m Reattaching in {}s; press Enter to \
             retry now or Ctrl+C to close this tab.\r\n",
            delay.as_secs()
        )?;
        stdout.flush()?;
        drop(stdout);
        input = input.wait(delay);
        delay = (delay * 2).min(RETRY_DELAY_MAX);
    }
}

fn restore_modes(modes: Option<&Termios>) {
    if let Some(modes) = modes {
        let _ = termios::tcsetattr(io::stdin().as_fd(), SetArg::TCSANOW, modes);
    }
}

/// Whether Enter on standard input can still cut a retry delay short.
#[derive(Clone, Copy)]
enum RetryInput {
    Terminal,
    Closed,
}

impl RetryInput {
    /// Waits out `delay` unless a line arrives first.
    fn wait(self, delay: Duration) -> Self {
        if matches!(self, Self::Closed) {
            std::thread::sleep(delay);
            return self;
        }
        let stdin = io::stdin();
        let mut descriptors = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
        let timeout = PollTimeout::try_from(delay).unwrap_or(PollTimeout::MAX);
        match poll(&mut descriptors, timeout) {
            Ok(0) | Err(nix::errno::Errno::EINTR) => self,
            Ok(_) => {
                let mut line = [0_u8; 256];
                match nix::unistd::read(stdin.as_fd(), &mut line) {
                    Ok(read) if read > 0 => self,
                    // An input that ended would otherwise wake every poll immediately.
                    Ok(_) | Err(_) => {
                        std::thread::sleep(delay);
                        Self::Closed
                    }
                }
            }
            Err(_) => {
                std::thread::sleep(delay);
                Self::Closed
            }
        }
    }
}
