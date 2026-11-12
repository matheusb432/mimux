use std::{
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
    time::Duration,
};
#[cfg(windows)]
use std::{
    os::windows::io::AsRawHandle as _,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use anyhow::Context as _;
use mimux_application::ports::{TerminalIo, TerminalSession, TerminalVisibilityControl};
use mimux_models::{RemoteHost, terminal::dimensions::TerminalDimensions};

#[cfg(target_os = "linux")]
use super::SSH_FAILURE_EXIT_CODE;
use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, Ssh,
    client_visibility::{RemoteClientTty, RemoteClientVisibility},
};
use crate::pty::{ChildSpec, PtyProcess};

/// Opens the readiness marker the remote shell prints, which a space, what `tty` printed there,
/// and [`READY_MARKER_END`] follow.
const READY_MARKER_START: &[u8] = b"\x1emimux-ssh-ready";
const READY_MARKER_END: u8 = 0x1f;
const PREAMBLE_BYTES_MAX: usize = 64 * 1024;
const READY_WAIT_MAX: Duration = Duration::from_secs(CONNECT_TIMEOUT_SECONDS_ATTACH + 2);
#[cfg(target_os = "linux")]
const SSH_EXIT_WAIT_MAX: Duration = Duration::from_secs(1);
#[cfg(target_os = "linux")]
const SSH_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Starts `spec`'s `ssh` on a terminal and waits until the host's shell reports it ready, naming
/// the terminal that the host's tmux client attaches on, which hides and shows it through `ssh`.
pub(super) fn open(
    spec: &ChildSpec,
    home: &Path,
    dimensions: TerminalDimensions,
    ssh: Ssh,
    host: &RemoteHost,
) -> anyhow::Result<Box<dyn TerminalSession>> {
    let started = std::time::Instant::now();
    let mut process = PtyProcess::spawn(spec, home, dimensions)?;
    let io = process
        .take_io()
        .context("SSH attachment has no terminal I/O")?;
    let (reader, input) = io.into_parts();
    let ready = match wait_ready(&process, reader) {
        Ok(ready) => ready,
        Err(error) => {
            process.shutdown();
            return Err(error);
        }
    };
    tracing::debug!(
        %host,
        ready_ms = started.elapsed().as_millis(),
        "SSH attachment ready"
    );
    if ready.client.is_none() {
        tracing::debug!(%host, "the host named no terminal for the attachment's tmux client");
    }
    Ok(Box::new(RemoteTerminalSession {
        io: Some(TerminalIo::new(ready.output, input)),
        visibility_control: Arc::new(RemoteClientVisibility::new(ssh, host.clone(), ready.client)),
        process,
    }))
}

/// An attachment whose host reported it ready: the output after the readiness marker, and the
/// terminal its tmux client runs on when the host named one.
struct Ready {
    output: Box<dyn Read + Send>,
    client: Option<RemoteClientTty>,
}

#[cfg(unix)]
fn wait_ready(process: &PtyProcess, reader: Box<dyn Read + Send>) -> anyhow::Result<Ready> {
    let deadline = std::time::Instant::now() + READY_WAIT_MAX;
    read_ready(reader, || {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        anyhow::ensure!(
            !remaining.is_zero() && process.wait_for_output(remaining)?,
            "SSH attachment did not become ready in time",
        );
        Ok(())
    })
}

#[cfg(windows)]
fn wait_ready(_: &PtyProcess, reader: Box<dyn Read + Send>) -> anyhow::Result<Ready> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let cancelled = Arc::new(AtomicBool::new(false));
    let reader_cancelled = Arc::clone(&cancelled);
    let readiness = std::thread::Builder::new().spawn(move || {
        let _ = sender.send(read_ready(reader, || {
            anyhow::ensure!(
                !reader_cancelled.load(Ordering::Acquire),
                "SSH attachment cancelled"
            );
            Ok(())
        }));
    })?;
    let ready = receiver
        .recv_timeout(READY_WAIT_MAX)
        .context("SSH attachment did not become ready")
        .and_then(|ready| ready);
    if ready.is_err() {
        cancelled.store(true, Ordering::Release);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !readiness.is_finished() {
            // SAFETY: the owned thread handle stays valid through cancellation and joining.
            unsafe {
                cancel_synchronous_io(readiness.as_raw_handle());
            }
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "SSH readiness read cancellation timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    readiness
        .join()
        .map_err(|_| anyhow::anyhow!("SSH readiness reader panicked"))?;
    ready
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "CancelSynchronousIo"]
    fn cancel_synchronous_io(thread: *mut std::ffi::c_void) -> i32;
}

fn read_ready(
    mut reader: Box<dyn Read + Send>,
    mut wait: impl FnMut() -> anyhow::Result<()>,
) -> anyhow::Result<Ready> {
    let mut preamble = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        wait()?;
        let remaining = PREAMBLE_BYTES_MAX - preamble.len();
        let available = buffer.len().min(remaining);
        let read = reader.read(&mut buffer[..available])?;
        preamble.extend_from_slice(&buffer[..read]);
        if let Some((client, output_start)) = ready_marker(&preamble)? {
            let output = preamble.split_off(output_start);
            return Ok(Ready {
                output: Box::new(Cursor::new(output).chain(reader)),
                client,
            });
        }
        anyhow::ensure!(
            read != 0 && preamble.len() < PREAMBLE_BYTES_MAX,
            "SSH attachment closed before becoming ready: {}",
            super::shown_stderr(&preamble),
        );
    }
}

