//! Runs a session worktree's setup command on this host and reports its progress to the server.
//!
//! The agent replaces the `pwf session` process, so a detached `pwf` supervises the command. The
//! supervisor's standard output and error are the setup's log, including its own failures.

use std::{
    fs, io,
    path::Path,
    process::{ExitStatus, Stdio},
    time::Duration,
};

use anyhow::Context as _;
use clap::Args;
use pwf_client::{
    PwfClient,
    pb::{self, report_session_setup_finished_request::Outcome},
    task::TaskClient,
};
use pwf_models::session::{SESSION_SETUP_DURATION_MAX, SessionTaskIds, WorktreeSetupCommand};

use super::process_tree;
use crate::command::SESSION_SETUP_COMMAND;

/// Supervises one session worktree's setup command; `pwf session` starts it detached.
///
/// Values are parsed after clap so that a bad one still reaches the finish report. Only a
/// mismatched flag exits early, into the log; the server then reports the setup as abandoned.
#[derive(Args, Debug)]
pub struct Arguments {
    #[arg(long = "tasks", value_name = "IDS", value_delimiter = ',')]
    task_ids: Vec<String>,
    #[arg(long)]
    setup_id: String,
    #[arg(long)]
    directory: std::path::PathBuf,
    #[arg(long)]
    command: String,
    /// Held for as long as the supervisor runs, which outlasts the server's record of this setup.
    #[arg(long)]
    lock: std::path::PathBuf,
    /// Overrides the setup duration limit so tests need not wait for it.
    #[arg(long, hide = true)]
    duration_max_ms: Option<u64>,
    /// Overrides the termination grace period so tests need not wait for it.
    #[arg(long, hide = true)]
    termination_grace_ms: Option<u64>,
}

/// Starts the setup command, warning instead of failing: the server has already dispatched, so
/// nothing here may keep the agent from launching.
pub(super) async fn start_best_effort(
    client: &TaskClient,
    task_ids: &SessionTaskIds,
    directory: &Path,
    command: &str,
) {
    match start(client, task_ids, directory, command).await {
        Ok(SetupStart::Supervised) => {}
        Ok(SetupStart::AlreadyRunning { log_path }) => eprintln!(
            "warning: the worktree setup command is already running; not starting another (log: {log_path})"
        ),
        Err(error) => eprintln!("warning: the worktree setup command did not start: {error:#}"),
    }
}

enum SetupStart {
    Supervised,
    AlreadyRunning { log_path: String },
}

/// Records the setup as running, then leaves it to a detached supervisor so it outlives this
/// process when the agent replaces it.
async fn start(
    client: &TaskClient,
    task_ids: &SessionTaskIds,
    directory: &Path,
    command: &str,
) -> anyhow::Result<SetupStart> {
    let log_directory = pwf_client::config::session_setup_log_directory();
    let log_path = log_directory.join(format!("{}.log", task_ids.branch()));
    let lock_path = log_directory.join(format!("{}.lock", task_ids.branch()));
    if a_supervisor_holds(&lock_path) {
        return Ok(SetupStart::AlreadyRunning {
            log_path: log_path.to_string_lossy().into_owned(),
        });
    }
    let task_ids = task_ids.iter().map(ToString::to_string).collect::<Vec<_>>();
    let started = client
        .report_session_setup_started(pb::ReportSessionSetupStartedRequest {
            task_ids: task_ids.clone(),
            log_path: log_path.to_string_lossy().into_owned(),
        })
        .await
        .map_err(crate::rpc_error)?;
    let setup_id = match started.outcome {
        Some(pb::report_session_setup_started_response::Outcome::Started(started)) => {
            started.setup_id
        }
        Some(pb::report_session_setup_started_response::Outcome::AlreadyRunning(running)) => {
            return Ok(SetupStart::AlreadyRunning {
                log_path: running.log_path,
            });
        }
        None => anyhow::bail!("pwf-server did not say whether the setup may start"),
    };
    let supervisor = open_log(&log_path)
        .and_then(|log| {
            supervisor_command(&task_ids, &setup_id, directory, command, &lock_path, &log)
        })
        .and_then(|mut supervisor| spawn_detached(&mut supervisor));
    let Err(error) = supervisor else {
        return Ok(SetupStart::Supervised);
    };
    // The server shows this setup running, and no supervisor exists to say otherwise.
    let error = anyhow::Error::new(error).context("starting the setup supervisor");
    let reported = client
        .report_session_setup_finished(pb::ReportSessionSetupFinishedRequest {
            task_ids,
            setup_id,
            outcome: Some(Outcome::Failed(pb::SessionSetupFailed { exit_code: None })),
        })
        .await;
    Err(match reported {
        Ok(()) => error,
        Err(report_error) => {
            error.context(format!("the server still shows it running: {report_error}"))
        }
    })
}

