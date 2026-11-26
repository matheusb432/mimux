use std::{
    collections::VecDeque,
    io::Read,
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        mpsc::{Receiver, SyncSender, TrySendError, sync_channel},
    },
};

use anyhow::Context as _;
use mimux_application::ports::{
    TerminalInput, TerminalIo, TerminalSession, TerminalWorkingDirectory,
    TerminalWorkingDirectoryError,
};
use mimux_models::terminal::{TerminalInstancePort, dimensions::TerminalDimensions};

use crate::pty::PtyProcess;

const ATTACHMENT_OUTPUT_QUEUE_DEPTH: usize = 32;
#[cfg(windows)]
const EXIT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);
const DETACHED_OUTPUT_BYTES_MAX: usize = 1024 * 1024;
const PTY_READ_BUFFER_BYTES: usize = 8 * 1024;

fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn get_mut_recover<T>(mutex: &mut Mutex<T>) -> &mut T {
    mutex
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct AttachmentIdentity;

struct ActiveAttachment {
    identity: Arc<AttachmentIdentity>,
    sender: SyncSender<Vec<u8>>,
}

#[derive(Default)]
struct ShellOutput {
    active: Option<ActiveAttachment>,
    detached: VecDeque<Vec<u8>>,
    detached_bytes: usize,
    ended: bool,
}

impl ShellOutput {
    fn forward(&mut self, bytes: Vec<u8>) {
        if self.ended {
            return;
        }
        let Some(active) = self.active.take() else {
            self.buffer_detached(bytes);
            return;
        };
        match active.sender.try_send(bytes) {
            Ok(()) => self.active = Some(active),
            Err(TrySendError::Full(bytes) | TrySendError::Disconnected(bytes)) => {
                self.buffer_detached(bytes);
            }
        }
    }

    fn buffer_detached(&mut self, bytes: Vec<u8>) {
        self.detached_bytes = self.detached_bytes.saturating_add(bytes.len());
        self.detached.push_back(bytes);
        while self.detached_bytes > DETACHED_OUTPUT_BYTES_MAX && self.discard_oldest() {}
    }

    fn discard_oldest(&mut self) -> bool {
        let Some(discarded) = self.detached.pop_front() else {
            self.detached_bytes = 0;
            return false;
        };
        self.detached_bytes = self.detached_bytes.saturating_sub(discarded.len());
        true
    }

    fn attach(
        &mut self,
        identity: Arc<AttachmentIdentity>,
        sender: SyncSender<Vec<u8>>,
    ) -> Option<VecDeque<Vec<u8>>> {
        if self.ended {
            return None;
        }
        self.active = Some(ActiveAttachment { identity, sender });
        self.detached_bytes = 0;
        Some(std::mem::take(&mut self.detached))
    }

    fn detach(&mut self, identity: &Arc<AttachmentIdentity>) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.identity, identity))
        {
            self.active = None;
        }
    }

    fn end(&mut self) {
        self.ended = true;
        self.active = None;
    }
}

pub(super) struct ManagedShell {
    process: Mutex<Option<PtyProcess>>,
    input: Option<TerminalInput>,
    output: Mutex<ShellOutput>,
    #[cfg(windows)]
    exit_watch_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl ManagedShell {
    pub(super) fn spawn(
        directory: &Path,
        child_label: &str,
        dimensions: TerminalDimensions,
        instance_port: TerminalInstancePort,
    ) -> anyhow::Result<Arc<Self>> {
        let mut process = PtyProcess::spawn_default_shell(
            directory,
            child_label.to_owned(),
            dimensions,
            instance_port,
        )?;
        let io = process
            .take_io()
            .context("taking persistent shell byte streams")?;
        let (reader, input) = io.into_parts();
        let shell = Arc::new(Self {
            process: Mutex::new(Some(process)),
            input: Some(input),
            output: Mutex::new(ShellOutput::default()),
            #[cfg(windows)]
            exit_watch_handle: Mutex::new(None),
        });
        let weak_shell = Arc::downgrade(&shell);
        // Left to end on its own: a background job the shell started keeps the terminal open
        // after the shell is gone, and the pump reads until every holder closes it.
        std::thread::Builder::new()
            .name(format!("mimux-{child_label}-output"))
            .spawn(move || pump_output(reader, &weak_shell))
            .context("spawning persistent shell output pump")?;
        #[cfg(windows)]
        {
            let weak_shell = Arc::downgrade(&shell);
            let exit_watch_handle = std::thread::Builder::new()
                .name(format!("mimux-{child_label}-exit"))
                .spawn(move || close_after_exit(&weak_shell))
                .context("spawning persistent shell exit watch")?;
            *lock_recover(&shell.exit_watch_handle) = Some(exit_watch_handle);
        }
        Ok(shell)
    }

    pub(super) fn shutdown(&self) {
        lock_recover(&self.output).end();
        let process = lock_recover(&self.process).take();
        if let Some(process) = process {
            process.shutdown();
        }
        #[cfg(windows)]
        {
            let exit_watch_handle = lock_recover(&self.exit_watch_handle).take();
            if let Some(exit_watch_handle) = exit_watch_handle {
                let _ = exit_watch_handle.join();
            }
        }
    }

    /// Whether the shell has ended, which ends its output even while a background job it
    /// started keeps the terminal open.
    pub(super) fn is_ended(&self) -> bool {
        if lock_recover(&self.output).ended {
            return true;
        }
        let exited = lock_recover(&self.process)
            .as_mut()
            .is_none_or(PtyProcess::has_exited);
        if exited {
            lock_recover(&self.output).end();
        }
        exited
    }

    pub(super) fn attach(self: &Arc<Self>) -> Option<Box<dyn TerminalSession>> {
        let identity = Arc::new(AttachmentIdentity);
        let (sender, receiver) = sync_channel(ATTACHMENT_OUTPUT_QUEUE_DEPTH);
        let detached = lock_recover(&self.output).attach(Arc::clone(&identity), sender)?;
        let reader = ShellAttachmentReader::new(detached, receiver, Arc::downgrade(self));
        Some(Box::new(ShellAttachment {
            shell: Arc::clone(self),
            identity,
            io: Some(TerminalIo::new(
                Box::new(reader),
                self.input.as_ref()?.clone(),
            )),
        }))
    }

    fn detach(&self, identity: &Arc<AttachmentIdentity>) {
        lock_recover(&self.output).detach(identity);
    }

    pub(super) fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        let process = lock_recover(&self.process);
        process
            .as_ref()
            .context("shell has ended")?
            .resize(dimensions)
    }
}

