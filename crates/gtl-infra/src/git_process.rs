//! Private fallback for Git operations not covered by the adopted `gix` facade.

use std::{
    cell::RefCell,
    io::Read as _,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use anyhow::Context;

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const STATUS_OUTPUT_BYTES_MAX: u64 = 128 * 1024;
/// Output a process started under a deadline may print, enough for numstat over a large diff.
const DEADLINE_OUTPUT_BYTES_MAX: u64 = 64 * 1024 * 1024;
/// How long a thread waiting on a process sleeps before it looks again at what cannot wake it: the
/// cancellation flag and, for output kept in files, how much the process has printed.
const STOP_CHECK_INTERVAL: Duration = Duration::from_millis(20);
/// How long a wait for an exit sleeps between looks where nothing reports the exit.
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(2);
const EXIT_CHECK_DELAY_MIN: Duration = Duration::from_micros(20);
const EXIT_CHECK_DELAY_MAX: Duration = Duration::from_millis(5);
const STOPPED_MESSAGE: &str = "Git command cancelled, timed out, or exceeded its output limit; check repository status before retrying";

thread_local! {
    static PROCESS_LIMIT: RefCell<Option<ProcessLimit>> = const { RefCell::new(None) };
}

/// When the Git processes a thread starts must stop.
#[derive(Clone)]
struct ProcessLimit {
    deadline: Instant,
    cancellation: Option<Arc<AtomicBool>>,
    output_bytes_max: Option<u64>,
}

impl ProcessLimit {
    fn ensure_open(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            Instant::now() < self.deadline
                && !self
                    .cancellation
                    .as_ref()
                    .is_some_and(|cancellation| cancellation.load(Ordering::Relaxed)),
            STOPPED_MESSAGE
        );
        Ok(())
    }

    fn narrowed_by(self, inner: Self) -> Self {
        Self {
            deadline: self.deadline.min(inner.deadline),
            cancellation: inner.cancellation.or(self.cancellation),
            output_bytes_max: match (self.output_bytes_max, inner.output_bytes_max) {
                (Some(outer), Some(inner)) => Some(outer.min(inner)),
                (outer, inner) => outer.or(inner),
            },
        }
    }

    fn next_check(&self) -> Duration {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if self.cancellation.is_some() {
            remaining.min(STOP_CHECK_INTERVAL)
        } else {
            remaining
        }
    }
}

fn with_process_limit<T>(limit: ProcessLimit, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<ProcessLimit>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PROCESS_LIMIT.set(self.0.take());
        }
    }
    let previous = PROCESS_LIMIT.take();
    let narrowed = match previous.clone() {
        Some(previous) => previous.narrowed_by(limit),
        None => limit,
    };
    let _restore = Restore(previous);
    PROCESS_LIMIT.set(Some(narrowed));
    work()
}

/// Runs `work` with every Git process it starts on this thread killed once `deadline` passes,
/// or an earlier deadline an enclosing call set, or once it prints more than an overview needs.
pub fn with_deadline<T>(deadline: Instant, work: impl FnOnce() -> T) -> T {
    with_process_limit(
        ProcessLimit {
            deadline,
            cancellation: None,
            output_bytes_max: Some(DEADLINE_OUTPUT_BYTES_MAX),
        },
        work,
    )
}

/// Runs `work` with every Git process it starts on this thread killed once `deadline` passes or
/// `cancellation` is set, whatever it has printed: a discarded comparison's output is not bound by
/// what the read returns, so callers bound what they retain instead.
pub fn with_read_deadline<T>(
    deadline: Instant,
    cancellation: Arc<AtomicBool>,
    work: impl FnOnce() -> T,
) -> T {
    with_process_limit(
        ProcessLimit {
            deadline,
            cancellation: Some(cancellation),
            output_bytes_max: None,
        },
        work,
    )
}

#[derive(Debug)]
pub(crate) struct GitProcessOutput {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) exit_code: i32,
}

impl GitProcessOutput {
    pub(crate) fn success(&self) -> bool {
        self.exit_code == 0
    }