/// Sees a setup that outlived the server's record of it, which a restart loses. Anything but a held
/// lock means no: an unusable state directory fails, and is reported, when the log opens.
fn a_supervisor_holds(lock_path: &Path) -> bool {
    fs::OpenOptions::new()
        .write(true)
        .open(lock_path)
        .is_ok_and(|lock| matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

/// Takes the lock a running setup holds. `std` opens files close-on-exec, so the setup command does
/// not inherit it and it ends with the supervisor even when the command leaves children behind.
fn hold_setup_lock(lock_path: &Path) -> anyhow::Result<fs::File> {
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .with_context(|| format!("opening {}", lock_path.display()))?;
    match lock.try_lock() {
        Ok(()) => Ok(lock),
        Err(fs::TryLockError::WouldBlock) => {
            anyhow::bail!("another setup command is already running in this worktree")
        }
        Err(fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("locking {}", lock_path.display()))
        }
    }
}

/// Truncates only here, after the server allowed this setup, so a running setup keeps its log. The
/// returned handle appends, keeping later writes from overwriting the setup's own output.
fn open_log(log_path: &Path) -> io::Result<fs::File> {
    if let Some(directory) = log_path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::File::create(log_path)?;
    fs::OpenOptions::new().append(true).open(log_path)
}

fn supervisor_command(
    task_ids: &[String],
    setup_id: &str,
    directory: &Path,
    command: &str,
    lock_path: &Path,
    log: &fs::File,
) -> io::Result<std::process::Command> {
    let mut supervisor = std::process::Command::new(std::env::current_exe()?);
    // Its arguments are absolute, and it should not keep the caller's directory or mount busy.
    #[cfg(unix)]
    supervisor.current_dir("/");
    supervisor
        .arg(SESSION_SETUP_COMMAND.name())
        .arg("--tasks")
        .arg(task_ids.join(","))
        .arg("--setup-id")
        .arg(setup_id)
        .arg("--directory")
        .arg(directory)
        .arg("--command")
        .arg(command)
        .arg("--lock")
        .arg(lock_path)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?);
    Ok(supervisor)
}

/// Starts `command` as an orphan in its own session, so that neither the agent replacing this
/// process nor a closed terminal stops it, and it never stays a zombie under the agent. It keeps no
/// descriptor this process inherited, so a caller's pipe does not stay open until it ends. Exec
/// errors still surface here through the pipe `std` keeps open until the exec.
#[cfg(unix)]
fn spawn_detached(command: &mut std::process::Command) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;

    // SAFETY: the hook only makes the async-signal-safe `fork`, `_exit`, `setsid`,
    // `close_range`, `sysconf`, and `fcntl` calls, and reading errno. It touches no shared state
    // and does not allocate.
    unsafe {
        command.pre_exec(|| {
            match libc::fork() {
                -1 => return Err(io::Error::last_os_error()),
                0 => {}
                _ => libc::_exit(0),
            }
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            mark_descriptors_close_on_exec();
            Ok(())
        });
    }
    command.spawn()?.wait().map(drop)
}

