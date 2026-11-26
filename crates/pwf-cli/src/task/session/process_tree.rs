//! Stops a child process together with everything it started.

use std::time::Duration;

/// Between TERM and KILL, long enough for a process to clean up after itself.
pub(super) const TERMINATION_GRACE: Duration = Duration::from_secs(5);
/// How long reading goes on after a child exits, for a process it left behind that still holds its
/// output, such as a background job a Git hook started.
const OUTPUT_DRAIN_AFTER_EXIT_MAX: Duration = Duration::from_millis(500);

/// Waits for `child` while reading its piped output, which ends once it exits and either its
/// pipes close or [`OUTPUT_DRAIN_AFTER_EXIT_MAX`] passes.
pub(super) async fn wait_with_output(
    child: &mut tokio::process::Child,
) -> std::io::Result<std::process::Output> {
    let (stdout_pipe, stderr_pipe) = (child.stdout.take(), child.stderr.take());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let status = {
        let mut reading = std::pin::pin!(async {
            tokio::try_join!(
                read_into(stdout_pipe, &mut stdout),
                read_into(stderr_pipe, &mut stderr),
            )
            .map(drop)
        });
        tokio::select! {
            status = child.wait() => {
                if let Ok(read) =
                    tokio::time::timeout(OUTPUT_DRAIN_AFTER_EXIT_MAX, &mut reading).await
                {
                    read?;
                }
                status?
            }
            read = &mut reading => {
                read?;
                child.wait().await?
            }
        }
    };
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Appends as it reads, so what arrived stays in `bytes` when reading stops early.
async fn read_into(
    pipe: Option<impl tokio::io::AsyncRead + Unpin>,
    bytes: &mut Vec<u8>,
) -> std::io::Result<()> {
    use tokio::io::AsyncReadExt as _;

    let Some(mut pipe) = pipe else {
        return Ok(());
    };
    let mut chunk = vec![0; 8 * 1024];
    loop {
        match pipe.read(&mut chunk).await? {
            0 => return Ok(()),
            read => bytes.extend_from_slice(&chunk[..read]),
        }
    }
}

/// Makes `command` lead a new process group, which is how [`terminate`] reaches what it starts.
#[cfg(unix)]
pub(super) fn lead_process_group(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;

    command.process_group(0);
}

/// Windows needs no group: `taskkill /T` walks the process tree.
#[cfg(not(unix))]
pub(super) fn lead_process_group(_command: &mut std::process::Command) {}

/// Terminates the group of a child started through [`lead_process_group`] and reaps the child.
#[cfg(unix)]
pub(super) async fn terminate(
    child: &mut tokio::process::Child,
    process_id: Option<u32>,
    grace: Duration,
) {
    const POLL_INTERVAL: Duration = Duration::from_millis(50);

    if let Some(group) = process_id.and_then(|id| libc::pid_t::try_from(id).ok()) {
        signal_process_group(group, libc::SIGTERM);
        let deadline = tokio::time::Instant::now() + grace;
        while tokio::time::Instant::now() < deadline && signal_process_group(group, 0) {
            // An unreaped leader keeps its group alive.
            let _ = child.try_wait();
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        signal_process_group(group, libc::SIGKILL);
    }
    let _ = child.wait().await;
}

/// Returns whether the group exists; signal 0 only checks that.
#[cfg(unix)]
fn signal_process_group(group: libc::pid_t, signal: libc::c_int) -> bool {
    // SAFETY: `kill` takes plain integers and accesses no memory. A negative ID names a group.
    unsafe { libc::kill(-group, signal) == 0 }
}

/// Windows has no TERM for a console process tree, so this kills it at once.
#[cfg(not(unix))]
pub(super) async fn terminate(
    child: &mut tokio::process::Child,
    process_id: Option<u32>,
    _grace: Duration,
) {
    if let Some(process_id) = process_id {
        let _ = tokio::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &process_id.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
    }
    let _ = child.kill().await;
}