    pub(crate) fn diagnostic(&self) -> &str {
        let stderr = self.stderr.trim();
        if stderr.is_empty() {
            self.stdout.trim()
        } else {
            stderr
        }
    }

    pub(crate) fn error_line(&self) -> String {
        last_non_empty_line(self.diagnostic()).map_or_else(
            || format!("git command failed (exit {})", self.exit_code),
            str::to_string,
        )
    }

    pub(crate) fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

pub(crate) fn run(repo_path: &Path, args: &[&str]) -> anyhow::Result<GitProcessOutput> {
    run_with_index(repo_path, args, None)
}

pub(crate) fn command() -> Command {
    let mut command = Command::new("git");
    command.stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

pub(crate) fn run_with_index(
    repo_path: &Path,
    args: &[&str],
    index: Option<&Path>,
) -> anyhow::Result<GitProcessOutput> {
    let mut command = command();
    command.arg("-C").arg(repo_path).args(args);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    if let Some(cancellation) = crate::git_client::status_context::cancellation() {
        return run_timed_command(
            command,
            &cancellation,
            STATUS_TIMEOUT,
            STATUS_OUTPUT_BYTES_MAX,
        );
    }
    gtl_stage_trace::mark!("git.start", &args.join(" "));
    let output = capture(command)
        .with_context(|| format!("failed to run git in {}", repo_path.display()))?;
    gtl_stage_trace::mark!("git.end", &output.stdout.len().to_string());

    Ok(GitProcessOutput {
        stdout: String::from_utf8(output.stdout).context("git stdout was not valid UTF-8")?,
        stderr: String::from_utf8_lossy_owned(output.stderr),
        exit_code: output.exit_code,
    })
}

/// The standard output of a Git command that exits successfully, as bytes.
pub(crate) fn run_for_bytes(repo_path: &Path, args: &[&str]) -> anyhow::Result<Option<Vec<u8>>> {
    let mut command = command();
    command.arg("-C").arg(repo_path).args(args);
    let output = capture(command)?;
    Ok((output.exit_code == 0).then_some(output.stdout))
}

struct CapturedOutput {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit_code: i32,
}

fn capture(mut command: Command) -> anyhow::Result<CapturedOutput> {
    if let Some(limit) = PROCESS_LIMIT.with_borrow(Clone::clone) {
        return run_limited(command, &limit);
    }
    let output = command.output()?;
    Ok(CapturedOutput {
        stdout: output.stdout,
        stderr: output.stderr,
        exit_code: output.status.code().unwrap_or(1),
    })
}

/// Reads through pipes rather than the status path's temporary files, so a read costs what an
/// unlimited `Command::output` costs in memory and disk, and waits on its output without a sleep.
fn run_limited(mut command: Command, limit: &ProcessLimit) -> anyhow::Result<CapturedOutput> {
    limit.ensure_open()?;
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    let output = read_until_exit(&mut child, limit);
    if output.is_err() {
        kill_with_descendants(&mut child);
        // Blocks only on a process that SIGKILL cannot end yet, which is still doing its work.
        let _ = child.wait();
    }
    output
}

fn read_until_exit(child: &mut Child, limit: &ProcessLimit) -> anyhow::Result<CapturedOutput> {
    let (sender, receiver) = mpsc::channel();
    let stdout = child.stdout.take().context("git stdout was not piped")?;
    let stderr = child.stderr.take().context("git stderr was not piped")?;
    spawn_output_reader(stdout, OutputStream::Stdout, sender.clone(), limit)?;
    spawn_output_reader(stderr, OutputStream::Stderr, sender, limit)?;
    let (mut stdout, mut stderr) = (None, None);
    while stdout.is_none() || stderr.is_none() {
        match receiver.recv_timeout(limit.next_check()) {
            Ok((stream, bytes)) => {
                let bytes: Vec<u8> = bytes?;
                anyhow::ensure!(
                    limit
                        .output_bytes_max
                        .is_none_or(|bytes_max| bytes.len() as u64 <= bytes_max),
                    STOPPED_MESSAGE
                );
                match stream {
                    OutputStream::Stdout => stdout = Some(bytes),
                    OutputStream::Stderr => stderr = Some(bytes),
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => limit.ensure_open()?,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                anyhow::bail!("Git output reader stopped before its output ended")
            }
        }
    }
    let exit = wait_for_exit(child, limit)?;
    Ok(CapturedOutput {
        stdout: stdout.unwrap_or_default(),
        stderr: stderr.unwrap_or_default(),
        exit_code: exit.code().unwrap_or(1),
    })
}

#[derive(Clone, Copy)]
enum OutputStream {
    Stdout,
    Stderr,
}

/// A descendant that left the process group can keep a pipe open past the kill, so the caller
/// never joins a reader: one stuck on that pipe ends with it.
fn spawn_output_reader(
    pipe: impl std::io::Read + Send + 'static,
    stream: OutputStream,
    sender: mpsc::Sender<(OutputStream, std::io::Result<Vec<u8>>)>,
    limit: &ProcessLimit,
) -> anyhow::Result<()> {
    let read_bytes_max = limit
        .output_bytes_max
        .map_or(u64::MAX, |bytes_max| bytes_max.saturating_add(1));
    std::thread::Builder::new()
        .name("git-output".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let read = pipe.take(read_bytes_max).read_to_end(&mut bytes);
            let _ = sender.send((stream, read.map(|_| bytes)));
        })
        .context("starting a Git output reader")?;
    Ok(())
}

/// A process that closed its output is about to exit, so the first checks come quickly.
fn wait_for_exit(
    child: &mut Child,
    limit: &ProcessLimit,
) -> anyhow::Result<std::process::ExitStatus> {
    let mut delay = EXIT_CHECK_DELAY_MIN;
    loop {
        if let Some(exit) = child.try_wait()? {
            return Ok(exit);
        }
        limit.ensure_open()?;
        std::thread::sleep(delay);
        delay = (delay * 2).min(EXIT_CHECK_DELAY_MAX);
    }
}

/// Filters, textconv helpers, and transports run below Git and would outlive it otherwise.
fn kill_with_descendants(child: &mut Child) {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if let Ok(process_group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: `killpg` only sends a signal. The child leads this group and is not reaped yet,
        // so its ID cannot have been reused.
        unsafe { libc::killpg(process_group, libc::SIGKILL) };
    }
    let _ = child.kill();
}

pub(crate) fn run_bounded(
    repo: &Path,
    args: &[&str],
    timeout: Duration,
) -> anyhow::Result<GitProcessOutput> {
    let mut command = command();
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());
    run_timed_command(
        command,
        &AtomicBool::new(false),
        timeout,
        STATUS_OUTPUT_BYTES_MAX,
    )
}

/// Runs Git with nothing to answer a prompt: neither Git's own nor SSH's, which would otherwise
/// open an askpass window on the owner's display from a background job.
pub(crate) fn run_unattended(
    repo: &Path,
    args: &[&str],
    timeout: Duration,
) -> anyhow::Result<GitProcessOutput> {
    let mut command = command();
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(std::process::Stdio::null());
    run_timed_command(
        command,
        &AtomicBool::new(false),
        timeout,
        STATUS_OUTPUT_BYTES_MAX,
    )
}

/// Runs Git as [`run_unattended`] does, but waiting on its output through pipes without polling.
pub(crate) fn run_unattended_until(
    repo: &Path,
    args: &[&str],
    timeout: Duration,
) -> anyhow::Result<GitProcessOutput> {
    let mut command = command();
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never");
    run_program(command, timeout)
}

/// Runs `command`, Git or another program, with nothing on its standard input, killing it and
/// the processes it started once `timeout` passes.
pub(crate) fn run_program(
    mut command: Command,
    timeout: Duration,
) -> anyhow::Result<GitProcessOutput> {
    command.stdin(Stdio::null());
    let program = command.get_program().to_string_lossy().into_owned();
    let output = with_deadline(Instant::now() + timeout, || capture(command))
        .with_context(|| format!("running {program}"))?;
    Ok(GitProcessOutput {
        stdout: String::from_utf8(output.stdout)
            .with_context(|| format!("{program}'s output was not valid UTF-8"))?,
        stderr: String::from_utf8_lossy_owned(output.stderr),
        exit_code: output.exit_code,
    })
}

/// A child's exit as something a thread can sleep on. Linux reports the exit through a process
/// descriptor, so the thread sleeps until then; elsewhere, or when Linux gives no descriptor, the
/// thread looks again every [`EXIT_POLL_INTERVAL`].
struct ChildExit {
    #[cfg(target_os = "linux")]
    descriptor: Option<std::os::fd::OwnedFd>,
}

impl ChildExit {
    /// `child` must not have been waited for yet, so that its process ID still names it.
    fn new(child: &Child) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = child;
        Self {
            #[cfg(target_os = "linux")]
            descriptor: exit_descriptor(child),
        }
    }

