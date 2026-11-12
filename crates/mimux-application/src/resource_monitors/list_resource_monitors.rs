use mimux_models::resource_monitors::ResourceMonitor;

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug)]
pub struct ListResourceMonitors;

/// Every recording the server keeps, newest first: at most the running ones and the ended ones
/// it retains.
#[cqrsy::query]
pub async fn execute(
    _: ListResourceMonitors,
    store: &impl ResourceMonitorStore,
) -> Result<Vec<ResourceMonitor>, ResourceMonitorStoreError> {
    store.list().await
}
