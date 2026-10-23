//! The program source: a local program on a pseudo-terminal in place of a server stream, for
//! development windows that run without a server.
//!
//! The program leads its own session on the terminal. Its output reaches the engine thread and
//! the engine's replies reach the program as the stream task forwards them; closing the tab
//! terminal hangs the session up and kills what outlives a grace period.

use std::{
    ffi::OsString,
    fmt, io,
    os::fd::{BorrowedFd, OwnedFd},
    process::Stdio,
    time::Duration,
};

use bytes::Bytes;
use mimux_wire::terminal::{TERMINAL_DATA_BYTES_MAX, TerminalData, TerminalDimensions};
use rustix::{
    io::Errno,
    process::{Pid, Signal},
    pty::OpenptFlags,
    termios::Winsize,
};
use tokio::{io::unix::AsyncFd, process::Child};

use super::{
    AttachmentState, reattachment::Finish, stream::StreamChannels, terminal_thread::EngineInput,
};

/// Bounds one write of input or a terminal reply; a program that stops reading its terminal loses
/// the bytes instead of stalling its output.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a hung-up session has to exit before it is killed.
const HANGUP_GRACE: Duration = Duration::from_secs(1);
/// The engine emulates xterm's sequences.
const TERM: &str = "xterm-256color";

/// A program and its arguments.
#[derive(Clone, Debug)]
pub struct ProgramCommand {
    program: OsString,
    arguments: Vec<OsString>,
}

impl ProgramCommand {
    #[must_use]
    pub fn new(program: OsString, arguments: Vec<OsString>) -> Self {
        Self { program, arguments }
    }
}

impl fmt::Display for ProgramCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.program.to_string_lossy())
    }
}

/// A started program: the leader of its session, and the terminal side the window keeps.
pub(super) struct Program {
    child: Child,
    /// The session's process group, whose id is the leader's.
    group: Pid,
    terminal: Terminal,
}

impl Program {
    /// Opens a terminal of `dimensions` and starts `command` as its session leader. Call it inside
    /// the Tokio runtime that will run [`run`].
    pub(super) fn spawn(
        command: &ProgramCommand,
        dimensions: TerminalDimensions,
    ) -> io::Result<Self> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let controller = rustix::pty::openpt(flags)?;
        rustix::pty::grantpt(&controller)?;
        rustix::pty::unlockpt(&controller)?;
        let peer = rustix::pty::ioctl_tiocgptpeer(&controller, flags)?;
        rustix::termios::tcsetwinsize(&controller, winsize(dimensions))?;
        rustix::io::ioctl_fionbio(&controller, true)?;
        let mut process = tokio::process::Command::new(&command.program);
        process
            .args(&command.arguments)
            .env("TERM", TERM)
            .stdin(Stdio::from(peer.try_clone()?))
            .stdout(Stdio::from(peer.try_clone()?))
            .stderr(Stdio::from(peer))
            .kill_on_drop(true);
        // SAFETY: the hook runs in the forked child before `exec` and makes only the `setsid` and
        // `ioctl` system calls, which are async-signal-safe; descriptor 0 is the terminal's peer.
        unsafe {
            process.pre_exec(|| {
                rustix::process::setsid()?;
                rustix::process::ioctl_tiocsctty(BorrowedFd::borrow_raw(0))?;
                Ok(())
            });
        }
        let child = process.spawn()?;
        // Closing the window's copies of the peer lets the terminal hang up once the session does.
        drop(process);
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::other("the program exited before it could be tracked"))?;
        Ok(Self {
            child,
            group,
            terminal: Terminal(AsyncFd::new(controller)?),
        })
    }
}

/// Pumps bytes between the program and the engine thread until the program exits, the owner
/// closes the tab terminal, or the terminal thread stops.
pub(super) async fn run(program: Program, channels: &mut StreamChannels) -> Finish {
    let Program {
        mut child,
        group,
        terminal,
    } = program;
    channels.attachment.send_replace(AttachmentState::Attached);
    let mut buffer = vec![0; TERMINAL_DATA_BYTES_MAX].into_boxed_slice();
    let mut pending: Option<EngineInput> = None;
    let mut dimensions_open = true;
    loop {
        let input = tokio::select! {
            biased;
            () = channels.close.cancelled() => {
                hang_up(group, &mut child).await;
                return Finish::Closed;
            }
            () = channels.output.closed() => {
                hang_up(group, &mut child).await;
                return Finish::TerminalStopped;
            }
            status = child.wait() => {
                match status {
                    Ok(status) => tracing::info!(%status, "the program exited"),
                    Err(error) => tracing::warn!(%error, "waiting for the program failed"),
                }
                return Finish::SessionEnded;
            }
            permit = channels.output.reserve(), if pending.is_some() => {
                let (Ok(permit), Some(input)) = (permit, pending.take()) else {
                    hang_up(group, &mut child).await;
                    return Finish::TerminalStopped;
                };
                permit.send(input);
                continue;
            }
            read = terminal.read(&mut buffer), if pending.is_none() => {
                match read {
                    Ok(Some(data)) => pending = Some(EngineInput::Output(data)),
                    Ok(None) => {
                        hang_up(group, &mut child).await;
                        return Finish::SessionEnded;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "reading the program's terminal failed");
                        hang_up(group, &mut child).await;
                        return Finish::SessionEnded;
                    }
                }
                continue;
            }
            Some(data) = channels.input.recv() => data,
            Some(data) = channels.replies.recv() => data,
            changed = channels.dimensions.changed(), if dimensions_open => {
                if changed.is_err() {
                    dimensions_open = false;
                } else if let Err(error) = terminal.resize(*channels.dimensions.borrow_and_update()) {
                    tracing::warn!(%error, "resizing the program's terminal failed");
                }
                continue;
            }
        };
        match tokio::time::timeout(WRITE_TIMEOUT, terminal.write_all(input.as_bytes())).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "writing to the program's terminal failed"),
            Err(_) => tracing::warn!("dropped input the program did not read in time"),
        }
    }
}

