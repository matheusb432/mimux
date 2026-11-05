use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

use mimux_application::ports::{
    TerminalInput, TerminalIo, TerminalWorkingDirectory, TerminalWorkingDirectoryError,
};
use mimux_models::{files::AbsolutePath, terminal::dimensions::TerminalDimensions};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::mpsc::Receiver;

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

/// Client input frames queued for the PTY writer; each frame holds at most 64 KiB.
const INPUT_QUEUE_DEPTH: usize = 32;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChildSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Names the variables a multiplexer exports to identify its own panes.
pub(crate) const NESTED_MULTIPLEXER_ENVIRONMENT: [&str; 5] = [
    "TMUX",
    "TMUX_PANE",
    "ZELLIJ",
    "ZELLIJ_SESSION_NAME",
    "ZELLIJ_PANE_ID",
];

fn clear_nested_multiplexer(cmd: &mut CommandBuilder) {
    // Prevent a multiplexer from treating the child as a nested client.
    for name in NESTED_MULTIPLEXER_ENVIRONMENT {
        cmd.env_remove(name);
    }
}

fn configure_term(cmd: &mut CommandBuilder) {
    // Match xterm.js instead of inheriting unsupported host terminal extensions.
    cmd.env("TERM", "xterm-256color");
}

/// Owns a PTY child and reaps it on drop.
pub struct PtyProcess {
    master: Box<dyn MasterPty + Send>,
    input: Option<TerminalInput>,
    reader: Option<Box<dyn std::io::Read + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    write_handle: Option<JoinHandle<()>>,
    input_stopped: Arc<AtomicBool>,
    child_label: String,
    log: ChildProcessLog,
}

