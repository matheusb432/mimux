use mimux_models::resource_monitors::{
    ResourceMonitorId,
    report::{ReportTopCount, ResourceReport},
};
use thiserror::Error;

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug)]
pub struct GetResourceMonitorReport {
    pub id: ResourceMonitorId,
    pub top: ReportTopCount,
}

#[derive(Debug, Error)]
pub enum GetResourceMonitorReportError {
    #[error("resource monitor was not found")]
    NotFound,
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}

/// Reports on the samples recorded so far, running or ended.
#[cqrsy::query]
pub async fn execute(
    query: GetResourceMonitorReport,
    store: &impl ResourceMonitorStore,
) -> Result<ResourceReport, GetResourceMonitorReportError> {
    let recording = store
        .read(&query.id)
        .await?
        .ok_or(GetResourceMonitorReportError::NotFound)?;
    Ok(ResourceReport::new(
        recording.monitor,
        &recording.samples,
        query.top,
    ))
}
