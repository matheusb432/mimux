//! Loom adapter: parse `loom projects list` TSV into the application's project capability.

mod output;

use std::{
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use mimux_application::ports::{ProjectClient, ProjectClientError};
use mimux_models::Project;

use self::output::OutputRead;

const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const OUTPUT_WAIT_TIMEOUT: Duration = Duration::from_millis(250);
const PROCESS_WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub struct LoomProjectClient {
    bin: String,
    wait_timeout: Duration,
}

impl LoomProjectClient {
    #[must_use]
    pub fn new(bin: impl Into<String>) -> Self {
        Self {
            bin: bin.into(),
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
        }
    }
}

impl ProjectClient for LoomProjectClient {
    fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        let mut child = Command::new(&self.bin)
            .args(["projects", "list"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| ProjectClientError::Unavailable {
                message: format!("starting loom: {error}"),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProjectClientError::Unavailable {
                message: stop_child(&mut child, "loom stdout pipe is unavailable"),
            })?;
        let output_reader =
            output::start(stdout).map_err(|error| ProjectClientError::Unavailable {
                message: stop_child(&mut child, format!("starting loom output reader: {error}")),
            })?;
        let (status, bytes) = wait_for_process(&mut child, &output_reader, self.wait_timeout)?;
        if !status.success() {
            return Err(ProjectClientError::Unavailable {
                message: format!("loom exited with {status}"),
            });
        }

        let bytes = bytes.map_or_else(|| wait_for_output(&output_reader), Ok)?;
        let output = String::from_utf8(bytes).map_err(|error| ProjectClientError::InvalidData {
            message: format!("loom output is not UTF-8: {error}"),
        })?;
        parse_projects_tsv(&output)
    }
}

fn wait_for_process(
    child: &mut Child,
    output: &Receiver<OutputRead>,
    wait_timeout: Duration,
) -> Result<(ExitStatus, Option<Vec<u8>>), ProjectClientError> {
    let deadline = Instant::now() + wait_timeout;
    let mut bytes = None;

    loop {
        if bytes.is_none() {
            match output.try_recv() {
                Ok(OutputRead::Bytes(output)) => bytes = Some(output),
                Ok(OutputRead::TooLarge) => {
                    return Err(ProjectClientError::InvalidData {
                        message: stop_child(
                            child,
                            format!("loom output exceeds {} bytes", output::OUTPUT_BYTES_MAX),
                        ),
                    });
                }
                Ok(OutputRead::Failed(error)) => {
                    return Err(ProjectClientError::Unavailable {
                        message: stop_child(child, format!("reading loom output: {error}")),
                    });
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err(ProjectClientError::Unavailable {
                        message: stop_child(child, "loom output reader stopped unexpectedly"),
                    });
                }
            }
        }

        match child.try_wait() {
            Ok(Some(status)) => return Ok((status, bytes)),
            Ok(None) => {}
            Err(error) => {
                return Err(ProjectClientError::Unavailable {
                    message: stop_child(child, format!("waiting for loom: {error}")),
                });
            }
        }

        let now = Instant::now();
        if now >= deadline {
            return Err(ProjectClientError::Unavailable {
                message: stop_child(
                    child,
                    format!("loom did not return within {}ms", wait_timeout.as_millis()),
                ),
            });
        }
        thread::sleep(PROCESS_WAIT_POLL_INTERVAL.min(deadline.saturating_duration_since(now)));
    }
}

fn wait_for_output(output: &Receiver<OutputRead>) -> Result<Vec<u8>, ProjectClientError> {
    match output.recv_timeout(OUTPUT_WAIT_TIMEOUT) {
        Ok(OutputRead::Bytes(bytes)) => Ok(bytes),
        Ok(OutputRead::TooLarge) => Err(ProjectClientError::InvalidData {
            message: format!("loom output exceeds {} bytes", output::OUTPUT_BYTES_MAX),
        }),
        Ok(OutputRead::Failed(error)) => Err(ProjectClientError::Unavailable {
            message: format!("reading loom output: {error}"),
        }),
        Err(RecvTimeoutError::Timeout) => Err(ProjectClientError::Unavailable {
            message: format!(
                "loom output reader did not return within {}ms after loom exited",
                OUTPUT_WAIT_TIMEOUT.as_millis()
            ),
        }),
        Err(RecvTimeoutError::Disconnected) => Err(ProjectClientError::Unavailable {
            message: "loom output reader stopped unexpectedly".into(),
        }),
    }
}

fn stop_child(child: &mut Child, message: impl Into<String>) -> String {
    let message = message.into();
    let kill = child.kill();
    let reap = child.wait();

    match (kill, reap) {
        (Ok(()), Ok(_)) => message,
        (kill, reap) => format!("{message}; kill: {kill:?}; reap: {reap:?}"),
    }
}

fn parse_projects_tsv(raw: &str) -> Result<Vec<Project>, ProjectClientError> {
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields = line.split('\t').map(str::trim).collect::<Vec<_>>();
            let [path, code, slug] = fields.as_slice() else {
                return Err(ProjectClientError::InvalidData {
                    message: format!("invalid loom project row: {line}"),
                });
            };
            let session_name = if code.is_empty() {
                slug.to_string()
            } else {
                code.to_ascii_lowercase()
            };
            Project::try_new((*path).into(), session_name).map_err(|error| {
                ProjectClientError::InvalidData {
                    message: format!("invalid loom project row: {error}"),
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        path::Path,
        sync::{Mutex, MutexGuard, TryLockError},
        time::{Duration, Instant},
    };

    use mimux_application::ports::{ProjectClient, ProjectClientError};

    use super::*;

    const PROCESS_TEST_LOCK_POLL: Duration = Duration::from_millis(10);
    const PROCESS_TEST_LOCK_WAIT: Duration = Duration::from_secs(5);
    static PROCESS_TEST_LOCK: Mutex<()> = Mutex::new(());

    const TSV: &str = "\
/home/u/projects/loom\tCFG\tloom
/home/u/projects/study-notes\t\tstudy-notes
/home/u/projects/pwf\tPWF\tpwf";

    fn process_test_lock() -> MutexGuard<'static, ()> {
        let deadline = Instant::now() + PROCESS_TEST_LOCK_WAIT;
        loop {
            match PROCESS_TEST_LOCK.try_lock() {
                Ok(guard) => return guard,
                Err(TryLockError::Poisoned(error)) => return error.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    assert!(
                        Instant::now() < deadline,
                        "timed out waiting for the Loom process-test lock"
                    );
                    std::thread::sleep(PROCESS_TEST_LOCK_POLL);
                }
            }
        }
    }

    #[test]
    fn code_is_lowercased_for_terminal_identity() {
        let got = parse_projects_tsv(TSV).expect("valid project rows");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].session_name().as_ref(), "cfg");
    }

    #[test]
    fn slug_is_used_when_code_is_empty() {
        let got = parse_projects_tsv(TSV).expect("valid project rows");

        assert_eq!(got[1].session_name().as_ref(), "study-notes");
    }

    #[test]
    fn rejects_malformed_row() {
        let error = parse_projects_tsv("/home/u/a\tA\n").expect_err("malformed row");

        assert!(matches!(error, ProjectClientError::InvalidData { .. }));
    }

    #[test]
    fn rejects_relative_project_path() {
        let error =
            parse_projects_tsv("projects/loom\tCFG\tloom\n").expect_err("relative project path");

        assert!(matches!(error, ProjectClientError::InvalidData { .. }));
    }

    #[test]
    fn successful_empty_output_lists_no_projects() {
        let _process_test = process_test_lock();
        let client = LoomProjectClient::new("/bin/true");

        assert_eq!(client.list_projects().expect("successful loom"), Vec::new());
    }

    #[test]
    fn drains_large_valid_output_before_loom_exits() {
        let _process_test = process_test_lock();
        let dir = tempfile::tempdir().expect("tempdir");
        let output = dir.path().join("projects.tsv");
        std::fs::write(
            &output,
            format!("/tmp/project\t\t{}\n", "a".repeat(131_072)),
        )
        .expect("write loom output");
        let script = write_loom_from_file(dir.path(), &output, None);
        let client = LoomProjectClient::new(script.to_string_lossy());

        let projects = client.list_projects().expect("large valid loom output");

        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].session_name().as_ref().len(), 131_072);
    }

    #[test]
    fn rejects_oversized_output_and_reaps_loom_process() {
        const OUTPUT_BYTES_MAX: usize = 1024 * 1024;

        let _process_test = process_test_lock();
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("loom.pid");
        let output = dir.path().join("projects.tsv");
        std::fs::write(
            &output,
            format!("/tmp/project\t\t{}\n", "a".repeat(OUTPUT_BYTES_MAX)),
        )
        .expect("write loom output");
        let script = write_loom_from_file(dir.path(), &output, Some(&marker));
        let client = LoomProjectClient::new(script.to_string_lossy());

        let started = Instant::now();
        let error = client.list_projects().expect_err("oversized loom output");

        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(matches!(error, ProjectClientError::InvalidData { .. }));
        let pid = std::fs::read_to_string(&marker)
            .expect("loom pid marker")
            .trim()
            .parse::<u32>()
            .expect("loom pid");
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn unsuccessful_process_is_unavailable() {
        let _process_test = process_test_lock();
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("loom");
        std::fs::write(&script, "#!/bin/sh\nexit 7\n").expect("write loom fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod loom fixture");
        let client = LoomProjectClient::new(script.to_string_lossy());

        let error = client.list_projects().expect_err("unsuccessful loom");

        assert!(matches!(error, ProjectClientError::Unavailable { .. }));
    }

    #[test]
    fn timeout_kills_and_reaps_loom_process() {
        let _process_test = process_test_lock();
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("loom.pid");
        let script = write_hanging_loom(dir.path(), &marker);
        let client = LoomProjectClient {
            bin: script.to_string_lossy().into_owned(),
            wait_timeout: Duration::from_millis(100),
        };

        let started = Instant::now();
        let error = client.list_projects().expect_err("timed out loom");

        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(matches!(error, ProjectClientError::Unavailable { .. }));
        let pid = std::fs::read_to_string(&marker)
            .expect("loom pid marker")
            .trim()
            .parse::<u32>()
            .expect("loom pid");
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    fn write_hanging_loom(dir: &Path, marker: &Path) -> std::path::PathBuf {
        let script = dir.join("loom");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s' $$ > '{}'\nexec sleep 30\n",
                marker.display()
            ),
        )
        .expect("write loom fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod loom fixture");
        script
    }

    fn write_loom_from_file(
        dir: &Path,
        output: &Path,
        marker: Option<&Path>,
    ) -> std::path::PathBuf {
        let script = dir.join("loom");
        let marker = marker.map_or_else(String::new, |marker| {
            format!("printf '%s' $$ > '{}'\n", marker.display())
        });
        std::fs::write(
            &script,
            format!("#!/bin/sh\n{marker}exec cat '{}'\n", output.display()),
        )
        .expect("write loom fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod loom fixture");
        script
    }
}