impl PtyProcess {
    /// Spawns a child attached to a PTY.
    ///
    /// # Errors
    ///
    /// Returns an error when the PTY cannot be opened, the child cannot be spawned, or its I/O
    /// handles cannot be obtained.
    pub fn spawn(
        spec: &ChildSpec,
        cwd: &Path,
        dimensions: TerminalDimensions,
    ) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, dimensions, false)
    }

    /// Spawns a child with terminal line discipline disabled.
    ///
    /// # Errors
    ///
    /// Returns an error when raw terminal mode cannot be configured or the PTY child cannot start.
    pub fn spawn_raw(
        spec: &ChildSpec,
        cwd: &Path,
        dimensions: TerminalDimensions,
    ) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, dimensions, true)
    }

    /// Spawns the current user's login shell in an existing directory.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory is unavailable or the PTY child cannot start.
    pub fn spawn_default_shell(
        cwd: &Path,
        child_label: String,
        dimensions: TerminalDimensions,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(cwd.is_dir(), "shell working directory is unavailable");
        let mut cmd = CommandBuilder::new_default_prog();
        cmd.cwd(cwd);
        clear_nested_multiplexer(&mut cmd);
        configure_term(&mut cmd);
        Self::spawn_builder(cmd, child_label, dimensions, false)
    }

    fn spawn_with_terminal_mode(
        spec: &ChildSpec,
        cwd: &Path,
        dimensions: TerminalDimensions,
        raw: bool,
    ) -> anyhow::Result<Self> {
        let mut cmd = CommandBuilder::new(&spec.program);
        for a in &spec.args {
            cmd.arg(a);
        }
        cmd.cwd(cwd);
        clear_nested_multiplexer(&mut cmd);
        configure_term(&mut cmd);
        Self::spawn_builder(cmd, spec.program.clone(), dimensions, raw)
    }

    fn spawn_builder(
        cmd: CommandBuilder,
        child_label: String,
        dimensions: TerminalDimensions,
        raw: bool,
    ) -> anyhow::Result<Self> {
        let pair = native_pty_system().openpty(PtySize {
            rows: dimensions.rows(),
            cols: dimensions.columns(),
            pixel_width: 0,
            pixel_height: 0,
        })?;
        if raw {
            configure_raw_terminal(pair.master.as_ref())?;
        }
        let log = child_process_log(&cmd);
        let child = pair
            .slave
            .spawn_command(cmd)
            .inspect_err(|error| log.spawn_failed(&std::io::Error::other(error.to_string())))?;
        log.spawned(child.process_id());
        drop(pair.slave); // so the pty signals EOF when the child exits

        let input_stopped = Arc::new(AtomicBool::new(false));
        let mut process = Self {
            master: pair.master,
            input: None,
            reader: None,
            child: Some(child),
            write_handle: None,
            input_stopped,
            child_label,
            log,
        };
        process.reader = Some(process.master.try_clone_reader()?);
        let writer = process.master.take_writer()?;
        let (input, in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(INPUT_QUEUE_DEPTH);
        process.input = Some(input);
        let writer_stopped = Arc::clone(&process.input_stopped);
        process.write_handle = Some(
            std::thread::Builder::new()
                .spawn(move || write_input(writer, in_rx, &writer_stopped))?,
        );
        Ok(process)
    }

    /// Takes the terminal I/O handles once.
    pub fn take_io(&mut self) -> Option<TerminalIo> {
        let input = self.input.as_ref()?.clone();
        let reader = self.reader.take()?;
        Some(TerminalIo::new(reader, input))
    }

    pub fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        self.master.resize(PtySize {
            rows: dimensions.rows(),
            cols: dimensions.columns(),
            pixel_width: 0,
            pixel_height: 0,
        })
    }

    /// Shuts down the child before resources waiting for PTY EOF are joined.
    /// Dropping the process performs the same cleanup.
    pub fn shutdown(mut self) {
        self.terminate();
    }

    #[cfg(unix)]
    pub(crate) fn wait_for_output(&self, timeout: std::time::Duration) -> std::io::Result<bool> {
        let fd = self
            .master
            .as_raw_fd()
            .ok_or_else(|| std::io::Error::other("PTY does not expose its output descriptor"))?;
        let mut descriptor = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: descriptor names the master owned by self and remains valid for this call.
        let ready = unsafe { libc::poll(&raw mut descriptor, 1, timeout_ms) };
        if ready < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(ready > 0)
    }

    /// Names the terminal device the child sees, which multiplexers use to identify its client.
    #[must_use]
    pub fn tty_name(&self) -> Option<PathBuf> {
        #[cfg(unix)]
        return self.master.tty_name();
        #[cfg(not(unix))]
        None
    }

    #[must_use]
    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(|c| c.process_id())
    }

    #[cfg(windows)]
    pub(crate) fn has_exited(&mut self) -> bool {
        self.child
            .as_mut()
            .is_none_or(|child| matches!(child.try_wait(), Ok(Some(_))))
    }

    fn terminate(&mut self) {
        let child_label = self.child_label.clone();
        self.terminate_with_diagnostic(&mut |signal| {
            tracing::warn!(
                child = %child_label,
                signal,
                "terminal child exited from an unexpected signal"
            );
        });
    }

    fn terminate_with_diagnostic(&mut self, emit_unexpected_signal: &mut impl FnMut(String)) {
        if let Some(mut child) = self.child.take() {
            terminate_child(&mut child, &self.log, emit_unexpected_signal);
        }
        self.finish_input_writer();
    }

    fn finish_input_writer(&mut self) {
        // Attachments may retain senders after the process ends, so wake the writer explicitly.
        self.input_stopped.store(true, Ordering::Release);
        // A full queue already has a message that will wake the writer.
        if let Some(input) = self.input.take() {
            let _ = input.try_send(Vec::new());
        }
        if let Some(h) = self.write_handle.take() {
            let _ = h.join();
        }
    }
}

fn write_input(
    mut writer: Box<dyn Write + Send>,
    mut input: Receiver<Vec<u8>>,
    stopped: &AtomicBool,
) {
    while let Some(data) = input.blocking_recv() {
        if stopped.load(Ordering::Acquire) || writer.write_all(&data).is_err() {
            break;
        }
        let _ = writer.flush();
    }
}

