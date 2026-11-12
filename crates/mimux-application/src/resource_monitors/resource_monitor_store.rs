use mimux_models::resource_monitors::{
    ResourceMonitor, ResourceMonitorEnding, ResourceMonitorId, ResourceMonitorPlan,
    sample::ResourceSample,
};
use thiserror::Error;

/// Keeps each recording: its plan, then its samples in order, then how it ended.
pub trait ResourceMonitorStore: Send + Sync + 'static {
    /// Fails when a recording with the plan's identity exists.
    fn create(
        &self,
        plan: &ResourceMonitorPlan,
    ) -> impl Future<Output = Result<(), ResourceMonitorStoreError>> + Send;

    /// Fails as full when the sample would take the recording past what the store keeps of one,
    /// which still leaves room to end it.
    fn append_sample(
        &self,
        id: &ResourceMonitorId,
        sample: &ResourceSample,
    ) -> impl Future<Output = Result<(), AppendResourceSampleError>> + Send;

    fn end(
        &self,
        id: &ResourceMonitorId,
        ending: ResourceMonitorEnding,
    ) -> impl Future<Output = Result<(), ResourceMonitorStoreError>> + Send;

    /// Every recording it holds, newest first.
    fn list(
        &self,
    ) -> impl Future<Output = Result<Vec<ResourceMonitor>, ResourceMonitorStoreError>> + Send;

    /// The recordings it holds but cannot read, such as one whose plan a crash cut short, which
    /// no listing shows.
    fn list_unreadable(
        &self,
    ) -> impl Future<Output = Result<Vec<ResourceMonitorId>, ResourceMonitorStoreError>> + Send;

    fn get(
        &self,
        id: &ResourceMonitorId,
    ) -> impl Future<Output = Result<Option<ResourceMonitor>, ResourceMonitorStoreError>> + Send;

    fn read(
        &self,
        id: &ResourceMonitorId,
    ) -> impl Future<Output = Result<Option<ResourceRecording>, ResourceMonitorStoreError>> + Send;

    fn delete(
        &self,
        id: &ResourceMonitorId,
    ) -> impl Future<Output = Result<(), ResourceMonitorStoreError>> + Send;
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceRecording {
    pub monitor: ResourceMonitor,
    pub samples: Vec<ResourceSample>,
}

#[derive(Debug, Error)]
#[error("resource monitor storage failed")]
pub struct ResourceMonitorStoreError(#[source] pub anyhow::Error);

#[derive(Debug, Error)]
pub enum AppendResourceSampleError {
    #[error("the resource monitor recording is as large as the store keeps one")]
    Full,
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}