impl Drop for ManagedShell {
    fn drop(&mut self) {
        self.input.take();
        if let Some(process) = get_mut_recover(&mut self.process).take() {
            process.shutdown();
        }
        #[cfg(windows)]
        if let Some(exit_watch_handle) = get_mut_recover(&mut self.exit_watch_handle).take()
            && exit_watch_handle.thread().id() != std::thread::current().id()
        {
            let _ = exit_watch_handle.join();
        }
    }
}

fn pump_output(mut reader: Box<dyn Read + Send>, weak_shell: &std::sync::Weak<ManagedShell>) {
    let mut buffer = [0; PTY_READ_BUFFER_BYTES];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(count) => count,
        };
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        lock_recover(&shell.output).forward(buffer[..count].to_vec());
    }
    if let Some(shell) = weak_shell.upgrade() {
        lock_recover(&shell.output).end();
    }
}

// ConPTY keeps its output pipe open after shell exit, so the output pump cannot detect exit.
#[cfg(windows)]
fn close_after_exit(weak_shell: &Weak<ManagedShell>) {
    loop {
        std::thread::sleep(EXIT_POLL_INTERVAL);
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let mut process = lock_recover(&shell.process);
        let Some(running) = process.as_mut() else {
            return;
        };
        if running.has_exited() {
            let exited = process.take();
            drop(process);
            if let Some(exited) = exited {
                exited.shutdown();
            }
            return;
        }
    }
}

/// Reads one attachment's output, ending at shell exit and failing once the attachment is detached.
struct ShellAttachmentReader {
    detached: VecDeque<Vec<u8>>,
    receiver: Receiver<Vec<u8>>,
    shell: Weak<ManagedShell>,
    current: Vec<u8>,
    current_offset: usize,
}

impl ShellAttachmentReader {
    fn new(
        detached: VecDeque<Vec<u8>>,
        receiver: Receiver<Vec<u8>>,
        shell: Weak<ManagedShell>,
    ) -> Self {
        Self {
            detached,
            receiver,
            shell,
            current: Vec::new(),
            current_offset: 0,
        }
    }

    fn next_chunk(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        if let Some(chunk) = self.detached.pop_front() {
            return Ok(Some(chunk));
        }
        match self.receiver.recv() {
            Ok(chunk) => Ok(Some(chunk)),
            // A replacement attachment or a full queue detaches this reader from a running shell.
            Err(_) if self.shell.upgrade().is_some_and(|shell| !shell.is_ended()) => {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionAborted,
                    "shell attachment was detached",
                ))
            }
            Err(_) => Ok(None),
        }
    }
}

impl Read for ShellAttachmentReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        while self.current_offset >= self.current.len() {
            let Some(next) = self.next_chunk()? else {
                return Ok(0);
            };
            self.current = next;
            self.current_offset = 0;
        }
        let available = &self.current[self.current_offset..];
        let count = available.len().min(buffer.len());
        buffer[..count].copy_from_slice(&available[..count]);
        self.current_offset += count;
        Ok(count)
    }
}

struct ShellAttachment {
    shell: Arc<ManagedShell>,
    identity: Arc<AttachmentIdentity>,
    io: Option<TerminalIo>,
}

struct UnavailableWorkingDirectory;

