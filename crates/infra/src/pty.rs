//! PTY plumbing shared by both ws handlers: open a pty, spawn the child on it,
//! and run a blocking thread that drains a `Vec<u8>` input channel into the
//! pty writer. The output reader is handed back to the caller, which either
//! forwards it to the websocket (terminal mode) or drains+discards it (rich
//! mode's input-sink pty). Teardown — terminate (SIGTERM, then SIGKILL on
//! timeout), wait, reap, then end the write thread — is RAII via `Drop`, so it
//! runs on every exit path including early returns.

use std::{
    io::Write,
    path::Path,
    sync::mpsc::{Sender, channel},
    thread::JoinHandle,
};

use application::terminal::child::ChildSpec;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Strip the zellij "I'm inside session X" markers from a child's environment so
/// a spawned `zellij attach` runs as a fresh *external* client. sapp-serve often
/// runs inside a zellij session (you launch `just ship` from one); without this,
/// the inherited `ZELLIJ_SESSION_NAME` makes `zellij attach <that session>` hit
/// zellij's self-attach guard and panic ("attach to the current session is not
/// supported"). Each connection is a separate client and must not inherit the
/// server's nested-session context. Process-local: it only edits this child's
/// env block, never the server's or any running session's.
fn clear_nested_zellij(cmd: &mut CommandBuilder) {
    cmd.env_remove("ZELLIJ");
    cmd.env_remove("ZELLIJ_SESSION_NAME");
    cmd.env_remove("ZELLIJ_PANE_ID");
}

/// Advertise the terminal xterm.js actually emulates. Without this the child
/// inherits the host's `TERM` (e.g. `xterm-ghostty`), so apps emit terminal
/// extensions the web renderer cannot honor — a source of garbled output.
fn configure_term(cmd: &mut CommandBuilder) {
    cmd.env("TERM", "xterm-256color");
}

/// A 30x120 pty (the bridge default; the client resizes on connect).
fn default_size() -> PtySize {
    PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// A spawned child on a native pty. Holds the master (for resize), an input
/// channel feeding a blocking write thread, and the child handle (for graceful
/// `Drop` teardown, force-kill escalation, and reaping). The output reader is
/// taken once via [`PtyProcess::take_reader`].
pub struct PtyProcess {
    master: Box<dyn MasterPty + Send>,
    input: Option<Sender<Vec<u8>>>,
    reader: Option<Box<dyn std::io::Read + Send>>,
    child: Option<Box<dyn portable_pty::Child + Send + Sync>>,
    write_handle: Option<JoinHandle<()>>,
    child_label: String,
}

impl PtyProcess {
    /// Open a pty, spawn `spec` on it in `cwd`, and start the input write thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the pty cannot be opened, the child cannot be
    /// spawned, or the reader/writer handles cannot be obtained.
    pub fn spawn(spec: &ChildSpec, cwd: &Path) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, false)
    }

    /// Opens a raw-mode pty and starts `spec` in `cwd`.
    ///
    /// This bypasses terminal line discipline for byte-oriented child protocols.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use application::terminal::child::ChildSpec;
    /// # use infra::pty::PtyProcess;
    /// let spec = ChildSpec {
    ///     program: "cat".into(),
    ///     args: vec![],
    /// };
    /// let process = PtyProcess::spawn_raw(&spec, std::path::Path::new("/tmp"))?;
    /// # process.shutdown();
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when raw terminal mode cannot be configured or the pty child cannot start.
    pub fn spawn_raw(spec: &ChildSpec, cwd: &Path) -> anyhow::Result<Self> {
        Self::spawn_with_terminal_mode(spec, cwd, true)
    }

    fn spawn_with_terminal_mode(spec: &ChildSpec, cwd: &Path, raw: bool) -> anyhow::Result<Self> {
        let mut cmd = CommandBuilder::new(&spec.program);
        for a in &spec.args {
            cmd.arg(a);
        }
        cmd.cwd(cwd);
        clear_nested_zellij(&mut cmd);
        configure_term(&mut cmd);
        Self::spawn_builder(cmd, spec.program.clone(), raw)
    }

    /// The user's login shell (passwd database via portable-pty), started in `cwd`.
    /// argv0 is `-<shell>` so dotfiles/functions load — nothing shell-specific here.
    ///
    /// # Errors
    ///
    /// Returns an error when the pty cannot be opened or the shell cannot spawn.
    pub fn spawn_default_shell(cwd: &Path) -> anyhow::Result<Self> {
        let mut cmd = CommandBuilder::new_default_prog();
        cmd.cwd(cwd);
        clear_nested_zellij(&mut cmd);
        configure_term(&mut cmd);
        Self::spawn_builder(cmd, "login shell".to_string(), false)
    }

    /// Open a pty, spawn the already-configured `cmd` on it, and start the
    /// input write thread. Callers apply env policy (`clear_nested_zellij`,
    /// `configure_term`) before calling this — it only handles the pty/child
    /// wiring shared by every spawn path.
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

    /// The input sink: bytes sent here are written to the pty by the write thread.
    /// Always present until `Drop`.
    ///
    /// # Panics
    ///
    /// Panics if called after the PTY has begun dropping and taken ownership of the input sender.
    pub fn input(&self) -> &Sender<Vec<u8>> {
        self.input.as_ref().expect("input sender lives until drop")
    }

    /// Take the output reader (once). The caller forwards or drains it.
    pub fn take_reader(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        self.reader.take()
    }

    /// Resize the pty to `cols`x`rows`.
    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    /// Terminates the child and joins the input writer thread.
    ///
    /// Dropping a [`PtyProcess`] performs the same cleanup. Calling this method
    /// lets bridge code make teardown order explicit before it joins resources
    /// that depend on PTY EOF.
    pub fn shutdown(mut self) {
        self.terminate();
    }

    /// The child's OS pid, if it is still tracked (i.e. before/without teardown).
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
            // Polite first: SIGTERM lets a multiplexer client detach cleanly.
            if let Some(pid) = child.process_id() {
                unsafe {
                    libc::kill(pid.cast_signed(), libc::SIGTERM);
                }
            }
            let grace = std::time::Duration::from_secs(2);
            let tick = std::time::Duration::from_millis(50);
            if !exited_within(&mut child, grace, tick) {
                // Escalate: portable-pty's cloned killer sends SIGHUP, which a
                // SIGTERM-ignoring child can also ignore. Go straight to SIGKILL.
                if let Some(pid) = child.process_id() {
                    unsafe {
                        libc::kill(pid.cast_signed(), libc::SIGKILL);
                    }
                }
                let _ = child.wait(); // always reap
            }
        }
        self.finish_input_writer();
    }

    fn finish_input_writer(&mut self) {
        // Drop the sender so the write thread's recv loop ends, then join it.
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
        .map(|signal| format!("sapp-serve: {label} exited from signal {signal}"))
}

