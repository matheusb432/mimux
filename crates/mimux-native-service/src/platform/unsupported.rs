use std::path::PathBuf;

use crate::{Error, ServiceStatus};

/// Mimux user-service management on a platform that is not implemented yet.
#[derive(Clone, Debug)]
pub struct MimuxService;

impl MimuxService {
    /// What registers the service, as a report names it.
    pub const REGISTRATION: &str = "Mimux user service";

    #[must_use]
    pub fn new(_server: impl Into<PathBuf>, _port: u16) -> Self {
        Self
    }

    pub fn status() -> Result<ServiceStatus, Error> {
        unsupported()
    }

    #[expect(
        clippy::unused_self,
        reason = "the cross-platform API matches the Linux implementation"
    )]
    pub fn register(&self, _autostart_enabled: bool) -> Result<(), Error> {
        unsupported()
    }

    pub fn unregister() -> Result<(), Error> {
        unsupported()
    }

    pub fn start() -> Result<(), Error> {
        unsupported()
    }

    pub fn stop() -> Result<(), Error> {
        unsupported()
    }

    #[expect(
        clippy::unused_self,
        reason = "the cross-platform API matches the Linux implementation"
    )]
    pub fn set_autostart(&self, _enabled: bool) -> Result<(), Error> {
        unsupported()
    }
}

fn unsupported<T>() -> Result<T, Error> {
    Err(Error::UnsupportedPlatform)
}