impl TerminalWorkingDirectory for UnavailableWorkingDirectory {
    fn current_directory(
        &self,
    ) -> Result<mimux_models::files::AbsolutePath, TerminalWorkingDirectoryError> {
        Err(TerminalWorkingDirectoryError::Unavailable)
    }
}

impl Drop for ShellAttachment {
    fn drop(&mut self) {
        self.shell.detach(&self.identity);
    }
}

impl TerminalSession for ShellAttachment {
    fn take_io(&mut self) -> Option<TerminalIo> {
        self.io.take()
    }

    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        let process = lock_recover(&self.shell.process);
        process.as_ref().map_or_else(
            || Arc::new(UnavailableWorkingDirectory) as Arc<dyn TerminalWorkingDirectory>,
            mimux_application::ports::TerminalSession::working_directory,
        )
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        self.shell.resize(dimensions)
    }

    fn shutdown(self: Box<Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_output_stays_within_its_byte_bound() {
        let mut output = ShellOutput::default();

        output.buffer_detached(vec![1; DETACHED_OUTPUT_BYTES_MAX]);
        output.buffer_detached(vec![2]);

        assert_eq!(output.detached_bytes, 1);
        assert_eq!(output.detached, [vec![2]]);
    }

    fn read_until_end(reader: &mut dyn Read) -> std::io::Result<()> {
        let mut buffer = [0; 256];
        while reader.read(&mut buffer)? > 0 {}
        Ok(())
    }

    #[test]
    fn detached_attachment_fails_while_its_shell_runs_and_ends_with_the_shell() {
        let directory = tempfile::tempdir().unwrap();
        let shell = ManagedShell::spawn(
            directory.path(),
            "test",
            TerminalDimensions::default(),
            TerminalInstancePort::default(),
        )
        .unwrap();
        let (mut replaced, _) = shell.attach().unwrap().take_io().unwrap().into_parts();
        let mut current = shell.attach().unwrap();
        let (mut current_reader, _) = current.take_io().unwrap().into_parts();

        let error = read_until_end(replaced.as_mut()).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);

        shell.shutdown();
        read_until_end(current_reader.as_mut()).unwrap();
    }

    /// A background job the shell started keeps the terminal open after the shell is gone, as
    /// this test does by opening the terminal itself.
    #[cfg(unix)]
    #[test]
    fn shutdown_returns_while_another_process_keeps_the_terminal_open() {
        use std::os::unix::fs::OpenOptionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let shell = ManagedShell::spawn(
            directory.path(),
            "test",
            TerminalDimensions::default(),
            TerminalInstancePort::default(),
        )
        .unwrap();
        let terminal = lock_recover(&shell.process)
            .as_ref()
            .and_then(PtyProcess::tty_name)
            .unwrap();
        let _job_terminal = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(terminal)
            .unwrap();
        let (finished, shut_down) = std::sync::mpsc::channel();
        let stopping = Arc::clone(&shell);
        std::thread::spawn(move || {
            stopping.shutdown();
            let _ = finished.send(());
        });

        assert!(
            shut_down
                .recv_timeout(std::time::Duration::from_secs(10))
                .is_ok(),
            "the shutdown waited for every process to close the terminal"
        );
        assert!(shell.is_ended());
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_ends_when_it_exits_while_another_process_keeps_the_terminal_open() {
        use std::os::unix::fs::OpenOptionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let shell = ManagedShell::spawn(
            directory.path(),
            "test",
            TerminalDimensions::default(),
            TerminalInstancePort::default(),
        )
        .unwrap();
        let (terminal, pid) = {
            let process = lock_recover(&shell.process);
            let process = process.as_ref().unwrap();
            (process.tty_name().unwrap(), process.child_pid().unwrap())
        };
        let _job_terminal = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(terminal)
            .unwrap();
        let mut attachment = shell.attach().unwrap();
        let (mut current_reader, _input) = attachment.take_io().unwrap().into_parts();
        assert!(!shell.is_ended());

        // SAFETY: `kill` has no memory-safety preconditions.
        assert_eq!(unsafe { libc::kill(pid.cast_signed(), libc::SIGKILL) }, 0);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !shell.is_ended() {
            assert!(
                std::time::Instant::now() < deadline,
                "the exited shell still runs"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(shell.attach().is_none());
        read_until_end(current_reader.as_mut()).unwrap();
    }

    #[test]
    fn replaced_attachment_cannot_detach_its_successor() {
        let mut output = ShellOutput::default();
        let first = Arc::new(AttachmentIdentity);
        let second = Arc::new(AttachmentIdentity);
        let (first_sender, first_receiver) = sync_channel(1);
        let (second_sender, _second_receiver) = sync_channel(1);

        output.attach(Arc::clone(&first), first_sender).unwrap();
        output.attach(Arc::clone(&second), second_sender).unwrap();
        output.detach(&first);

        assert!(first_receiver.recv().is_err());
        assert!(
            output
                .active
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(&active.identity, &second))
        );
    }
}
