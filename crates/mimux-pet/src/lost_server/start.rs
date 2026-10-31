//! Starts the registered Mimux service from the lost-server strip, as `mimux up` does.

use mimux_native_service::{MimuxService, ServiceStatus};

/// How a start request ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServerStart {
    Started,
    AlreadyRunning,
    /// No service is registered; `mimux setup` registers it.
    NotRegistered,
    /// The service manager failed; the message explains how.
    Failed(String),
}

/// What the strip says once a start request ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartNotice {
    /// The link keeps trying the server.
    Waiting(&'static str),
    Failure(String),
}

/// Asks the user's service manager off the panel's thread, which it would block.
pub async fn start_service() -> ServerStart {
    tokio::task::spawn_blocking(start_registered_service)
        .await
        .unwrap_or_else(|error| ServerStart::Failed(error.to_string()))
}

fn start_registered_service() -> ServerStart {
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
    pub fn notice(&self) -> StartNotice {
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

    /// Whether the link should try the server again at once.
    pub const fn retries(&self) -> bool {
        matches!(self, Self::Started | Self::AlreadyRunning)
    }
}
