//! Starts the registered Mimux service from the lost-server panel, as `mimux up` does.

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
                "The Mimux service is not set up; run `mimux setup` first.".to_owned(),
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
                "The Mimux service is not set up; run `mimux setup` first.".to_owned()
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
