//! Runs the external programs a delivery uses, each bounded by a deadline.

use std::{
    io::Read,
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, bail};
use wait_timeout::ChildExt as _;

/// Bounds the output kept from one captured command; the rest is read and dropped.
const CAPTURED_OUTPUT_BYTES_MAX: u64 = 64 * 1024;
/// How long a command that exited near its deadline still has to close its output.
const OUTPUT_CLOSE_WAIT_MIN: Duration = Duration::from_secs(1);

/// How a streamed command ended.
pub(super) enum StreamedExit {
    Exited(ExitStatus),
    /// It outlasted its timeout and was killed.
    Stopped,
}

pub(super) struct CapturedOutput {
    pub(super) status: ExitStatus,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

impl CapturedOutput {
    /// The output of a command that succeeded, trimmed.
    pub(super) fn success_stdout(&self, operation: &str) -> anyhow::Result<&str> {
        if !self.status.success() {
            bail!("{}", exited_message(operation, self.status, &self.stderr));
        }
        Ok(self.stdout.trim())
    }

    pub(super) fn require_success(&self, operation: &str) -> anyhow::Result<()> {
        self.success_stdout(operation).map(drop)
    }
}

pub(super) fn exited_message(operation: &str, status: ExitStatus, stderr: &str) -> String {
    let stderr = stderr.trim();
    if stderr.is_empty() {
        format!("{operation} failed with {status}")
    } else {
        format!("{operation} failed with {status}: {stderr}")
    }
}

/// Runs `command` without input, capturing its output, and kills it at `timeout`.
pub(super) fn run_captured(
    mut command: Command,
    operation: &str,
    timeout: Duration,
) -> anyhow::Result<CapturedOutput> {
    let deadline = Instant::now() + timeout;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {operation}"))?;
    let stdout = read_in_background(child.stdout.take());
    let stderr = read_in_background(child.stderr.take());
    let Some(status) = wait_until(&mut child, operation, deadline)? else {
        bail!("{operation} did not finish in time and was stopped")
    };
    let collect = |output: mpsc::Receiver<Vec<u8>>| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        output
            .recv_timeout(remaining.max(OUTPUT_CLOSE_WAIT_MIN))
            .with_context(|| format!("{operation} kept its output open past its deadline"))
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    Ok(CapturedOutput {
        status,
        stdout: collect(stdout)?,
        stderr: collect(stderr)?,
    })
}

/// Runs `command` without input, its output going to this process's own, and kills it at
/// `timeout`.
pub(super) fn run_streamed(
    mut command: Command,
    operation: &str,
    timeout: Duration,
) -> anyhow::Result<StreamedExit> {
    let deadline = Instant::now() + timeout;
    let mut child = command
        .stdin(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {operation}"))?;
    Ok(wait_until(&mut child, operation, deadline)?
        .map_or(StreamedExit::Stopped, StreamedExit::Exited))
}

/// The child's status, or `None` once it outlasted `deadline` and was killed.
fn wait_until(
    child: &mut Child,
    operation: &str,
    deadline: Instant,
) -> anyhow::Result<Option<ExitStatus>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if let Some(status) = child
        .wait_timeout(remaining)
        .with_context(|| format!("waiting for {operation}"))?
    {
        return Ok(Some(status));
    }
    child
        .kill()
        .and_then(|()| child.wait().map(drop))
        .with_context(|| format!("stopping {operation}"))?;
    Ok(None)
}

fn read_in_background(source: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut source) = source {
            let _ = source
                .by_ref()
                .take(CAPTURED_OUTPUT_BYTES_MAX)
                .read_to_end(&mut kept);
            let _ = std::io::copy(&mut source, &mut std::io::sink());
        }
        let _ = sender.send(kept);
    });
    receiver
}

#[cfg(test)]
mod tests {
    use std::{
        process::Command,
        time::{Duration, Instant},
    };

    use super::{StreamedExit, run_streamed};

    #[test]
    fn a_streamed_command_past_its_timeout_is_stopped_rather_than_reported_as_exited() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let started = Instant::now();

        let exit = run_streamed(command, "sleep", Duration::from_millis(50)).unwrap();

        assert!(matches!(exit, StreamedExit::Stopped));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_streamed_command_within_its_timeout_reports_its_status() {
        let mut command = Command::new("sh");
        command.args(["-c", "exit 3"]);

        let exit = run_streamed(command, "sh", Duration::from_secs(30)).unwrap();

        assert!(matches!(exit, StreamedExit::Exited(status) if status.code() == Some(3)));
    }
}