impl application::ports::ShellSession for PtyProcess {
    fn take_reader(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        PtyProcess::take_reader(self)
    }
    fn input(&self) -> std::sync::mpsc::Sender<Vec<u8>> {
        PtyProcess::input(self).clone()
    }
    fn resize(&self, cols: u16, rows: u16) {
        PtyProcess::resize(self, cols, rows);
    }
    fn child_pid(&self) -> Option<u32> {
        PtyProcess::child_pid(self)
    }
    fn shutdown(self: Box<Self>) {
        PtyProcess::shutdown(*self);
    }
}

/// Polls `try_wait` every `tick` until `deadline` passes. True iff the child
/// exited (and was thereby reaped); false on timeout or a wait error.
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
            unexpected_signal_message("login shell", &status).as_deref(),
            Some("sapp-serve: login shell exited from signal SIGSEGV")
        );
    }

    #[test]
    fn ordinary_exit_has_no_signal_diagnostic() {
        let status = portable_pty::ExitStatus::with_exit_code(0);
        assert_eq!(unexpected_signal_message("login shell", &status), None);
    }

    #[test]
    fn clear_nested_zellij_removes_self_attach_guard_vars() {
        // `env` overrides survive whether or not the test runs inside zellij,
        // so set the guard vars explicitly, then assert the strip removed them
        // and left an unrelated var intact.
        let mut cmd = CommandBuilder::new("zellij");
        cmd.env("ZELLIJ", "0");
        cmd.env("ZELLIJ_SESSION_NAME", "ssh");
        cmd.env("ZELLIJ_PANE_ID", "1");
        cmd.env("SAPP_TEST_KEEP", "keep");

        clear_nested_zellij(&mut cmd);

        assert!(cmd.get_env("ZELLIJ").is_none());
        assert!(cmd.get_env("ZELLIJ_SESSION_NAME").is_none());
        assert!(cmd.get_env("ZELLIJ_PANE_ID").is_none());
        assert_eq!(
            cmd.get_env("SAPP_TEST_KEEP"),
            Some(std::ffi::OsStr::new("keep"))
        );
    }

    #[test]
    fn configure_term_pins_xterm_256color() {
        let mut cmd = CommandBuilder::new("zellij");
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
        drop(pty.take_reader());
        PtyProcess::shutdown(pty);
        // Reaped means /proc/<pid> is gone or at least not a zombie owned by us.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
        if let Ok(stat) = stat {
            assert!(!stat.contains(") Z "), "child left as zombie: {stat}");
        }
    }

    #[test]
    fn default_shell_spawn_runs_a_live_child() {
        // new_default_prog resolves the passwd shell; on any Linux dev/CI box this
        // spawns and stays alive long enough to observe a pid.
        let pty = PtyProcess::spawn_default_shell(std::path::Path::new("/")).unwrap();
        assert!(pty.child_pid().is_some());
        PtyProcess::shutdown(pty);
    }

    #[test]
    fn shutdown_escalates_to_sigkill_for_term_ignoring_child() {
        let spec = ChildSpec {
            program: "sh".into(),
            args: vec!["-c".into(), "trap '' TERM; sleep 30".into()],
        };
        let mut pty = PtyProcess::spawn(&spec, std::path::Path::new("/")).unwrap();
        let pid = pty.child_pid().expect("child pid");
        drop(pty.take_reader());
        // Give the shell a beat to install the trap before we signal it.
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
            drop(pty.take_reader());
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
        drop(naturally_signaled.take_reader());
        let natural_pid = naturally_signaled.child_pid().expect("natural child pid");
        wait_for_zombie(natural_pid);
        let mut natural = Vec::new();
        naturally_signaled.terminate_with_diagnostic(&mut |message| natural.push(message));
        assert_eq!(
            natural,
            ["sapp-serve: sh exited from signal Terminated".to_string()]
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
        let mut reader = term_ignoring.take_reader().expect("pty reader");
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
