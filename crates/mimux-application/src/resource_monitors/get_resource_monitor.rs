use mimux_models::resource_monitors::{ResourceMonitor, ResourceMonitorId};
use thiserror::Error;

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug, Error)]
pub enum GetResourceMonitorError {
    #[error("resource monitor was not found")]
    NotFound,
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}

#[cqrsy::query]
pub async fn execute(
    id: &ResourceMonitorId,
    store: &impl ResourceMonitorStore,
) -> Result<ResourceMonitor, GetResourceMonitorError> {
    store
        .get(id)
        .await?
        .ok_or(GetResourceMonitorError::NotFound)
}