/// Finds a whole readiness marker in `preamble`: the terminal it names, if any, and where the
/// terminal's output starts after it; `None` until the marker has arrived.
fn ready_marker(preamble: &[u8]) -> anyhow::Result<Option<(Option<RemoteClientTty>, usize)>> {
    let Some(named_from) = preamble
        .windows(READY_MARKER_START.len())
        .position(|bytes| bytes == READY_MARKER_START)
        .map(|position| position + READY_MARKER_START.len())
    else {
        return Ok(None);
    };
    let named = &preamble[named_from..];
    let Some(named_length) = named.iter().position(|byte| *byte == READY_MARKER_END) else {
        // A space and the device path, which the end of the marker follows.
        anyhow::ensure!(
            named.len() <= RemoteClientTty::BYTES_MAX + 1,
            "SSH attachment sent an unterminated readiness marker"
        );
        return Ok(None);
    };
    Ok(Some((
        RemoteClientTty::parse(&named[..named_length]),
        named_from + named_length + 1,
    )))
}

/// An attachment whose working directory and other clients live on another host.
struct RemoteTerminalSession {
    process: PtyProcess,
    io: Option<TerminalIo>,
    visibility_control: Arc<dyn TerminalVisibilityControl>,
}

impl TerminalSession for RemoteTerminalSession {
    fn take_io(&mut self) -> Option<TerminalIo> {
        let ssh = self.process.child_pid();
        let (reader, input) = self.io.take()?.into_parts();
        Some(TerminalIo::new(
            Box::new(AttachmentOutput { reader, ssh }),
            input,
        ))
    }

    fn visibility_control(&self) -> Arc<dyn TerminalVisibilityControl> {
        Arc::clone(&self.visibility_control)
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        self.process.resize(dimensions)
    }

    fn shutdown(self: Box<Self>) {
        self.process.shutdown();
    }
}

/// An attachment's output, which ends in an error instead of end of file when `ssh` lost its
/// connection, so the stream closes without announcing that the session ended and its client
/// reattaches. Detaching or the session ending still ends the output.
struct AttachmentOutput {
    reader: Box<dyn Read + Send>,
    ssh: Option<u32>,
}

impl Read for AttachmentOutput {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.reader.read(buffer)?;
        if read == 0 && self.ssh.is_some_and(lost_connection) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionAborted,
                "ssh lost the connection to the host",
            ));
        }
        Ok(read)
    }
}

/// Waits briefly for `ssh` to exit after its terminal closed and reports whether it exited with
/// its own failure status. The child stays unreaped, so its owner still collects it.
#[cfg(target_os = "linux")]
fn lost_connection(pid: libc::id_t) -> bool {
    let deadline = std::time::Instant::now() + SSH_EXIT_WAIT_MAX;
    loop {
        // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to overwrite.
        let mut information: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `information` is a valid, writable `siginfo_t`; `WNOWAIT` leaves the child
        // waitable by its owner.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &raw mut information,
                libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
            )
        };
        if result != 0 {
            return false;
        }
        // SAFETY: `waitid` succeeded, so the pid field is initialized; zero means still running.
        if unsafe { information.si_pid() } != 0 {
            // SAFETY: a reported child carries its exit status.
            let status = unsafe { information.si_status() };
            return information.si_code == libc::CLD_EXITED && status == SSH_FAILURE_EXIT_CODE;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(SSH_EXIT_POLL_INTERVAL);
    }
}

#[cfg(not(target_os = "linux"))]
fn lost_connection(_pid: u32) -> bool {
    false
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn the_readiness_marker_names_the_clients_terminal_once_it_has_arrived_whole() {
        assert!(ready_marker(b"banner").unwrap().is_none());
        assert!(
            ready_marker(b"banner\x1emimux-ssh-ready /dev/pt")
                .unwrap()
                .is_none(),
            "the marker's end has not arrived"
        );
        let preamble = b"banner\x1emimux-ssh-ready /dev/pts/7\x1fattached";
        let (client, output_start) = ready_marker(preamble).unwrap().unwrap();
        assert_eq!(client, RemoteClientTty::parse(b"/dev/pts/7"));
        assert!(client.is_some());
        assert_eq!(&preamble[output_start..], b"attached");

        let (client, output_start) = ready_marker(b"\x1emimux-ssh-ready\x1f").unwrap().unwrap();
        assert_eq!((client, output_start), (None, 17));
    }

    #[test]
    fn an_unterminated_readiness_marker_fails_the_attachment() {
        let mut preamble = b"\x1emimux-ssh-ready /dev/".to_vec();
        preamble.extend([b'p'; RemoteClientTty::BYTES_MAX]);
        assert!(ready_marker(&preamble).is_err());
    }
}