/// Marks descriptors above standard error rather than closing them: `std`'s pipe for reporting an
/// exec failure is one of them, and it must stay open until the exec.
///
/// # Safety
///
/// Runs between `fork` and `exec`, so it may only make async-signal-safe calls.
#[cfg(unix)]
unsafe fn mark_descriptors_close_on_exec() {
    /// Keeps the fallback bounded where the limit is unset or absurdly high.
    const DESCRIPTOR_LIMIT_MAX: libc::c_int = 65_536;
    const FIRST_DESCRIPTOR: libc::c_int = 3;

    #[cfg(target_os = "linux")]
    // SAFETY: `close_range` takes plain integers, and its flag only sets close-on-exec.
    if unsafe {
        libc::syscall(
            libc::SYS_close_range,
            FIRST_DESCRIPTOR,
            libc::c_uint::MAX,
            libc::CLOSE_RANGE_CLOEXEC,
        )
    } == 0
    {
        return;
    }
    // SAFETY: `sysconf` takes a plain integer. A failure, like an unset limit, returns -1.
    let limit = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let limit = libc::c_int::try_from(limit).map_or(DESCRIPTOR_LIMIT_MAX, |limit| {
        if limit < FIRST_DESCRIPTOR {
            DESCRIPTOR_LIMIT_MAX
        } else {
            limit.min(DESCRIPTOR_LIMIT_MAX)
        }
    });
    for descriptor in FIRST_DESCRIPTOR..limit {
        // SAFETY: `fcntl` only reads and sets the flags of a descriptor, and fails on a closed one.
        unsafe {
            let flags = libc::fcntl(descriptor, libc::F_GETFD);
            if flags != -1 {
                libc::fcntl(descriptor, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

/// The CLI waits for the agent on Windows, so the supervisor can stay its unawaited child.
#[cfg(not(unix))]
fn spawn_detached(command: &mut std::process::Command) -> io::Result<()> {
    command.spawn().map(drop)
}

/// Runs the setup command with its output in the log, then always reports how it finished.
pub async fn supervise(arguments: Arguments) {
    let outcome = run(&arguments).await.unwrap_or_else(|error| {
        eprintln!("pwf: {error:#}");
        Outcome::Failed(pb::SessionSetupFailed { exit_code: None })
    });
    if let Err(error) = report_finished(arguments, outcome).await {
        eprintln!("pwf: could not report the setup result: {error:#}");
    }
}

async fn run(arguments: &Arguments) -> anyhow::Result<Outcome> {
    let _lock = hold_setup_lock(&arguments.lock)?;
    let command = arguments
        .command
        .parse::<WorktreeSetupCommand>()
        .map_err(|error| anyhow::anyhow!("invalid setup command: {error}"))?;
    let duration_max = arguments
        .duration_max_ms
        .map_or(SESSION_SETUP_DURATION_MAX, Duration::from_millis);
    let grace = arguments
        .termination_grace_ms
        .map_or(process_tree::TERMINATION_GRACE, Duration::from_millis);
    let mut child = tokio::process::Command::from(shell_command(&command))
        .current_dir(&arguments.directory)
        .stdin(Stdio::null())
        .spawn()
        .context("starting the setup command")?;
    let process_id = child.id();
    let Ok(status) = tokio::time::timeout(duration_max, child.wait()).await else {
        process_tree::terminate(&mut child, process_id, grace).await;
        anyhow::bail!("stopped the setup command after {duration_max:?}");
    };
    Ok(outcome(status.context("waiting for the setup command")?))
}

#[cfg(unix)]
fn shell_command(command: &WorktreeSetupCommand) -> std::process::Command {
    let mut shell = std::process::Command::new("sh");
    shell.arg("-c").arg(command.as_ref());
    process_tree::lead_process_group(&mut shell);
    shell
}

/// `/S` makes `cmd` strip only the outer quotes, and `raw_arg` keeps the quotes inside intact.
#[cfg(not(unix))]
fn shell_command(command: &WorktreeSetupCommand) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;

    let mut shell = std::process::Command::new("cmd");
    shell.raw_arg(format!("/S /C \"{}\"", command.as_ref()));
    process_tree::lead_process_group(&mut shell);
    shell
}

fn outcome(status: ExitStatus) -> Outcome {
    if status.success() {
        Outcome::Succeeded(pb::SessionSetupSucceeded {})
    } else {
        Outcome::Failed(pb::SessionSetupFailed {
            exit_code: status.code(),
        })
    }
}

async fn report_finished(arguments: Arguments, outcome: Outcome) -> anyhow::Result<()> {
    PwfClient::connect_local()
        .await?
        .task()
        .report_session_setup_finished(pb::ReportSessionSetupFinishedRequest {
            task_ids: arguments.task_ids,
            setup_id: arguments.setup_id,
            outcome: Some(outcome),
        })
        .await?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn an_exec_failure_surfaces_to_the_parent() {
        let directory = tempfile::TempDir::new().unwrap();
        let missing = directory.path().join("missing-program");

        let error = spawn_detached(&mut std::process::Command::new(missing)).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn the_supervisor_does_not_keep_the_callers_directory() {
        let directory = tempfile::TempDir::new().unwrap();
        let log = fs::File::create(directory.path().join("log")).unwrap();

        let supervisor = supervisor_command(
            &["FOO-0001".to_string()],
            "setup",
            directory.path(),
            "true",
            &directory.path().join("lock"),
            &log,
        )
        .unwrap();

        assert_eq!(supervisor.get_current_dir(), Some(Path::new("/")));
    }

    #[test]
    fn the_supervisor_does_not_keep_a_pipe_this_process_inherited() {
        let mut pipe = [0; 2];
        // SAFETY: `pipe` writes two descriptors into the array, leaving them inheritable like one
        // a shell passes to `pwf session ... | tee log`.
        assert_eq!(unsafe { libc::pipe(pipe.as_mut_ptr()) }, 0);
        let [read_end, write_end] = pipe;

        spawn_detached(
            std::process::Command::new("sleep")
                .arg("30")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        )
        .unwrap();

        // SAFETY: this test owns the descriptor and closes it once.
        assert_eq!(unsafe { libc::close(write_end) }, 0);
        let mut reader = libc::pollfd {
            fd: read_end,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poll` reads and writes the one valid entry it is given. Only the supervisor can
        // still hold the write end, so a hang up well before its 30 seconds means it does not.
        let ready = unsafe { libc::poll(&raw mut reader, 1, 20_000) };
        assert_eq!(ready, 1, "the supervisor kept the write end open");
        assert_ne!(reader.revents & libc::POLLHUP, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_supervisor_leads_its_own_session_and_is_not_a_child_of_its_starter() {
        let directory = tempfile::TempDir::new().unwrap();
        let stat = directory.path().join("stat");
        let published = directory.path().join("published");
        let script = format!(
            // The intermediate process may still be exiting when the shell starts.
            "sleep 0.2; cat /proc/$$/stat > '{stat}'; touch '{published}'",
            stat = stat.display(),
            published = published.display(),
        );

        spawn_detached(std::process::Command::new("sh").arg("-c").arg(script)).unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !published.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let stat = fs::read_to_string(stat).unwrap();
        let (pid, rest) = stat.split_once(' ').unwrap();
        let fields = rest
            .rsplit_once(") ")
            .unwrap()
            .1
            .split(' ')
            .collect::<Vec<_>>();
        let (parent, session) = (fields[1], fields[3]);
        assert_eq!(session, pid);
        assert_ne!(parent, std::process::id().to_string());
    }
}
