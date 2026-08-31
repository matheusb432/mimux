use mimux_application::ports::{AutostartManager, AutostartManagerError};
use mimux_native_service::MimuxService;

#[derive(Clone, Debug)]
pub struct NativeAutostartManager {
    service: MimuxService,
}

impl NativeAutostartManager {
    #[must_use]
    pub fn new(server: impl Into<std::path::PathBuf>, port: u16) -> Self {
        Self {
            service: MimuxService::new(server, port),
        }
    }
}

impl AutostartManager for NativeAutostartManager {
    async fn set_enabled(&self, enabled: bool) -> Result<(), AutostartManagerError> {
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || service.set_autostart(enabled))
            .await
            .map_err(|error| AutostartManagerError::Unexpected(error.into()))?
            .map_err(|error| AutostartManagerError::Unavailable(error.into()))
    }
}
