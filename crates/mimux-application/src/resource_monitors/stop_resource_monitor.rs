use mimux_models::resource_monitors::{
    MonitorTime, ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorId,
};
use thiserror::Error;

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug)]
pub struct StopResourceMonitor {
    pub id: ResourceMonitorId,
    pub now: MonitorTime,
}

#[derive(Debug, Error)]
pub enum StopResourceMonitorError {
    #[error("resource monitor was not found")]
    NotFound,
    #[error("resource monitor is not running")]
    NotRunning,
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}

/// Ends a running recording as stopped. The caller stops sampling it first, so no sample follows
/// the ending.
#[cqrsy::command]
pub async fn execute(
    command: StopResourceMonitor,
    store: &impl ResourceMonitorStore,
) -> Result<(), StopResourceMonitorError> {
    let monitor = store
        .get(&command.id)
        .await?
        .ok_or(StopResourceMonitorError::NotFound)?;
    if monitor.ending.is_some() {
        return Err(StopResourceMonitorError::NotRunning);
    }
    let ending = ResourceMonitorEnding {
        reason: ResourceMonitorEndReason::Stopped,
        ended_at: command.now,
    };
    store.end(&command.id, ending).await?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::resource_monitors::ResourceMonitorState;

    use super::*;
    use crate::resource_monitors::{
        fakes::{FakeStore, plan},
        stop_resource_monitor,
    };

    #[tokio::test]
    async fn a_running_recording_stops_once() {
        let store = FakeStore::default();
        let plan = plan(3, 0);
        store.create(&plan).await.unwrap();
        let stop = || StopResourceMonitor {
            id: plan.id.clone(),
            now: MonitorTime::from_unix_micros(5),
        };
        stop_resource_monitor::execute(stop(), &store)
            .await
            .unwrap();
        let monitor = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(monitor.state(), ResourceMonitorState::Stopped);
        assert_eq!(
            monitor.ending.map(|ending| ending.ended_at),
            Some(MonitorTime::from_unix_micros(5))
        );
        assert!(matches!(
            stop_resource_monitor::execute(stop(), &store).await,
            Err(StopResourceMonitorError::NotRunning)
        ));
        let unknown = StopResourceMonitor {
            id: ResourceMonitorId::from_bits(4),
            now: MonitorTime::from_unix_micros(5),
        };
        assert!(matches!(
            stop_resource_monitor::execute(unknown, &store).await,
            Err(StopResourceMonitorError::NotFound)
        ));
    }
}