    /// Returns once the child has exited or `timeout` has passed, and possibly sooner, so callers
    /// check for the exit afterwards.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            clippy::unused_self,
            reason = "only Linux has a descriptor that reports the exit"
        )
    )]
    fn wait(&self, timeout: Duration) {
        #[cfg(target_os = "linux")]
        if let Some(descriptor) = &self.descriptor {
            use std::os::fd::AsRawFd as _;
            let mut exit = libc::pollfd {
                fd: descriptor.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // Rounded up, so a wait shorter than a millisecond does not return at once.
            let timeout_ms = libc::c_int::try_from(timeout.as_micros().div_ceil(1000))
                .unwrap_or(libc::c_int::MAX);
            // SAFETY: `exit` is one valid `pollfd` that lives through the call.
            if unsafe { libc::poll(&raw mut exit, 1, timeout_ms) } >= 0 {
                return;
            }
        }
        std::thread::sleep(timeout.min(EXIT_POLL_INTERVAL));
    }
}

/// A descriptor that becomes readable once `child` exits, or none when the kernel refuses one.
#[cfg(target_os = "linux")]
fn exit_descriptor(child: &Child) -> Option<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd as _;
    let process = libc::pid_t::try_from(child.id()).ok()?;
    // SAFETY: `pidfd_open` reads its two integer arguments and returns a new descriptor or -1.
    let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, process, 0_u32) };
    let descriptor = std::os::fd::RawFd::try_from(descriptor)
        .ok()
        .filter(|descriptor| *descriptor >= 0)?;
    // SAFETY: the call just returned this descriptor, which nothing else owns.
    Some(unsafe { std::os::fd::OwnedFd::from_raw_fd(descriptor) })
}