fn child_process_log(cmd: &CommandBuilder) -> ChildProcessLog {
    match cmd.get_argv().split_first() {
        Some((program, arguments)) => {
            ChildProcessLog::new(program, arguments, ChildProcessVerbosity::Info)
        }
        None => ChildProcessLog::new(
            cmd.get_shell(),
            std::iter::empty::<&str>(),
            ChildProcessVerbosity::Info,
        ),
    }
}

fn child_exit(status: &portable_pty::ExitStatus) -> ChildExit {
    ChildExit {
        exit_code: i32::try_from(status.exit_code()).ok(),
        signal: status.signal().map(str::to_owned),
        success: status.success(),
    }
}

#[cfg(unix)]
fn terminate_child(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    log: &ChildProcessLog,
    emit_unexpected_signal: &mut impl FnMut(String),
) {
    let pid = child.process_id();
    if let Ok(Some(status)) = child.try_wait() {
        log.exited(pid, &child_exit(&status));
        unexpected_signal(&status)
            .into_iter()
            .for_each(emit_unexpected_signal);
        return;
    }

    // SIGTERM gives interactive terminal children a bounded graceful exit opportunity.
    signal_child(child.as_ref(), log, libc::SIGTERM, "SIGTERM");
    let grace = std::time::Duration::from_secs(2);
    let tick = std::time::Duration::from_millis(50);
    let status = exited_within(child, grace, tick).or_else(|| {
        // The portable-pty killer uses SIGHUP, which this child may also ignore.
        signal_child(child.as_ref(), log, libc::SIGKILL, "SIGKILL");
        child.wait().ok()
    });
    if let Some(status) = status {
        log.exited(pid, &child_exit(&status));
    }
}

#[cfg(windows)]
fn terminate_child(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    log: &ChildProcessLog,
    _emit_unexpected_signal: &mut impl FnMut(String),
) {
    let pid = child.process_id();
    if let Ok(Some(status)) = child.try_wait() {
        log.exited(pid, &child_exit(&status));
        return;
    }
    log.signaled(pid, "TerminateProcess");
    let _ = child.kill();
    if let Ok(status) = child.wait() {
        log.exited(pid, &child_exit(&status));
    }
}

#[cfg(unix)]
fn signal_child(
    child: &(dyn portable_pty::Child + Send + Sync),
    log: &ChildProcessLog,
    signal: i32,
    signal_name: &'static str,
) {
    if let Some(pid) = child.process_id() {
        log.signaled(Some(pid), signal_name);
        unsafe {
            libc::kill(pid.cast_signed(), signal);
        }
    }
}

#[cfg(unix)]
fn configure_raw_terminal(master: &dyn MasterPty) -> anyhow::Result<()> {
    let fd = master
        .as_raw_fd()
        .ok_or_else(|| anyhow::anyhow!("pty does not expose a terminal descriptor"))?;
    let mut settings = std::mem::MaybeUninit::<libc::termios>::uninit();
    if unsafe { libc::tcgetattr(fd, settings.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut settings = unsafe { settings.assume_init() };
    unsafe {
        libc::cfmakeraw(&raw mut settings);
    }
    if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw const settings) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(windows)]
fn configure_raw_terminal(_master: &dyn MasterPty) -> anyhow::Result<()> {
    anyhow::bail!("raw PTY mode is unavailable on Windows")
}

#[cfg(unix)]
fn unexpected_signal(status: &portable_pty::ExitStatus) -> Option<String> {
    status.signal().map(str::to_owned)
}

impl mimux_application::ports::TerminalSession for PtyProcess {
    fn take_io(&mut self) -> Option<TerminalIo> {
        PtyProcess::take_io(self)
    }
    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        Arc::new(ProcessWorkingDirectory {
            child_pid: self.child_pid(),
        })
    }
    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        PtyProcess::resize(self, dimensions)
    }
    fn shutdown(self: Box<Self>) {
        PtyProcess::shutdown(*self);
    }
}

struct ProcessWorkingDirectory {
    child_pid: Option<u32>,
}

