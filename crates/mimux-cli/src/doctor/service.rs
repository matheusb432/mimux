//! The executables and service that run Mimux on this machine, and the server they run.

use std::path::{Path, PathBuf};

use mimux_models::system_settings::TerminalMultiplexer;
use mimux_native_service::ServiceStatus;

use super::report::{Check, CheckId};
use crate::{error::Error, lifecycle::ServerExecutableError, server::ServerState};

/// How to replace a `mimux-server` that is missing or of another build.
const INSTALL_MATCHING_SERVER_FIX: &str = "Install `mimux` and `mimux-server` side by side from \
     the same Mimux release, from its Releases page or with `just install cli` in one checkout.";

pub(super) fn server_executable_check(server: Result<&Path, &ServerExecutableError>) -> Check {
    match server {
        Ok(path) => Check::pass(
            CheckId::ServerExecutable,
            format!(
                "`{}` is mimux-server {}, as mimux is.",
                path.display(),
                env!("CARGO_PKG_VERSION")
            ),
        ),
        Err(error) => Check::fail(
            CheckId::ServerExecutable,
            error.to_string(),
            INSTALL_MATCHING_SERVER_FIX,
        ),
    }
}

/// The multiplexer the saved terminal lifecycle needs, run to report its version.
pub(super) async fn multiplexer_check(database: Result<PathBuf, Error>) -> Check {
    let saved = match database {
        Ok(database) => crate::lifecycle::saved_multiplexer(&database)
            .await
            .map_err(|error| (error, Some(database))),
        Err(error) => Err((error, None)),
    };
    match saved {
        Ok(None) => Check::pass(
            CheckId::TerminalMultiplexer,
            "Terminals run as direct shells, which need neither tmux nor hc.",
        ),
        Ok(Some(multiplexer)) => match crate::lifecycle::require_multiplexer(multiplexer) {
            Ok(version) => Check::pass(
                CheckId::TerminalMultiplexer,
                format!(
                    "Terminals run in {}, which reports {version}.",
                    crate::lifecycle::multiplexer_program(multiplexer)
                ),
            ),
            Err(error) => Check::fail(
                CheckId::TerminalMultiplexer,
                error.to_string(),
                format!(
                    "Install {}, or switch terminals to direct shells with \
                     `mimux settings shell-lifecycle shell` and restart Mimux with `mimux down` \
                     and `mimux up`.",
                    multiplexer_package(multiplexer)
                ),
            ),
        },
        Err((error, database)) => Check::fail(
            CheckId::TerminalMultiplexer,
            format!("The saved terminal lifecycle cannot be read: {error}"),
            database.map_or_else(
                || "Set `MIMUX_DATABASE_PATH` to the Mimux database.".to_owned(),
                |database| {
                    format!(
                        "Make `{}` a Mimux database this user can read, or move it away so the \
                         server creates a new one as it starts.",
                        database.display()
                    )
                },
            ),
        ),
    }
}

const fn multiplexer_package(multiplexer: TerminalMultiplexer) -> &'static str {
    match multiplexer {
        TerminalMultiplexer::Tmux => "tmux",
        TerminalMultiplexer::HerdrCore => "herdr-core, whose `hc` runs its terminals,",
    }
}

pub(super) fn service_check(status: Result<ServiceStatus, mimux_native_service::Error>) -> Check {
    match status {
        Ok(ServiceStatus::Running) => Check::pass(
            CheckId::Service,
            "The Mimux user service is registered and running.",
        ),
        Ok(ServiceStatus::Stopped) => Check::pass(
            CheckId::Service,
            "The Mimux user service is registered and stopped.",
        ),
        Ok(ServiceStatus::NotInstalled) => Check::fail(
            CheckId::Service,
            "The Mimux user service is not registered, so `mimux up` cannot start Mimux.",
            "Run `mimux setup`.",
        ),
        Err(error) => Check::fail(
            CheckId::Service,
            format!("The service manager did not answer: {error}"),
            "Run `mimux setup` again once this user's service manager runs; the error above \
             names what it refused.",
        ),
    }
}

pub(super) fn server_check(state: Result<&ServerState, &Error>) -> Check {
    match state {
        Ok(ServerState::Healthy { port, pid, .. }) => Check::pass(
            CheckId::Server,
            format!("mimux-server, process {pid}, owns the loopback listeners on port {port}."),
        ),
        Ok(ServerState::Stopped { port }) => Check::fail(
            CheckId::Server,
            format!("Nothing listens on port {port}, so Mimux is not running."),
            "Run `mimux up`; when it stops again, `mimux status` and the server log say why.",
        ),
        Ok(state @ ServerState::Unhealthy { port, .. }) => Check::fail(
            CheckId::Server,
            state.human_message(),
            format!(
                "Stop the process holding port {port}, or move Mimux to a free port with \
                 `mimux --port PORT setup`, then run `mimux up`."
            ),
        ),
        Ok(state @ ServerState::Unavailable { .. }) => Check::warn(
            CheckId::Server,
            state.human_message(),
            "Run `mimux status` once this user may read the process and socket tables.",
        ),
        Err(error) => Check::warn(
            CheckId::Server,
            error.to_string(),
            "Run `mimux status` once this user may read the process and socket tables.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::report::CheckStatus;

    #[test]
    fn an_unregistered_service_fails_with_setup_and_a_registered_one_passes_stopped_or_running() {
        let unregistered = service_check(Ok(ServiceStatus::NotInstalled));
        assert_eq!(unregistered.status(), CheckStatus::Fail);
        assert_eq!(unregistered.fix(), Some("Run `mimux setup`."));
        for status in [ServiceStatus::Stopped, ServiceStatus::Running] {
            assert_eq!(service_check(Ok(status)).status(), CheckStatus::Pass);
        }
        assert_eq!(
            service_check(Err(mimux_native_service::Error::UnsupportedPlatform)).status(),
            CheckStatus::Fail
        );
    }

    #[test]
    fn a_stopped_or_foreign_server_fails_and_an_unreadable_one_warns() {
        let healthy = ServerState::Healthy {
            port: 7681,
            pid: 42,
            listeners: vec!["127.0.0.1".to_owned()],
        };
        assert_eq!(server_check(Ok(&healthy)).status(), CheckStatus::Pass);
        let stopped = server_check(Ok(&ServerState::Stopped { port: 7681 }));
        assert_eq!(stopped.status(), CheckStatus::Fail);
        assert!(stopped.fix().unwrap().starts_with("Run `mimux up`"));
        let foreign = server_check(Ok(&ServerState::Unhealthy {
            port: 7681,
            pid: None,
            listeners: vec!["127.0.0.1".to_owned()],
            reason: "the configured listener is not owned by mimux-server".to_owned(),
        }));
        assert_eq!(foreign.status(), CheckStatus::Fail);
        assert!(foreign.fix().unwrap().contains("mimux --port PORT setup"));
        let unreadable = server_check(Ok(&ServerState::Unavailable {
            port: 7681,
            reason: "no /proc".to_owned(),
        }));
        assert_eq!(unreadable.status(), CheckStatus::Warn);
    }

    #[test]
    fn a_missing_or_mismatched_server_executable_fails_with_how_to_install_matching_builds() {
        let mismatched = server_executable_check(Err(&ServerExecutableError::Mismatched {
            path: PathBuf::from("/opt/mimux/mimux-server"),
        }));

        assert_eq!(mismatched.status(), CheckStatus::Fail);
        assert!(mismatched.detail().contains("does not match mimux"));
        assert_eq!(mismatched.fix(), Some(INSTALL_MATCHING_SERVER_FIX));
    }
}