/// Kills the command and the processes it started, such as SSH transports and hooks, once it is
/// cancelled, outlives `timeout`, or prints more than `output_bytes_max`.
fn run_timed_command(
    mut command: Command,
    cancellation: &AtomicBool,
    timeout: Duration,
    output_bytes_max: u64,
) -> anyhow::Result<GitProcessOutput> {
    use std::io::Seek as _;
    anyhow::ensure!(!cancellation.load(Ordering::Relaxed), "status cancelled");
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::from(stderr.try_clone()?))
        .spawn()?;
    let started = Instant::now();
    let child_exit = ChildExit::new(&child);
    let exit = loop {
        if cancellation.load(Ordering::Relaxed)
            || started.elapsed() > timeout
            || stdout
                .metadata()
                .map_or(true, |metadata| metadata.len() > output_bytes_max)
            || stderr
                .metadata()
                .map_or(true, |metadata| metadata.len() > output_bytes_max)
        {
            kill_with_descendants(&mut child);
            let _ = child.wait();
            anyhow::bail!(STOPPED_MESSAGE);
        }
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None) => child_exit.wait(
                timeout
                    .saturating_sub(started.elapsed())
                    .min(STOP_CHECK_INTERVAL),
            ),
            Err(error) => {
                kill_with_descendants(&mut child);
                let _ = child.wait();
                return Err(error.into());
            }
        }
    };
    let read = |file: &mut std::fs::File| -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(
            file.metadata()?.len() <= output_bytes_max,
            "Git command output exceeds its limit"
        );
        file.rewind()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    Ok(GitProcessOutput {
        stdout: String::from_utf8(read(&mut stdout)?).context("git stdout was not valid UTF-8")?,
        stderr: String::from_utf8_lossy_owned(read(&mut stderr)?),
        exit_code: exit.code().unwrap_or(1),
    })
}

