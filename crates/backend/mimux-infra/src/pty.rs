use std::{
    io::Write,
    path::Path,
    sync::mpsc::{Sender, channel},
    thread::JoinHandle,
};

use mimux_application::ports::TerminalIo;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChildSpec {
    pub program: String,
    pub args: Vec<String>,
}

fn clear_nested_multiplexer(cmd: &mut CommandBuilder) {
    // Prevent tmux from treating the child as a nested client.
    cmd.env_remove("TMUX");
    cmd.env_remove("TMUX_PANE");
}

fn configure_term(cmd: &mut CommandBuilder) {
    // Match xterm.js instead of inheriting unsupported host terminal extensions.
    cmd.env("TERM", "xterm-256color");
}

fn default_size() -> PtySize {
    PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Owns a PTY child and reaps it on drop.
pub struct PtyProcess {
    master: Box<dyn MasterPty + Send>,
    input: Option<Sender<Vec<u8>>>,
    reader: Option<Box<dyn std::io::Read + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    write_handle: Option<JoinHandle<()>>,
    child_label: String,
}

impl PtyProcess {
    /// Spawns a child attached to a PTY.
    ///
    /// # Errors
    ///
    /// Returns an error when the PTY cannot be opened, the child cannot be spawned, or its I/O
    /// handles cannot be obtained.
    pub fn spawn(spec: &ChildSpec, cwd: &Path) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, false)
    }

    /// Spawns a child with terminal line discipline disabled.
    ///
    /// # Errors
    ///
    /// Returns an error when raw terminal mode cannot be configured or the PTY child cannot start.
    pub fn spawn_raw(spec: &ChildSpec, cwd: &Path) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, true)
    }

    fn spawn_with_terminal_mode(spec: &ChildSpec, cwd: &Path, raw: bool) -> anyhow::Result<Self> {
        let mut cmd = CommandBuilder::new(&spec.program);
        for a in &spec.args {
            cmd.arg(a);
        }
        cmd.cwd(cwd);
        clear_nested_multiplexer(&mut cmd);
        configure_term(&mut cmd);
        Self::spawn_builder(cmd, spec.program.clone(), raw)
    }

    fn spawn_builder(cmd: CommandBuilder, child_label: String, raw: bool) -> anyhow::Result<Self> {
        let pair = native_pty_system().openpty(default_size())?;
        if raw {
            configure_raw_terminal(pair.master.as_ref())?;
        }
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave); // so the pty signals EOF when the child exits

        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let (input, in_rx) = channel::<Vec<u8>>();
        let write_handle = std::thread::spawn(move || {
            let mut writer = writer;
            while let Ok(d) = in_rx.recv() {
                if writer.write_all(&d).is_err() {
                    break;
                }
                let _ = writer.flush();
            }
        });

        Ok(Self {
            master: pair.master,
            input: Some(input),
            reader: Some(reader),
            child: Some(child),
            write_handle: Some(write_handle),
            child_label,
        })
    }

    /// Takes the terminal I/O handles once.
    pub fn take_io(&mut self) -> Option<TerminalIo> {
        let input = self.input.as_ref()?.clone();
        let reader = self.reader.take()?;
        Some(TerminalIo::new(reader, input))
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    /// Shuts down the child before resources waiting for PTY EOF are joined.
    /// Dropping the process performs the same cleanup.
    pub fn shutdown(mut self) {
        self.terminate();
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(|c| c.process_id())
    }

    fn terminate(&mut self) {
        self.terminate_with_diagnostic(&mut |message| eprintln!("{message}"));
    }

    fn terminate_with_diagnostic(&mut self, emit: &mut impl FnMut(String)) {
        if let Some(mut child) = self.child.take() {
            if let Ok(Some(status)) = child.try_wait() {
                if let Some(message) = unexpected_signal_message(&self.child_label, &status) {
                    emit(message);
                }
                self.finish_input_writer();
                return;
            }
            // SIGTERM lets multiplexer clients detach cleanly.
            if let Some(pid) = child.process_id() {
                unsafe {
                    libc::kill(pid.cast_signed(), libc::SIGTERM);
                }
            }
            let grace = std::time::Duration::from_secs(2);
            let tick = std::time::Duration::from_millis(50);
            if !exited_within(&mut child, grace, tick) {
                // The portable-pty killer uses SIGHUP, which this child may also ignore.
                if let Some(pid) = child.process_id() {
                    unsafe {
                        libc::kill(pid.cast_signed(), libc::SIGKILL);
                    }
                }
                let _ = child.wait();
            }
        }
        self.finish_input_writer();
    }

    fn finish_input_writer(&mut self) {
        // Closing the channel unblocks the writer before the join.
        self.input.take();
        if let Some(h) = self.write_handle.take() {
            let _ = h.join();
        }
    }
}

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

