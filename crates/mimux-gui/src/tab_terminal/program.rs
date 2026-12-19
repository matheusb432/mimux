//! The program source: a local program on a pseudo-terminal in place of a server stream, for
//! development windows that run without a server and for the Settings tab's picker.
//!
//! The program leads its own session on the terminal. Its output reaches the engine thread and
//! the engine's replies reach the program as the stream task forwards them; closing the tab
//! terminal hangs the session up and kills what outlives a grace period. Once the program exits,
//! its last output still reaches the engine before the tab terminal ends with its exit status. A
//! leader that closes its terminal gets a grace period to exit before its session is hung up.

use std::{
    ffi::OsString,
    fmt, io,
    os::fd::{BorrowedFd, OwnedFd},
    path::PathBuf,
    process::{ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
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
use tokio::{io::unix::AsyncFd, process::Child, time::Instant};

use super::{
    AttachmentState, OutputSequence, reattachment::Finish, stream::StreamChannels,
    terminal_thread::EngineInput,
};

/// Bounds one write of input or a terminal reply; a program that stops reading its terminal loses
/// the bytes instead of stalling its output.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a hung-up session has to exit before it is killed.
const HANGUP_GRACE: Duration = Duration::from_secs(1);
/// How long a leader that closed its terminal has to exit before its session is hung up; programs
/// such as coreutils close their standard streams on the way out.
const CLOSED_TERMINAL_EXIT_GRACE: Duration = Duration::from_secs(1);
/// Bounds how long an exited program's terminal drains, since processes it left behind may hold
/// the terminal open.
const EXIT_DRAIN_DURATION_MAX: Duration = Duration::from_millis(500);
/// The engine emulates xterm's sequences.
const TERM: &str = "xterm-256color";

/// A program, its arguments, the variables it adds to or leaves out of the window's environment,
/// and the directory it starts in, the window's own unless set.
#[derive(Clone, Debug)]
pub struct ProgramCommand {
    program: OsString,
    arguments: Vec<OsString>,
    environment: Vec<(OsString, OsString)>,
    withheld: Vec<OsString>,
    directory: Option<PathBuf>,
}

impl ProgramCommand {
    #[must_use]
    pub fn new(program: OsString, arguments: Vec<OsString>) -> Self {
        Self {
            program,
            arguments,
            environment: Vec::new(),
            withheld: Vec::new(),
            directory: None,
        }
    }

    /// Sets `name` to `value` in the program's environment.
    #[must_use]
    pub fn with_variable(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.environment.push((name.into(), value.into()));
        self
    }

    /// Leaves `name` out of the environment the program inherits from the window.
    #[must_use]
    pub fn without_variable(mut self, name: impl Into<OsString>) -> Self {
        self.withheld.push(name.into());
        self
    }

    /// Starts the program in `directory`.
    #[must_use]
    pub fn in_directory(mut self, directory: PathBuf) -> Self {
        self.directory = Some(directory);
        self
    }

    fn process(&self) -> tokio::process::Command {
        let mut process = tokio::process::Command::new(&self.program);
        crate::gdk_environment::restore_child_environment(process.as_std_mut());
        for variable in &self.withheld {
            process.env_remove(variable);
        }
        if let Some(directory) = &self.directory {
            process.current_dir(directory);
        }
        process
            .args(&self.arguments)
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .env("TERM", TERM);
        process
    }
}

impl fmt::Display for ProgramCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.program.to_string_lossy())
    }
}

/// Hears a program's terminal, on the Tokio runtime that pumps it, for a development probe that
/// times typing: the output sequence counts the terminal's reads, as the engine counts the chunks
/// it applies.
pub trait ProgramTerminalProbe: fmt::Debug + Send + Sync {
    /// The terminal took the bytes of user input, after the reads up to `output_sequence`.
    fn input_written(&self, output_sequence: OutputSequence);

    /// The terminal gave the read of `output_sequence`.
    fn output_read(&self, output_sequence: OutputSequence);
}

/// A started program: the leader of its session, and the terminal side the window keeps.
pub(super) struct Program {
    child: Child,
    /// The session's process group, whose id is the leader's.
    group: Pid,
    terminal: Terminal,
}

/// Who wrote the bytes the program's terminal takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InputOrigin {
    User,
    EngineReply,
}