fn last_non_empty_line(output: &str) -> Option<&str> {
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };

    use super::{run, with_deadline, with_read_deadline};

    #[test]
    fn a_deadline_kills_a_hung_git_process_and_the_earlier_deadline_wins() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let version = with_deadline(Instant::now() + Duration::from_secs(30), || {
            run(directory.path(), &["--version"])
        })?;
        assert!(version.success(), "{}", version.diagnostic());

        let started = Instant::now();
        let hung = with_deadline(started + Duration::from_secs(30), || {
            with_deadline(started + Duration::from_millis(200), || {
                run(directory.path(), &["-c", "alias.hang=!sleep 5", "hang"])
            })
        });
        assert!(hung.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "{:?}",
            started.elapsed()
        );
        Ok(())
    }

    fn no_cancellation() -> Arc<AtomicBool> {
        Arc::default()
    }

    #[test]
    fn a_read_deadline_keeps_output_past_the_overview_cap_that_with_deadline_rejects()
    -> anyhow::Result<()> {
        const OUTPUT_BYTES: usize = 70 * 1024 * 1024;
        let directory = tempfile::tempdir()?;
        let print = format!("alias.print=!yes 0123456789 | head -c {OUTPUT_BYTES}");
        let args = ["-c", print.as_str(), "print"];
        let deadline = Instant::now() + Duration::from_secs(120);

        let read =
            with_read_deadline(deadline, no_cancellation(), || run(directory.path(), &args))?;
        assert!(read.success(), "{}", read.diagnostic());
        assert_eq!(read.stdout.len(), OUTPUT_BYTES);

        assert!(with_deadline(deadline, || run(directory.path(), &args)).is_err());
        Ok(())
    }

    #[test]
    fn cancellation_stops_a_running_git_process_and_refuses_the_next() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let cancellation = no_cancellation();
        let canceller = {
            let cancellation = cancellation.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                cancellation.store(true, Ordering::Relaxed);
            })
        };
        let started = Instant::now();
        let deadline = started + Duration::from_secs(120);

        let hung = with_read_deadline(deadline, cancellation.clone(), || {
            run(directory.path(), &["-c", "alias.hang=!sleep 20", "hang"])
        });

        let elapsed = started.elapsed();
        canceller
            .join()
            .map_err(|_| anyhow::anyhow!("canceller panicked"))?;
        assert!(hung.is_err());
        assert!(elapsed < Duration::from_secs(15), "{elapsed:?}");
        let next = with_read_deadline(deadline, cancellation, || {
            run(directory.path(), &["--version"])
        });
        assert!(next.is_err());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    mod linux {
        use std::{
            path::Path,
            time::{Duration, Instant},
        };

        use anyhow::Context as _;

        use super::{no_cancellation, run, with_read_deadline};
        use crate::git_process::{ChildExit, run_unattended};

        fn recorded_process_id(path: &Path) -> anyhow::Result<libc::pid_t> {
            Ok(std::fs::read_to_string(path)?.trim().parse()?)
        }

        fn process_is_running(process_id: libc::pid_t) -> bool {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{process_id}/stat")) else {
                return false;
            };
            // The state follows the parenthesized command name; an exited orphan awaits init.
            stat.rsplit(')')
                .next()
                .is_some_and(|fields| !fields.trim_start().starts_with(['Z', 'X']))
        }

        #[test]
        fn a_read_deadline_kills_the_descendants_of_a_hung_git_process() -> anyhow::Result<()> {
            let directory = tempfile::tempdir()?;
            let recorded = directory.path().join("descendant");
            let alias = format!(
                "alias.hang=!echo $$ > '{}'; exec sleep 20",
                recorded.display()
            );

            let hung = with_read_deadline(
                Instant::now() + Duration::from_secs(2),
                no_cancellation(),
                || run(directory.path(), &["-c", alias.as_str(), "hang"]),
            );

            assert!(hung.is_err());
            let descendant = recorded_process_id(&recorded)?;
            let bound = Instant::now() + Duration::from_secs(10);
            while process_is_running(descendant) && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!process_is_running(descendant));
            Ok(())
        }

        #[test]
        fn a_timed_out_unattended_git_process_takes_its_descendants_with_it() -> anyhow::Result<()>
        {
            let directory = tempfile::tempdir()?;
            let recorded = directory.path().join("descendant");
            let alias = format!(
                "alias.hang=!echo $$ > '{}'; exec sleep 20",
                recorded.display()
            );

            let hung = run_unattended(
                directory.path(),
                &["-c", alias.as_str(), "hang"],
                Duration::from_secs(2),
            );

            assert!(hung.is_err());
            let descendant = recorded_process_id(&recorded)?;
            let bound = Instant::now() + Duration::from_secs(10);
            while process_is_running(descendant) && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!process_is_running(descendant));
            Ok(())
        }

        /// How often the calling thread has gone to sleep and been woken.
        fn thread_wake_up_count() -> anyhow::Result<u64> {
            std::fs::read_to_string("/proc/thread-self/status")?
                .lines()
                .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
                .context("the thread's status has no context switch count")?
                .trim()
                .parse()
                .context("the thread's context switch count is not a number")
        }

        #[test]
        fn a_wait_for_a_childs_exit_ends_when_the_child_exits() -> anyhow::Result<()> {
            let mut child = std::process::Command::new("sleep").arg("0.2").spawn()?;

            ChildExit::new(&child).wait(Duration::from_secs(30));

            assert!(child.try_wait()?.is_some());
            Ok(())
        }

        #[test]
        fn waiting_for_an_unattended_git_process_wakes_the_thread_no_more_than_its_checks_need()
        -> anyhow::Result<()> {
            let directory = tempfile::tempdir()?;
            let woken_before = thread_wake_up_count()?;
            let started = Instant::now();

            let slept = run_unattended(
                directory.path(),
                &["-c", "alias.wait=!sleep 0.6", "wait"],
                Duration::from_secs(30),
            )?;

            let elapsed = started.elapsed();
            let wake_ups = thread_wake_up_count()? - woken_before;
            assert!(slept.success(), "{}", slept.diagnostic());
            // Twice what a look every 20 ms needs, and a fifth of what one every 2 ms takes.
            let wake_ups_max = elapsed.as_millis() / 10 + 20;
            assert!(
                u128::from(wake_ups) <= wake_ups_max,
                "{wake_ups} wake-ups in {elapsed:?}"
            );
            Ok(())
        }

        #[test]
        fn a_descendant_outside_the_process_group_cannot_hold_a_read_past_its_deadline()
        -> anyhow::Result<()> {
            let directory = tempfile::tempdir()?;
            let recorded = directory.path().join("escaped");
            let script = directory.path().join("escape.sh");
            std::fs::write(
                &script,
                format!("echo $$ > '{}'\nexec sleep 20\n", recorded.display()),
            )?;
            let escape = format!("alias.escape=!setsid sh '{}' &", script.display());
            let started = Instant::now();

            let held =
                with_read_deadline(started + Duration::from_secs(1), no_cancellation(), || {
                    run(directory.path(), &["-c", escape.as_str(), "escape"])
                });
            let elapsed = started.elapsed();

            let bound = Instant::now() + Duration::from_secs(10);
            while !recorded.exists() && Instant::now() < bound {
                std::thread::sleep(Duration::from_millis(20));
            }
            // SAFETY: `kill` only sends a signal to the process this test started.
            unsafe { libc::kill(recorded_process_id(&recorded)?, libc::SIGKILL) };
            assert!(elapsed < Duration::from_secs(15), "{elapsed:?}");
            assert!(held.is_err());
            Ok(())
        }
    }
}
