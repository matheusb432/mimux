//! Runs local apps' start commands, on Linux in their own transient systemd user scope, as
//! multiplexer servers start, so an app outlives a mimux restart.

use std::{path::PathBuf, process::Stdio, time::Duration};

use anyhow::{Context as _, anyhow};
use mimux_application::ports::{AppSocketError, AppStartError, LocalAppStarter};
use mimux_models::apps::{
    APP_START_COMMAND_DURATION_MAX, APP_START_SOCKET_WAIT_MAX, AppId, AppSocketPath,
    AppStartCommand,
};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const SOCKET_POLL_INTERVAL: Duration = Duration::from_millis(100);
const SYSTEMD_RUN: &str = "systemd-run";

#[derive(Clone, Debug)]
pub struct LocalAppProcesses {
    use_systemd_user_scope: bool,
    home: PathBuf,
}

impl LocalAppProcesses {
    /// Runs commands in `home`, in a transient user scope on Linux.
    #[must_use]
    pub fn production(home: PathBuf) -> Self {
        Self {
            use_systemd_user_scope: cfg!(target_os = "linux"),
            home,
        }
    }

    /// Runs commands directly in `home`, as a hermetic server does.
    #[must_use]
    pub const fn direct(home: PathBuf) -> Self {
        Self {
            use_systemd_user_scope: false,
            home,
        }
    }

    fn command(&self, app: &AppId, command: &AppStartCommand) -> tokio::process::Command {
        let mut process = if self.use_systemd_user_scope {
            let mut process = tokio::process::Command::new(SYSTEMD_RUN);
            process
                .args(["--user", "--scope", "--quiet", "--collect", "--description"])
                .arg(format!("Mimux app {app}"))
                .arg("--")
                .arg(command.program());
            process
        } else {
            tokio::process::Command::new(command.program())
        };
        process
            .args(command.arguments())
            .current_dir(&self.home)
            .stdin(Stdio::null())
            .stdout(server_stderr())
            .stderr(server_stderr())
            .kill_on_drop(true);
        process
    }
}

/// The server's own standard error, which outlives the server when it is the service journal,
/// so an app that keeps writing to it never loses its output stream on a mimux restart.
fn server_stderr() -> Stdio {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd as _;

        std::io::stderr()
            .as_fd()
            .try_clone_to_owned()
            .map_or_else(|_| Stdio::null(), Stdio::from)
    }
    #[cfg(not(unix))]
    Stdio::null()
}

impl LocalAppStarter for LocalAppProcesses {
    async fn start(
        &self,
        app: &AppId,
        command: &AppStartCommand,
        socket: &AppSocketPath,
    ) -> Result<(), AppStartError> {
        let mut process = self.command(app, command);
        let log = ChildProcessLog::for_tokio_command(&process, ChildProcessVerbosity::Info);
        let mut child = process
            .spawn()
            .inspect_err(|error| log.spawn_failed(error))
            .context("running the start command")
            .map_err(AppStartError)?;
        let pid = child.id();
        log.spawned(pid);
        let Ok(waited) = tokio::time::timeout(APP_START_COMMAND_DURATION_MAX, child.wait()).await
        else {
            log.signaled(pid, "SIGKILL");
            let _ = child.kill().await;
            return Err(AppStartError(anyhow!(
                "the start command ran past {APP_START_COMMAND_DURATION_MAX:?}"
            )));
        };
        let status = waited
            .inspect_err(|error| log.wait_failed(pid, error))
            .context("waiting for the start command")
            .map_err(AppStartError)?;
        let exit = ChildExit::from(status);
        log.exited(pid, &exit);
        if !exit.success {
            return Err(AppStartError(anyhow!(
                "the start command exited unsuccessfully: {status}"
            )));
        }
        wait_for_socket(socket).await
    }
}

async fn wait_for_socket(socket: &AppSocketPath) -> Result<(), AppStartError> {
    let deadline = tokio::time::Instant::now() + APP_START_SOCKET_WAIT_MAX;
    loop {
        let error = match super::connect(socket).await {
            Ok(_) => return Ok(()),
            Err(error @ AppSocketError::ForeignPeer { .. }) => {
                return Err(AppStartError(error.into()));
            }
            Err(error) => error,
        };
        if tokio::time::Instant::now() + SOCKET_POLL_INTERVAL > deadline {
            return Err(AppStartError(anyhow::Error::new(error).context(format!(
                "the socket did not answer within {APP_START_SOCKET_WAIT_MAX:?} of the start"
            ))));
        }
        tokio::time::sleep(SOCKET_POLL_INTERVAL).await;
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn production_starts_run_in_an_unnamed_systemd_user_scope() {
        let command = AppStartCommand::try_new(vec![
            "/opt/heron".to_owned(),
            "server".to_owned(),
            "start".to_owned(),
        ])
        .unwrap();
        let app = AppId::try_new("heron".to_owned()).unwrap();
        let process =
            LocalAppProcesses::production(PathBuf::from("/home/ana")).command(&app, &command);
        let process = process.as_std();
        assert_eq!(process.get_program(), "systemd-run");
        assert_eq!(
            process.get_args().collect::<Vec<_>>(),
            [
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--description",
                "Mimux app heron",
                "--",
                "/opt/heron",
                "server",
                "start",
            ]
        );
        assert_eq!(
            process.get_current_dir(),
            Some(std::path::Path::new("/home/ana"))
        );
        let direct = LocalAppProcesses::direct(PathBuf::from("/home/ana")).command(&app, &command);
        assert_eq!(direct.as_std().get_program(), "/opt/heron");
    }
}
