use thiserror::Error;

#[allow(async_fn_in_trait)]
pub trait AutostartManager: Send + Sync + 'static {
    async fn set_enabled(&self, enabled: bool) -> Result<(), AutostartManagerError>;
}

#[derive(Debug, Error)]
pub enum AutostartManagerError {
    #[error("native autostart is unavailable")]
    Unavailable(#[source] anyhow::Error),
    #[error("native autostart failed unexpectedly")]
    Unexpected(#[source] anyhow::Error),
}
