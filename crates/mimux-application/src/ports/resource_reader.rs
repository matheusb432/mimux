use mimux_models::resource_monitors::reading::ResourceReading;
use thiserror::Error;

/// Reads what this machine's processes, its multiplexer's server, and the system use now.
pub trait ResourceReader: Send + Sync + 'static {
    fn read_resources(
        &self,
    ) -> impl Future<Output = Result<ResourceReading, ResourceReadError>> + Send;
}

#[derive(Debug, Error)]
pub enum ResourceReadError {
    #[error("resource monitors read Linux /proc, which this system lacks")]
    Unsupported,
    #[error("reading resource usage failed")]
    Failed(#[source] anyhow::Error),
}
