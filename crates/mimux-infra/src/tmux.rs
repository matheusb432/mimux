//! Tmux terminal multiplexer adapters.

use std::process::{Command, Output};

use mimux_application::ports::{
    ProjectMuxClient, ProjectMuxClientError, TerminalClient, TerminalClientError, TerminalSession,
};
use mimux_models::{ProjectPath, SessionName};

use crate::{
    multiplexer::{Multiplexer, MultiplexerError, run_interactive, validated_session_names},
    pty::{ChildSpec, PtyProcess},
};

const DRIVER: &str = "tmux";

fn attach_args(name: &SessionName) -> Vec<String> {
    vec![
        "attach-session".to_owned(),
        "-t".to_owned(),
        exact_target(name),
    ]
}

fn exact_target(name: &SessionName) -> String {
    format!("={}", name.as_ref())
}

fn attach_or_create_args(name: &SessionName) -> Vec<String> {
    vec![
        "new-session".to_owned(),
        "-A".to_owned(),
        "-s".to_owned(),
        name.as_ref().to_owned(),
    ]
}

fn list_session_names(executable: &str) -> Result<Vec<SessionName>, String> {
    let output = Command::new(executable)
        .args(["list-sessions", "-F", "#{session_name}:#{session_attached}"])
        .output()
        .map_err(|error| format!("failed to start tmux: {error}"))?;
    if output.status.success() {
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("tmux returned non-UTF-8 session names: {error}"))?;
        let raw_names = stdout
            .lines()
            .map(|line| {
                let (name, attached) = line.split_once(':').ok_or_else(|| {
                    "tmux returned a session without an attached-client count".to_owned()
                })?;
                attached.parse::<usize>().map_err(|error| {
                    format!("tmux returned an invalid attached-client count: {error}")
                })?;
                Ok(name.to_owned())
            })
            .collect::<Result<Vec<_>, String>>()?;
        return Ok(validated_session_names(raw_names));
    }
    if output.status.code() == Some(1) {
        return Ok(Vec::new());
    }
    Err(output_failure("list sessions", &output))
}

fn session_exists(executable: &str, name: &SessionName) -> Result<bool, String> {
    let output = Command::new(executable)
        .args(["has-session", "-t", &exact_target(name)])
        .output()
        .map_err(|error| format!("failed to start tmux: {error}"))?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(output_failure("inspect session", &output)),
    }
}