fn unexpected_signal_message(label: &str, status: &portable_pty::ExitStatus) -> Option<String> {
    status
        .signal()
        .map(|signal| format!("mimux-server: {label} exited from signal {signal}"))
}

impl mimux_application::ports::TerminalSession for PtyProcess {
    fn take_io(&mut self) -> Option<TerminalIo> {
        PtyProcess::take_io(self)
    }
    fn resize(&self, cols: u16, rows: u16) {
        PtyProcess::resize(self, cols, rows);
    }
    fn shutdown(self: Box<Self>) {
        PtyProcess::shutdown(*self);
    }
}

fn exited_within(
    child: &mut Box<dyn portable_pty::Child + Send + Sync>,
    deadline: std::time::Duration,
    tick: std::time::Duration,
) -> bool {
    let end = std::time::Instant::now() + deadline;
    while std::time::Instant::now() < end {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => std::thread::sleep(tick),
            Err(_) => return false,
        }
    }
    false
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        self.terminate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unexpected_signal_message_names_child_and_signal() {
        let status = portable_pty::ExitStatus::with_signal("SIGSEGV");
        assert_eq!(
            unexpected_signal_message("terminal child", &status).as_deref(),
            Some("mimux-server: terminal child exited from signal SIGSEGV")
        );
    }

    #[test]
    fn ordinary_exit_has_no_signal_diagnostic() {
        let status = portable_pty::ExitStatus::with_exit_code(0);
        assert_eq!(unexpected_signal_message("terminal child", &status), None);
    }

    #[test]
    fn clear_nested_multiplexer_removes_tmux_attach_guard_vars() {
        let mut cmd = CommandBuilder::new("tmux");
        cmd.env("TMUX", "/tmp/tmux/default,1,0");
        cmd.env("TMUX_PANE", "%1");
        cmd.env("MIMUX_TEST_KEEP", "keep");

        clear_nested_multiplexer(&mut cmd);

        assert!(cmd.get_env("TMUX").is_none());
        assert!(cmd.get_env("TMUX_PANE").is_none());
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

    #[test]
    fn shutdown_reaps_the_child_no_zombie() {
        let spec = ChildSpec {
            program: "sleep".into(),
            args: vec!["30".into()],
        };
        let mut pty = PtyProcess::spawn(&spec, std::path::Path::new("/")).unwrap();
        let pid = pty.child_pid().expect("child pid");
        drop(pty.take_io());
        PtyProcess::shutdown(pty);
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        if let Ok(stat) = stat {
            assert!(!stat.contains(") Z "), "child left as zombie: {stat}");
        }
    }

    #[test]
    fn shutdown_escalates_to_sigkill_for_term_ignoring_child() {
        let spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "trap '' TERM; sleep 30".into()],
        };
        let mut pty = PtyProcess::spawn(&spec, std::path::Path::new("/")).unwrap();
        let pid = pty.child_pid().expect("child pid");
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
            let mut pty = PtyProcess::spawn(spec, std::path::Path::new("/")).unwrap();
            drop(pty.take_io());
            let mut messages = Vec::new();
            pty.terminate_with_diagnostic(&mut |message| messages.push(message));
            messages
        }

        let natural_spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "kill -TERM $$".into()],
        };
        let mut naturally_signaled =
            PtyProcess::spawn(&natural_spec, std::path::Path::new("/")).unwrap();
        drop(naturally_signaled.take_io());
        let natural_pid = naturally_signaled.child_pid().expect("natural child pid");
        wait_for_zombie(natural_pid);
        let mut natural = Vec::new();
        naturally_signaled.terminate_with_diagnostic(&mut |message| natural.push(message));
        assert_eq!(
            natural,
            ["mimux-server: sh exited from signal Terminated".to_string()]
        );

        let owned_term = messages_for(&ChildSpec {
            program: "sleep".into(),
            args: vec!["30".into()],
        });
        assert!(owned_term.is_empty(), "owned SIGTERM was diagnosed");

        let kill_spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "trap '' TERM; printf ready; sleep 30".into()],
        };
        let mut term_ignoring = PtyProcess::spawn(&kill_spec, std::path::Path::new("/")).unwrap();
        let (mut reader, input) = term_ignoring
            .take_io()
            .expect("pty byte streams")
            .into_parts();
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
        loop {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let close = stat.rfind(')').expect("proc stat comm terminator");
            if stat[close + 2..].starts_with('Z') {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "child did not exit");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