impl TerminalWorkingDirectory for ProcessWorkingDirectory {
    fn current_directory(&self) -> Result<AbsolutePath, TerminalWorkingDirectoryError> {
        let child_pid = self
            .child_pid
            .ok_or(TerminalWorkingDirectoryError::Unavailable)?;
        process_working_directory(child_pid)
            .and_then(|path| AbsolutePath::try_new(path).map_err(Into::into))
            .map_err(TerminalWorkingDirectoryError::Inspection)
    }
}

#[cfg(target_os = "linux")]
fn process_working_directory(child_pid: u32) -> anyhow::Result<PathBuf> {
    std::fs::read_link(format!("/proc/{child_pid}/cwd")).map_err(anyhow::Error::new)
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn process_working_directory(child_pid: u32) -> anyhow::Result<PathBuf> {
    use anyhow::Context as _;
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

    let pid = Pid::from_u32(child_pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .without_tasks(),
    );
    system
        .process(pid)
        .and_then(sysinfo::Process::cwd)
        .map(Path::to_path_buf)
        .with_context(|| {
            format!("working directory for terminal process {child_pid} is unavailable")
        })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn process_working_directory(_child_pid: u32) -> anyhow::Result<PathBuf> {
    anyhow::bail!("terminal working-directory inspection is unsupported on this platform")
}

#[cfg(unix)]
fn exited_within(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    deadline: std::time::Duration,
    tick: std::time::Duration,
) -> Option<portable_pty::ExitStatus> {
    let end = std::time::Instant::now() + deadline;
    while std::time::Instant::now() < end {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => std::thread::sleep(tick),
            Err(_) => return None,
        }
    }
    None
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn unexpected_signal_names_the_signal() {
        let status = portable_pty::ExitStatus::with_signal("SIGSEGV");
        assert_eq!(unexpected_signal(&status).as_deref(), Some("SIGSEGV"));
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_exit_has_no_signal_diagnostic() {
        let status = portable_pty::ExitStatus::with_exit_code(0);
        assert_eq!(unexpected_signal(&status), None);
    }

    #[test]
    fn clear_nested_multiplexer_removes_attach_guard_vars() {
        let mut cmd = CommandBuilder::new("tmux");
        cmd.env("TMUX", "/tmp/tmux/default,1,0");
        cmd.env("TMUX_PANE", "%1");
        cmd.env("ZELLIJ", "0");
        cmd.env("ZELLIJ_SESSION_NAME", "work");
        cmd.env("ZELLIJ_PANE_ID", "1");
        cmd.env("MIMUX_TEST_KEEP", "keep");

        clear_nested_multiplexer(&mut cmd);

        for name in NESTED_MULTIPLEXER_ENVIRONMENT {
            assert!(cmd.get_env(name).is_none(), "{name} survived");
        }
        assert_eq!(
            cmd.get_env("MIMUX_TEST_KEEP"),
            Some(std::ffi::OsStr::new("keep"))
        );
    }

    #[test]
    fn configure_term_pins_xterm_256color() {
        let mut cmd = CommandBuilder::new("tmux");
        configure_term(&mut cmd);
        assert_eq!(
            cmd.get_env("TERM"),
            Some(std::ffi::OsStr::new("xterm-256color"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn process_working_directory_reads_the_live_child_directory() {
        use mimux_application::ports::TerminalSession as _;

        let directory = tempfile::tempdir().unwrap();
        let spec = ChildSpec {
            program: "sleep".into(),
            args: vec!["30".into()],
        };
        let pty =
            PtyProcess::spawn(&spec, directory.path(), TerminalDimensions::default()).unwrap();
        let working_directory = pty.working_directory();

        assert_eq!(
            working_directory.current_directory().unwrap().as_path(),
            directory.path()
        );

        PtyProcess::shutdown(pty);
    }

    #[cfg(unix)]
    #[test]
    fn terminal_program_observes_requested_size_from_startup() {
        use std::{io::BufRead as _, time::Duration};

        let spec = ChildSpec {
            program: "stty".into(),
            args: vec!["size".into()],
        };
        let mut process = PtyProcess::spawn(
            &spec,
            std::path::Path::new("/"),
            TerminalDimensions::try_new(37, 19).unwrap(),
        )
        .unwrap();
        let (reader, input) = process.take_io().unwrap().into_parts();
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut line = String::new();
            let result = std::io::BufReader::new(reader)
                .read_line(&mut line)
                .map(|_| line);
            let _ = sender.send(result);
        });
        let result = receiver.recv_timeout(Duration::from_secs(3));
        drop(input);
        process.shutdown();
        reader.join().unwrap();
        assert_eq!(result.unwrap().unwrap().trim(), "19 37");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn shutdown_reaps_the_child_no_zombie() {
        let spec = ChildSpec {
            program: "sleep".into(),
            args: vec!["30".into()],
        };
        let mut pty = PtyProcess::spawn(
            &spec,
            std::path::Path::new("/"),
            TerminalDimensions::default(),
        )
        .unwrap();
        let pid = pty.child_pid().unwrap();
        drop(pty.take_io());
        PtyProcess::shutdown(pty);
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        if let Ok(stat) = stat {
            assert!(!stat.contains(") Z "), "child left as zombie: {stat}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_escalates_to_sigkill_for_term_ignoring_child() {
        let spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "trap '' TERM; sleep 30".into()],
        };
        let mut pty = PtyProcess::spawn(
            &spec,
            std::path::Path::new("/"),
            TerminalDimensions::default(),
        )
        .unwrap();
        let pid = pty.child_pid().unwrap();
        drop(pty.take_io());
        // Wait for the child to install the signal trap.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let began = std::time::Instant::now();
        PtyProcess::shutdown(pty);
        assert!(
            began.elapsed() < std::time::Duration::from_secs(10),
            "teardown hung"
        );
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        if let Ok(stat) = stat {
            assert!(!stat.contains(") Z "), "child left as zombie: {stat}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn natural_signal_is_diagnosed_but_owned_shutdown_signals_are_quiet() {
        fn messages_for(spec: &ChildSpec) -> Vec<String> {
            let mut pty = PtyProcess::spawn(
                spec,
                std::path::Path::new("/"),
                TerminalDimensions::default(),
            )
            .unwrap();
            drop(pty.take_io());
            let mut messages = Vec::new();
            pty.terminate_with_diagnostic(&mut |message| messages.push(message));
            messages
        }

        let natural_spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "kill -TERM $$".into()],
        };
        let mut naturally_signaled = PtyProcess::spawn(
            &natural_spec,
            std::path::Path::new("/"),
            TerminalDimensions::default(),
        )
        .unwrap();
        drop(naturally_signaled.take_io());
        let natural_pid = naturally_signaled.child_pid().unwrap();
        wait_for_zombie(natural_pid);
        let mut natural = Vec::new();
        naturally_signaled.terminate_with_diagnostic(&mut |message| natural.push(message));
        assert_eq!(natural, ["Terminated".to_string()]);

        let owned_term = messages_for(&ChildSpec {
            program: "sleep".into(),
            args: vec!["30".into()],
        });
        assert!(owned_term.is_empty(), "owned SIGTERM was diagnosed");

        let kill_spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "trap '' TERM; printf ready; sleep 30".into()],
        };
        let mut term_ignoring = PtyProcess::spawn(
            &kill_spec,
            std::path::Path::new("/"),
            TerminalDimensions::default(),
        )
        .unwrap();
        let (mut reader, input) = term_ignoring.take_io().unwrap().into_parts();
        drop(input);
        let mut ready = [0; 5];
        std::io::Read::read_exact(&mut reader, &mut ready).unwrap();
        assert_eq!(&ready, b"ready");
        drop(reader);
        let mut owned_kill = Vec::new();
        term_ignoring.terminate_with_diagnostic(&mut |message| owned_kill.push(message));
        assert!(owned_kill.is_empty(), "owned SIGKILL was diagnosed");
    }

    #[cfg(target_os = "linux")]
    fn wait_for_zombie(pid: u32) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !is_zombie(pid) {
            assert!(std::time::Instant::now() < deadline, "child did not exit");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[cfg(target_os = "linux")]
    fn is_zombie(pid: u32) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let close = stat.rfind(')').unwrap();
        stat[close + 2..].starts_with('Z')
    }
}