/// Hangs up the program's session and kills it unless its leader exits within [`HANGUP_GRACE`].
/// The leader stays unreaped until the group is signalled, so its id names no other group.
async fn hang_up(group: Pid, child: &mut Child) {
    signal_group(group, Signal::HUP);
    if tokio::time::timeout(HANGUP_GRACE, child.wait())
        .await
        .is_err()
    {
        signal_group(group, Signal::KILL);
        if let Err(error) = child.wait().await {
            tracing::warn!(%error, "waiting for the killed program failed");
        }
    }
}

fn signal_group(group: Pid, signal: Signal) {
    match rustix::process::kill_process_group(group, signal) {
        Ok(()) | Err(Errno::SRCH) => {}
        Err(error) => tracing::warn!(%error, ?signal, "signalling the program's session failed"),
    }
}

fn winsize(dimensions: TerminalDimensions) -> Winsize {
    Winsize {
        ws_row: dimensions.rows(),
        ws_col: dimensions.columns(),
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// The window's side of the program's pseudo-terminal, in non-blocking mode.
struct Terminal(AsyncFd<OwnedFd>);

impl Terminal {
    /// Reads the program's next output through `buffer`, which holds at most
    /// [`TERMINAL_DATA_BYTES_MAX`] bytes; `None` once no process holds the terminal open.
    async fn read(&self, buffer: &mut [u8]) -> io::Result<Option<TerminalData>> {
        loop {
            let mut ready = self.0.readable().await?;
            let read = ready.try_io(|terminal| {
                rustix::io::read(terminal.get_ref(), &mut *buffer).map_err(io::Error::from)
            });
            match read {
                Ok(Ok(0)) => return Ok(None),
                Ok(Ok(count)) => {
                    let data = Bytes::copy_from_slice(&buffer[..count]);
                    return TerminalData::try_new(data)
                        .map(Some)
                        .map_err(io::Error::other);
                }
                // Linux reports a terminal whose every peer closed as an I/O error.
                Ok(Err(error)) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                    return Ok(None);
                }
                Ok(Err(error)) => return Err(error),
                Err(_would_block) => {}
            }
        }
    }

    async fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let mut ready = self.0.writable().await?;
            match ready.try_io(|terminal| {
                rustix::io::write(terminal.get_ref(), bytes).map_err(io::Error::from)
            }) {
                Ok(Ok(written)) => bytes = &bytes[written..],
                Ok(Err(error)) => return Err(error),
                Err(_would_block) => {}
            }
        }
        Ok(())
    }

    /// Resizes the terminal, which signals the program's foreground process group.
    fn resize(&self, dimensions: TerminalDimensions) -> io::Result<()> {
        Ok(rustix::termios::tcsetwinsize(
            self.0.get_ref(),
            winsize(dimensions),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        num::{NonZeroU16, NonZeroU32},
        path::Path,
        time::Instant,
    };

    use mimux_models::ghostty::config::GhosttyConfig;
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, FocusChange, GridSize, Key, KeyInput, Padding, SurfaceLayout,
    };

    use super::*;
    use crate::{
        tab_terminal::{ProgramTerminalOptions, TabTerminal, TabTerminalEnd, UserInput},
        terminal_cells::terminal_defaults,
    };

    const END_TIMEOUT: Duration = Duration::from_secs(10);

    struct Started {
        runtime: tokio::runtime::Runtime,
        terminal: TabTerminal,
        directory: tempfile::TempDir,
    }

    /// Runs `script` in `sh` on an 80x24 terminal, with the script's `$1` naming a scratch
    /// directory.
    fn start(script: &str) -> Started {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let command = ProgramCommand::new(
            "/bin/sh".into(),
            vec![
                "-c".into(),
                script.into(),
                "sh".into(),
                directory.path().into(),
            ],
        );
        let layout = SurfaceLayout {
            grid: GridSize::new(NonZeroU16::new(80).unwrap(), NonZeroU16::new(24).unwrap()),
            cell: CellPixelSize::new(NonZeroU32::new(10).unwrap(), NonZeroU32::new(20).unwrap()),
            padding: Padding::default(),
        };
        let options = ProgramTerminalOptions {
            engine: EngineOptions {
                layout,
                scrollback_bytes_max: 0,
            },
            defaults: terminal_defaults(&GhosttyConfig::default()),
        };
        let (terminal, _events) =
            TabTerminal::start_program(runtime.handle(), &command, options).unwrap();
        Started {
            runtime,
            terminal,
            directory,
        }
    }

    impl Started {
        fn finish(&self) -> TabTerminalEnd {
            self.runtime
                .block_on(async {
                    tokio::time::timeout(END_TIMEOUT, self.terminal.finished()).await
                })
                .unwrap()
        }

        /// Waits for the script to write `name` and returns its text.
        fn wait_for_file(&self, name: &str) -> String {
            let path = self.directory.path().join(name);
            let deadline = Instant::now() + END_TIMEOUT;
            while !path.exists() {
                assert!(Instant::now() < deadline, "the script never wrote {name}");
                std::thread::sleep(Duration::from_millis(10));
            }
            // Scripts write a partial file and rename it, so a present file is complete.
            fs::read_to_string(path).unwrap()
        }
    }

    fn process_exists(pid: &str) -> bool {
        Path::new("/proc").join(pid.trim()).exists()
    }

    #[test]
    fn the_program_sees_the_grid_and_the_engine_answers_its_queries() {
        let started = start(
            "stty size >\"$1/size.partial\" && mv \"$1/size.partial\" \"$1/size\"\n\
             stty raw -echo\n\
             printf '\\033[6n'\n\
             head -c 6 >\"$1/reply.partial\" && mv \"$1/reply.partial\" \"$1/reply\"\n",
        );
        assert_eq!(started.wait_for_file("size"), "24 80\n");
        assert_eq!(started.wait_for_file("reply"), "\x1b[1;1R");
        assert!(matches!(started.finish(), TabTerminalEnd::SessionEnded));
    }

    #[test]
    fn user_input_reaches_the_program_encoded_for_its_modes() {
        let expected = b"a\x1b[200~one\ntwo\x1b[201~\x1b[I!";
        let started = start(&format!(
            "stty raw -echo\n\
             printf '\\033[?2004h\\033[?1004hready'\n\
             head -c {} >\"$1/input.partial\" && mv \"$1/input.partial\" \"$1/input\"\n",
            expected.len()
        ));
        let deadline = Instant::now() + END_TIMEOUT;
        let shows_ready = || {
            started
                .terminal
                .frame()
                .with_frame(|frame| frame.rows().iter().any(|row| row.text().contains("ready")))
        };
        while !shows_ready() {
            assert!(
                Instant::now() < deadline,
                "the program never drew its prompt"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        let input = started.terminal.input();
        let key = KeyInput {
            text: Some("a".to_owned()),
            unshifted: Some('a'),
            ..KeyInput::press(Key::A)
        };
        input.send(UserInput::Key(key)).unwrap();
        input
            .send(UserInput::Paste {
                text: "one\ntwo".to_owned(),
                confirmed: false,
            })
            .unwrap();
        input.send(UserInput::Focus(FocusChange::Gained)).unwrap();
        started
            .terminal
            .send_input(TerminalData::try_new(Bytes::from_static(b"!")).unwrap())
            .unwrap();

        assert_eq!(started.wait_for_file("input").as_bytes(), expected);
        assert!(matches!(started.finish(), TabTerminalEnd::SessionEnded));
    }

    #[test]
    fn closing_hangs_up_the_session_and_reaps_it() {
        let started = start(
            "echo $$ >\"$1/pid.partial\" && mv \"$1/pid.partial\" \"$1/pid\"\nexec sleep 600\n",
        );
        let pid = started.wait_for_file("pid");
        let closed_at = Instant::now();
        started.terminal.close();
        assert!(matches!(started.finish(), TabTerminalEnd::Closed));
        assert!(closed_at.elapsed() < HANGUP_GRACE);
        assert!(!process_exists(&pid));
    }

    #[test]
    fn closing_kills_a_session_that_ignores_the_hangup() {
        let started = start(
            "trap '' HUP\n\
             echo $$ >\"$1/pid.partial\" && mv \"$1/pid.partial\" \"$1/pid\"\n\
             while :; do sleep 1; done\n",
        );
        let pid = started.wait_for_file("pid");
        started.terminal.close();
        assert!(matches!(started.finish(), TabTerminalEnd::Closed));
        assert!(!process_exists(&pid));
        let group = Pid::from_raw(pid.trim().parse().unwrap()).unwrap();
        let deadline = Instant::now() + END_TIMEOUT;
        while rustix::process::test_kill_process_group(group).is_ok() {
            assert!(
                Instant::now() < deadline,
                "the session's processes outlived it"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
