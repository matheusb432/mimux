//! Starts the registered Mimux service and restarts it after a lifecycle change.

use anyhow::Context as _;
use mimux_client::local_server::LocalEndpoint;
use mimux_models::connections::ConfiguredServerPort;
use mimux_native_service::{MimuxService, ServiceStatus};

/// How a start request ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum ServerStart {
    Started,
    AlreadyRunning,
    /// No service is registered; `mimux setup` registers it.
    NotRegistered,
    /// The service manager failed; the message explains how.
    Failed(String),
}

/// What the panel says once a start request ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StartNotice {
    /// The window keeps trying the server.
    Waiting(&'static str),
    Failure(String),
}

/// Blocks on the user's service manager; run it off the GTK main thread.
pub(crate) fn start_service() -> ServerStart {
    match MimuxService::status() {
        Err(error) => ServerStart::Failed(error.to_string()),
        Ok(ServiceStatus::NotInstalled) => ServerStart::NotRegistered,
        Ok(ServiceStatus::Running) => ServerStart::AlreadyRunning,
        Ok(ServiceStatus::Stopped) => match MimuxService::start() {
            Ok(()) => ServerStart::Started,
            Err(error) => ServerStart::Failed(error.to_string()),
        },
    }
}

/// A manually started server can run beside the registered service on another port. Check
/// which service owns the answering socket before stopping anything.
pub(crate) async fn restart_service(port: ConfiguredServerPort) -> anyhow::Result<()> {
    let endpoint = LocalEndpoint::for_port(port)?;
    let socket = tokio::net::UnixStream::connect(endpoint.path()).await?;
    let pid = socket.peer_cred()?.pid();
    let service_pid = service_command(&["show", "--property=MainPID", "--value"]).await?;
    anyhow::ensure!(
        service_owns_socket(&service_pid, pid),
        "This server runs outside the Mimux user service. Restart the server on port {port} \
         manually, then choose Check again."
    );
    drop(socket);
    // A separate stop and start could strand the server if the window closes during the stop.
    service_command(&["try-restart"]).await?;
    Ok(())
}

fn service_owns_socket(main_pid: &str, peer_pid: Option<i32>) -> bool {
    peer_pid.is_some_and(|pid| pid > 0 && main_pid.trim().parse::<i32>() == Ok(pid))
}

async fn service_command(arguments: &[&str]) -> anyhow::Result<String> {
    let mut command = tokio::process::Command::new("systemctl");
    crate::gdk_environment::restore_child_environment(command.as_std_mut());
    let output = command
        .arg("--user")
        .args(arguments)
        .arg("mimux.service")
        .kill_on_drop(true)
        .output()
        .await
        .context("contacting the Mimux user service manager")?;
    anyhow::ensure!(
        output.status.success(),
        "The service manager reported {}. {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?)
}

impl ServerStart {
    pub(crate) fn notice(&self) -> StartNotice {
        match self {
            Self::Started => {
                StartNotice::Waiting("Started the Mimux service; waiting for it to answer.")
            }
            Self::AlreadyRunning => {
                StartNotice::Waiting("The Mimux service already runs; waiting for it to answer.")
            }
            Self::NotRegistered => StartNotice::Failure(
                "Mimux isn't set up yet. Run `mimux setup` in a terminal, then choose Start server."
                    .to_owned(),
            ),
            Self::Failed(message) => {
                StartNotice::Failure(format!("The Mimux service did not start: {message}"))
            }
        }
    }

    /// Whether the window should try the server again at once.
    pub(crate) const fn retries(&self) -> bool {
        matches!(self, Self::Started | Self::AlreadyRunning)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_requires_the_running_service_to_own_the_selected_socket() {
        assert!(service_owns_socket("837\n", Some(837)));
        assert!(!service_owns_socket("837\n", Some(843)));
        assert!(!service_owns_socket("0\n", Some(0)));
        assert!(!service_owns_socket("", None));
        assert!(!service_owns_socket("unknown", Some(837)));
    }

    #[test]
    fn a_started_or_running_service_waits_for_the_server_and_retries() {
        for start in [ServerStart::Started, ServerStart::AlreadyRunning] {
            assert!(matches!(start.notice(), StartNotice::Waiting(_)));
            assert!(start.retries());
        }
    }

    #[test]
    fn a_missing_or_failed_service_explains_why_without_retrying() {
        assert_eq!(
            ServerStart::NotRegistered.notice(),
            StartNotice::Failure(
                "Mimux isn't set up yet. Run `mimux setup` in a terminal, then choose Start server."
                    .to_owned()
            )
        );
        let failed = ServerStart::Failed(
            "starting the Mimux user service failed: Unit mimux.service is masked.".to_owned(),
        );
        assert_eq!(
            failed.notice(),
            StartNotice::Failure(
                "The Mimux service did not start: starting the Mimux user service failed: Unit \
                 mimux.service is masked."
                    .to_owned()
            )
        );
        assert!(!ServerStart::NotRegistered.retries());
        assert!(!failed.retries());
    }
}