impl Program {
    /// Opens a terminal of `dimensions` and starts `command` as its session leader. Call it inside
    /// the Tokio runtime that will run [`run`].
    pub(super) fn spawn(
        command: &ProgramCommand,
        dimensions: TerminalDimensions,
        probe: Option<Arc<dyn ProgramTerminalProbe>>,
    ) -> io::Result<Self> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let controller = rustix::pty::openpt(flags)?;
        rustix::pty::grantpt(&controller)?;
        rustix::pty::unlockpt(&controller)?;
        let peer = rustix::pty::ioctl_tiocgptpeer(&controller, flags)?;
        rustix::termios::tcsetwinsize(&controller, winsize(dimensions))?;
        rustix::io::ioctl_fionbio(&controller, true)?;
        let mut process = command.process();
        process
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
            terminal: Terminal {
                // SAFETY: The OwnedFd keeps this controller open and stable until drop.
                descriptor: unsafe { AsyncFd::register(controller) }?,
                probe,
                reads: AtomicU64::new(0),
            },
        })
    }
}

/// Pumps bytes between the program and the engine thread until the program exited and its
/// terminal drained, the owner closes the tab terminal, or the terminal thread stops.
pub(super) async fn run(program: Program, channels: &mut StreamChannels) -> Finish {
    let Program {
        mut child,
        group,
        terminal,
    } = program;
    channels.first_attached.get_or_init(std::time::Instant::now);
    channels.attachment.send_replace(AttachmentState::Attached);
    let mut buffer = vec![0; TERMINAL_DATA_BYTES_MAX].into_boxed_slice();
    let mut pending: Option<EngineInput> = None;
    let mut dimensions_open = true;
    // The reaped leader's end, and until when its terminal drains. Its group is no longer
    // signalled, since the leader's id may name another group by then.
    let mut exited: Option<(Finish, Instant)> = None;
    // Until when the leader may exit on its own after no process holds its terminal open.
    let mut terminal_closed_until: Option<Instant> = None;
    loop {
        let drain_until = exited.as_ref().map(|(_, until)| *until);
        let (input, origin) = tokio::select! {
            biased;
            () = channels.close.cancelled() => {
                if exited.is_none() {
                    hang_up(group, &mut child).await;
                }
                return Finish::Closed;
            }
            () = channels.output.closed() => {
                if exited.is_none() {
                    hang_up(group, &mut child).await;
                }
                return Finish::TerminalStopped;
            }
            status = child.wait(), if exited.is_none() => {
                let finish = exit_finish(status);
                if terminal_closed_until.is_some() {
                    return finish;
                }
                exited = Some((finish, Instant::now() + EXIT_DRAIN_DURATION_MAX));
                continue;
            }
            () = tokio::time::sleep_until(drain_until.unwrap_or_else(Instant::now)),
                if drain_until.is_some() =>
            {
                return exited.map_or(Finish::SessionEnded, |(finish, _)| finish);
            }
            () = tokio::time::sleep_until(terminal_closed_until.unwrap_or_else(Instant::now)),
                if terminal_closed_until.is_some() =>
            {
                return hang_up_outliving_leader(group, &mut child).await;
            }
            permit = channels.output.reserve(), if pending.is_some() => {
                let (Ok(permit), Some(input)) = (permit, pending.take()) else {
                    if exited.is_none() {
                        hang_up(group, &mut child).await;
                    }
                    return Finish::TerminalStopped;
                };
                permit.send(input);
                continue;
            }
            read = terminal.read(&mut buffer), if pending.is_none() && terminal_closed_until.is_none() => {
                match read {
                    Ok(Some(data)) => {
                        pending = Some(EngineInput::Output(data));
                        continue;
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(%error, "reading the program's terminal failed"),
                }
                if let Some((finish, _)) = exited {
                    return finish;
                }
                terminal_closed_until = Some(Instant::now() + CLOSED_TERMINAL_EXIT_GRACE);
                continue;
            }
            Some(data) = channels.input.recv() => (data, InputOrigin::User),
            Some(data) = channels.replies.recv() => (data, InputOrigin::EngineReply),
            changed = channels.dimensions.changed(), if dimensions_open => {
                if changed.is_err() {
                    dimensions_open = false;
                } else if let Err(error) = terminal.resize(*channels.dimensions.borrow_and_update()) {
                    tracing::warn!(%error, "resizing the program's terminal failed");
                }
                continue;
            }
        };
        if terminal_closed_until.is_some() {
            continue;
        }
        let written = tokio::select! {
            biased;
            // The loop's close branch hangs the session up.
            () = channels.close.cancelled() => continue,
            written = tokio::time::timeout(WRITE_TIMEOUT, terminal.write_all(input.as_bytes())) => written,
        };
        match written {
            Ok(Ok(())) => terminal.heard_write(origin),
            Ok(Err(error)) => tracing::warn!(%error, "writing to the program's terminal failed"),
            Err(_) => tracing::warn!("dropped input the program did not read in time"),
        }
    }
}

/// The end of a leader that outlived its closed terminal's grace period: its exit status once its
/// session is hung up.
async fn hang_up_outliving_leader(group: Pid, child: &mut Child) -> Finish {
    hang_up(group, child).await;
    match child.try_wait() {
        Ok(Some(status)) => exit_finish(Ok(status)),
        Ok(None) | Err(_) => Finish::SessionEnded,
    }
}

/// A successful exit ends the session; any other ends it as failed.
fn exit_finish(status: io::Result<ExitStatus>) -> Finish {
    match status {
        Ok(status) => {
            tracing::info!(%status, "the program exited");
            if status.success() {
                Finish::SessionEnded
            } else {
                Finish::ProgramFailed(status)
            }
        }
        Err(error) => {
            tracing::warn!(%error, "waiting for the program failed");
            Finish::SessionEnded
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
struct Terminal {
    descriptor: AsyncFd<OwnedFd>,
    probe: Option<Arc<dyn ProgramTerminalProbe>>,
    /// The reads of the program's output so far, which the probe hears as the output sequence.
    reads: AtomicU64,
}

impl Terminal {
    fn heard_read(&self) {
        if let Some(probe) = &self.probe {
            let reads = self.reads.fetch_add(1, Ordering::Relaxed).saturating_add(1);
            probe.output_read(OutputSequence::new(reads));
        }
    }

    /// Tells the probe that the terminal took the bytes `origin` wrote.
    fn heard_write(&self, origin: InputOrigin) {
        if origin == InputOrigin::User
            && let Some(probe) = &self.probe
        {
            probe.input_written(OutputSequence::new(self.reads.load(Ordering::Relaxed)));
        }
    }

    /// Reads the program's next output through `buffer`, which holds at most
    /// [`TERMINAL_DATA_BYTES_MAX`] bytes; `None` once no process holds the terminal open.
    async fn read(&self, buffer: &mut [u8]) -> io::Result<Option<TerminalData>> {
        loop {
            let mut ready = self.descriptor.readable().await?;
            let read = ready.try_io(|terminal| {
                rustix::io::read(terminal.get_ref(), &mut *buffer).map_err(io::Error::from)
            });
            match read {
                Ok(Ok(0)) => return Ok(None),
                Ok(Ok(count)) => {
                    self.heard_read();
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
            let mut ready = self.descriptor.writable().await?;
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
            self.descriptor.get_ref(),
            winsize(dimensions),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsStr,
        fs,
        num::{NonZeroU16, NonZeroU32},
        os::unix::process::ExitStatusExt,
        path::Path,
        time::Instant,
    };

    use mimux_models::ghostty::config::GhosttyConfig;
    use mimux_terminal_engine::{
        CellPixelSize, EngineOptions, FocusChange, GridSize, Key, KeyInput, Padding, RenderFrame,
        SurfaceLayout,
    };

    use super::*;
    use crate::{
        tab_terminal::{
            ProgramTerminalOptions, SendInputError, TabTerminal, TabTerminalEnd, UserInput,
        },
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
        start_with(script, |command, _| command)
    }

    /// Runs `script` as [`start`] does, with its command changed by `adjust`, which also reads
    /// the scratch directory.
    fn start_with(
        script: &str,
        adjust: impl FnOnce(ProgramCommand, &Path) -> ProgramCommand,
    ) -> Started {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let command = adjust(
            ProgramCommand::new(
                "/bin/sh".into(),
                vec![
                    "-c".into(),
                    script.into(),
                    "sh".into(),
                    directory.path().into(),
                ],
            ),
            directory.path(),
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
            probe: None,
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

        /// Waits for the published frame to show `text`.
        fn wait_for_screen(&self, text: &str) {
            let frame = self.terminal.frame();
            let deadline = Instant::now() + END_TIMEOUT;
            while !frame
                .with_frame(|frame| frame.rows().iter().any(|row| row.text().contains(text)))
            {
                assert!(
                    Instant::now() < deadline,
                    "the program never showed {text:?}"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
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
        let end = started.finish();
        assert!(matches!(end, TabTerminalEnd::SessionEnded), "{end:?}");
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
        started.wait_for_screen("ready");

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
        let end = started.finish();
        assert!(matches!(end, TabTerminalEnd::SessionEnded), "{end:?}");
    }

    #[test]
    fn a_program_that_closes_its_terminal_before_exiting_ends_with_its_own_status() {
        let started = start("exec 0<&- 1>&- 2>&-\nsleep 0.2\n");
        let end = started.finish();
        assert!(matches!(end, TabTerminalEnd::SessionEnded), "{end:?}");
    }

    #[test]
    fn a_program_that_closes_its_terminal_and_keeps_running_is_hung_up() {
        let started = start(
            "echo $$ >\"$1/pid.partial\" && mv \"$1/pid.partial\" \"$1/pid\"\n\
             exec 0<&- 1>&- 2>&-\nexec sleep 600\n",
        );
        let pid = started.wait_for_file("pid");
        let end = started.finish();
        assert!(
            matches!(end, TabTerminalEnd::ProgramFailed(status) if status.signal() == Some(Signal::HUP.as_raw())),
            "{end:?}"
        );
        assert!(!process_exists(&pid));
    }

    #[test]
    fn a_frame_stays_drawn_until_the_terminal_changes_it_again() {
        let started = start("printf 'one'\nread -r _\nprintf 'two'\nexec sleep 600\n");
        let frame = started.terminal.frame();
        started.wait_for_screen("one");
        assert!(frame.undrawn());

        frame.copy_changes_into(&mut RenderFrame::default());
        assert!(!frame.undrawn());

        started
            .terminal
            .send_input(TerminalData::try_new(Bytes::from_static(b"\n")).unwrap())
            .unwrap();
        started.wait_for_screen("two");
        assert!(frame.undrawn());
        started.terminal.close();
        assert!(matches!(started.finish(), TabTerminalEnd::Closed));
    }

    #[test]
    fn a_screen_a_program_holds_and_never_releases_shows_once_the_hold_bound_passes() {
        let started = start("printf 'shown\\033[?2026hheld'\nexec sleep 600\n");
        started.wait_for_screen("shown");
        let shows_held = || {
            started
                .terminal
                .frame()
                .with_frame(|frame| frame.rows().iter().any(|row| row.text().contains("held")))
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !shows_held(),
            "the frame showed output drawn inside the hold"
        );

        started.wait_for_screen("held");
        started.terminal.close();
        assert!(matches!(started.finish(), TabTerminalEnd::Closed));
    }

    #[test]
    fn a_failing_program_reports_its_status_after_its_last_output() {
        let started = start("printf 'last words'\nexit 3\n");
        let end = started.finish();
        assert!(
            matches!(end, TabTerminalEnd::ProgramFailed(status) if status.code() == Some(3)),
            "{end:?}"
        );
        assert!(started.terminal.frame().with_frame(|frame| {
            frame
                .rows()
                .iter()
                .any(|row| row.text().contains("last words"))
        }));
    }

    #[test]
    fn terminal_programs_withhold_window_settings_before_applying_their_own_environment() {
        let command = ProgramCommand::new("program".into(), Vec::new())
            .with_variable("GSK_RENDERER", "gl")
            .without_variable("LIBGL_ALWAYS_SOFTWARE");
        let process = command.process();
        let environment = process
            .as_std()
            .get_envs()
            .collect::<std::collections::HashMap<_, _>>();
        for name in [
            "GDK_DEBUG",
            "GDK_DISABLE",
            "MIMUX_GUI_SOFTWARE_RENDERING",
            "LIBGL_ALWAYS_SOFTWARE",
        ] {
            assert_eq!(environment[OsStr::new(name)], None, "{name}");
        }
        assert_eq!(
            environment[OsStr::new("GSK_RENDERER")],
            Some(OsStr::new("gl"))
        );
    }

    #[test]
    fn the_program_starts_in_its_directory_without_the_variables_it_withholds() {
        let started = start_with(
            "{ pwd; echo \"${HOME-withheld}\"; } >\"$1/start.partial\" && mv \"$1/start.partial\" \"$1/start\"\n",
            |command, directory| {
                fs::create_dir(directory.join("place")).unwrap();
                command
                    .in_directory(directory.join("place"))
                    .without_variable("HOME")
            },
        );
        let expected = format!(
            "{}\nwithheld\n",
            started.directory.path().join("place").display()
        );
        assert_eq!(started.wait_for_file("start"), expected);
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
    fn closing_ends_a_terminal_whose_program_stopped_reading_its_input() {
        let started = start(
            "stty raw -echo\n\
             echo $$ >\"$1/pid.partial\" && mv \"$1/pid.partial\" \"$1/pid\"\nexec sleep 600\n",
        );
        started.wait_for_file("pid");
        // Input fills the terminal, then the queue the program pump reads, then the terminal
        // thread's own queue once that thread waits for room.
        let chunk =
            TerminalData::try_new(Bytes::from(vec![b'x'; TERMINAL_DATA_BYTES_MAX])).unwrap();
        let input = started.terminal.input();
        let deadline = Instant::now() + END_TIMEOUT;
        while input.send(UserInput::Bytes(chunk.clone())) != Err(SendInputError::Full) {
            assert!(Instant::now() < deadline, "the terminal kept taking input");
        }
        let closed_at = Instant::now();
        started.terminal.close();
        assert!(matches!(started.finish(), TabTerminalEnd::Closed));
        assert!(closed_at.elapsed() < WRITE_TIMEOUT);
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