fn create_project_session(
    executable: &str,
    name: &SessionName,
    directory: &ProjectPath,
) -> Result<(), ProjectMuxClientError> {
    if session_exists(executable, name)
        .map_err(|message| ProjectMuxClientError::Inspection { message })?
    {
        return Err(ProjectMuxClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }

    let output = Command::new(executable)
        .args([
            "new-session",
            "-d",
            "-s",
            name.as_ref(),
            "-c",
            &directory.to_string(),
        ])
        .output()
        .map_err(|error| ProjectMuxClientError::Creation {
            message: format!("failed to start tmux: {error}"),
        })?;
    if output.status.success() {
        return Ok(());
    }
    if session_exists(executable, name).unwrap_or(false) {
        return Err(ProjectMuxClientError::AlreadyExists {
            session_name: name.clone(),
        });
    }
    Err(ProjectMuxClientError::Creation {
        message: output_failure("create session", &output),
    })
}

fn output_failure(action: &str, output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    format!(
        "tmux failed to {action} with {}: {}",
        output.status,
        stderr.trim()
    )
}

/// Inspects and attaches existing tmux sessions.
///
/// # Examples
///
/// ```
/// use mimux_infra::tmux::TmuxTerminalClient;
///
/// let client = TmuxTerminalClient {
///     tmux_bin: "tmux".to_owned(),
///     home: "/home/user".into(),
/// };
/// assert_eq!(client.tmux_bin, "tmux");
/// ```
#[derive(Debug, Clone)]
pub struct TmuxTerminalClient {
    /// Stores the tmux executable or executable name.
    pub tmux_bin: String,
    /// Stores the neutral working directory used by attach clients.
    pub home: std::path::PathBuf,
}

/// Runs project-scoped tmux inspection and creation commands.
#[derive(Debug, Clone)]
pub struct TmuxProjectClient {
    pub tmux_bin: String,
}

impl ProjectMuxClient for TmuxProjectClient {
    async fn session_names(&self) -> Result<Vec<SessionName>, ProjectMuxClientError> {
        let executable = self.tmux_bin.clone();
        tokio::task::spawn_blocking(move || list_session_names(&executable))
            .await
            .map_err(|error| ProjectMuxClientError::Inspection {
                message: format!("tmux inspection task failed: {error}"),
            })?
            .map_err(|message| ProjectMuxClientError::Inspection { message })
    }

    async fn create_session(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), ProjectMuxClientError> {
        let executable = self.tmux_bin.clone();
        let session_name = session_name.clone();
        let directory = directory.clone();
        tokio::task::spawn_blocking(move || {
            create_project_session(&executable, &session_name, &directory)
        })
        .await
        .map_err(|error| ProjectMuxClientError::Creation {
            message: format!("tmux creation task failed: {error}"),
        })?
    }
}

impl TerminalClient for TmuxTerminalClient {
    fn session_exists(&self, name: &SessionName) -> Result<bool, TerminalClientError> {
        session_exists(&self.tmux_bin, name)
            .map_err(|message| TerminalClientError::InspectSession { message })
    }

    fn open(&self, name: &SessionName) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let spec = ChildSpec {
            program: self.tmux_bin.clone(),
            args: attach_args(name),
        };
        let session = PtyProcess::spawn(&spec, &self.home).map_err(|error| {
            TerminalClientError::AttachSession {
                message: error.to_string(),
            }
        })?;
        Ok(Box::new(session))
    }
}

impl Multiplexer for TmuxTerminalClient {
    fn live_sessions(&self) -> Vec<SessionName> {
        list_session_names(&self.tmux_bin).unwrap_or_default()
    }

    fn label(&self) -> &'static str {
        DRIVER
    }

    fn executable(&self) -> &str {
        &self.tmux_bin
    }

    fn executable_on_path(&self) -> bool {
        std::process::Command::new(&self.tmux_bin)
            .arg("-V")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    fn attach_or_create(&self, raw_name: &str) -> Result<(), MultiplexerError> {
        let name = SessionName::try_new(raw_name.to_owned())?;
        run_interactive(DRIVER, &self.tmux_bin, &attach_or_create_args(&name))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    const FIXTURE_TMUX_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tmux");

    fn name(raw: &str) -> SessionName {
        SessionName::try_new(raw.to_owned()).expect("test session name is valid")
    }

    fn fixture_tmux(script: &str) -> (tempfile::TempDir, String) {
        let directory = tempfile::tempdir().expect("tmux fixture directory");
        let executable = directory.path().join("tmux");
        let behavior = directory.path().join("tmux.fixture");
        std::fs::write(behavior, format!("{script}\n")).expect("write tmux fixture behavior");

        // The inode passed to execve is never opened for writing by the test process. A
        // writable descriptor for a runtime-written executable can be inherited across a
        // parallel fork and cause ETXTBSY even after the creating thread closes it.
        symlink(FIXTURE_TMUX_RUNNER, &executable).expect("link tmux fixture runner");
        let executable = executable.to_string_lossy().into_owned();
        (directory, executable)
    }

    #[test]
    fn attach_existing_never_creates_a_session() {
        assert_eq!(
            attach_args(&name("work")),
            ["attach-session", "-t", "=work"]
        );
    }

    #[test]
    fn existence_check_distinguishes_present_and_absent_sessions() {
        let present = TmuxTerminalClient {
            tmux_bin: "/bin/true".to_owned(),
            home: "/".into(),
        };
        let absent = TmuxTerminalClient {
            tmux_bin: "/bin/false".to_owned(),
            home: "/".into(),
        };

        assert!(matches!(present.session_exists(&name("work")), Ok(true)));
        assert!(matches!(absent.session_exists(&name("work")), Ok(false)));
    }

    #[test]
    fn existence_check_reports_process_start_failure() {
        let client = TmuxTerminalClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
            home: "/".into(),
        };

        assert!(matches!(
            client.session_exists(&name("work")),
            Err(TerminalClientError::InspectSession { .. })
        ));
    }

    #[test]
    fn attach_or_create_uses_atomic_session_selection() {
        assert_eq!(
            attach_or_create_args(&name("work")),
            ["new-session", "-A", "-s", "work"]
        );
    }

    #[test]
    fn session_list_validation_rejects_non_exact_raw_identities() {
        let names = validated_session_names(vec![
            "work".to_owned(),
            " work ".to_owned(),
            "bad.name".to_owned(),
        ]);

        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["work"]
        );
    }

    #[test]
    fn attach_or_create_rejects_an_invalid_name() {
        let client = TmuxTerminalClient {
            tmux_bin: "/bin/true".to_owned(),
            home: "/".into(),
        };

        assert!(client.attach_or_create("").is_err());
    }

    #[test]
    fn attach_or_create_reports_process_start_failure() {
        let client = TmuxTerminalClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
            home: "/".into(),
        };

        let error = client
            .attach_or_create("work")
            .expect_err("missing executable must fail");

        assert!(error.to_string().contains("failed to start tmux"));
    }

    #[test]
    fn attach_or_create_reports_unsuccessful_exit() {
        let client = TmuxTerminalClient {
            tmux_bin: "/bin/false".to_owned(),
            home: "/".into(),
        };

        let error = client
            .attach_or_create("work")
            .expect_err("unsuccessful command must fail");

        assert!(error.to_string().contains("tmux exited with"));
    }

    #[tokio::test]
    async fn project_adapter_lists_exact_names_and_creates_with_an_exact_target_directory() {
        let (fixture, executable) = fixture_tmux(
            r#"
printf '%s\n' "$*" >> "${0}.calls"
case "$*" in
  'list-sessions -F #{session_name}:#{session_attached}') printf 'mux:0\nbad.name:0\nmux-2:1\n'; exit 0 ;;
  'has-session -t =existing') exit 0 ;;
  'has-session -t =new') exit 1 ;;
  'new-session -d -s new -c /projects/mux') exit 0 ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = TmuxProjectClient {
            tmux_bin: executable.clone(),
        };

        let names = client.session_names().await.unwrap();
        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["mux", "mux-2"]
        );
        let existing = client
            .create_session(
                &name("existing"),
                &ProjectPath::try_new("/projects/mux").unwrap(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            existing,
            ProjectMuxClientError::AlreadyExists { session_name }
                if session_name == name("existing")
        ));
        client
            .create_session(
                &name("new"),
                &ProjectPath::try_new("/projects/mux").unwrap(),
            )
            .await
            .unwrap();

        let calls = std::fs::read_to_string(format!("{executable}.calls"))
            .expect("read tmux fixture calls");
        assert_eq!(
            calls,
            "list-sessions -F #{session_name}:#{session_attached}\n\
             has-session -t =existing\n\
             has-session -t =new\n\
             new-session -d -s new -c /projects/mux\n"
        );
        drop(fixture);
    }

    #[tokio::test]
    async fn project_adapter_preserves_start_and_creation_failures() {
        let missing = TmuxProjectClient {
            tmux_bin: "/no/such/mimux-test-tmux".to_owned(),
        };
        assert!(matches!(
            missing.session_names().await,
            Err(ProjectMuxClientError::Inspection { .. })
        ));

        let (_fixture, executable) = fixture_tmux(
            r#"
case "$*" in
  'has-session -t =new') exit 1 ;;
  'new-session -d -s new -c /projects/mux') exit 2 ;;
  *) exit 64 ;;
esac
"#,
        );
        let client = TmuxProjectClient {
            tmux_bin: executable,
        };
        assert!(matches!(
            client
                .create_session(
                    &name("new"),
                    &ProjectPath::try_new("/projects/mux").unwrap(),
                )
                .await,
            Err(ProjectMuxClientError::Creation { .. })
        ));
    }
}
