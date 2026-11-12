use mimux_models::resource_monitors::{
    MonitorTime, RESOURCE_MONITORS_ENDED_RETAINED_MAX, RESOURCE_MONITORS_RUNNING_MAX,
    ResourceMonitorId, ResourceMonitorLabel, ResourceMonitorPlan, ResourceMonitorSchedule,
};
use thiserror::Error;

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug)]
pub struct StartResourceMonitor {
    /// A fresh identity, such as from random bits.
    pub id: ResourceMonitorId,
    pub label: Option<ResourceMonitorLabel>,
    pub schedule: ResourceMonitorSchedule,
    pub now: MonitorTime,
}

#[derive(Debug, Error)]
pub enum StartResourceMonitorError {
    #[error("{running} resource monitors are running, as many as the server allows")]
    LimitReached { running: usize },
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}

/// Creates a recording that starts now, unless as many run as the server allows, and deletes the
/// oldest ended recordings beyond those it keeps and every recording the store cannot read. The
/// caller samples it; concurrent starts must be serialized so they cannot both pass the running
/// limit.
#[cqrsy::command]
pub async fn execute(
    command: StartResourceMonitor,
    store: &impl ResourceMonitorStore,
) -> Result<ResourceMonitorPlan, StartResourceMonitorError> {
    let monitors = store.list().await?;
    let running = monitors
        .iter()
        .filter(|monitor| monitor.ending.is_none())
        .count();
    if running >= RESOURCE_MONITORS_RUNNING_MAX {
        return Err(StartResourceMonitorError::LimitReached { running });
    }
    let expired = monitors
        .iter()
        .filter(|monitor| monitor.ending.is_some())
        .skip(RESOURCE_MONITORS_ENDED_RETAINED_MAX);
    for monitor in expired {
        store.delete(&monitor.plan.id).await?;
    }
    for id in store.list_unreadable().await? {
        store.delete(&id).await?;
    }
    let plan = ResourceMonitorPlan {
        id: command.id,
        label: command.label,
        started_at: command.now,
        schedule: command.schedule,
    };
    store.create(&plan).await?;
    Ok(plan)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::resource_monitors::{
        ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorState,
    };

    use super::*;
    use crate::resource_monitors::{
        fakes::{FakeStore, plan, schedule},
        start_resource_monitor,
    };

    fn start(id: u32) -> StartResourceMonitor {
        StartResourceMonitor {
            id: ResourceMonitorId::from_bits(id),
            label: ResourceMonitorLabel::try_new("tmux".to_owned()).ok(),
            schedule: schedule(),
            now: MonitorTime::from_unix_micros(1_000),
        }
    }

    #[tokio::test]
    async fn a_start_creates_a_running_recording() {
        let store = FakeStore::default();
        let plan = start_resource_monitor::execute(start(7), &store)
            .await
            .unwrap();
        let monitor = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(monitor.plan, plan);
        assert_eq!(monitor.state(), ResourceMonitorState::Running);
    }

    #[tokio::test]
    async fn starts_stop_at_the_running_limit() {
        let store = FakeStore::default();
        for id in 0..u32::try_from(RESOURCE_MONITORS_RUNNING_MAX).unwrap() {
            start_resource_monitor::execute(start(id), &store)
                .await
                .unwrap();
        }
        assert!(matches!(
            start_resource_monitor::execute(start(99), &store).await,
            Err(StartResourceMonitorError::LimitReached {
                running: RESOURCE_MONITORS_RUNNING_MAX
            })
        ));
    }

    #[tokio::test]
    async fn a_start_deletes_the_recordings_the_store_cannot_read() {
        let store = FakeStore::default();
        store.hold_unreadable(ResourceMonitorId::from_bits(5));
        start_resource_monitor::execute(start(7), &store)
            .await
            .unwrap();
        assert_eq!(store.list_unreadable().await.unwrap(), []);
    }

    #[tokio::test]
    async fn a_start_keeps_only_the_newest_ended_recordings() {
        let store = FakeStore::default();
        let ended = u32::try_from(RESOURCE_MONITORS_ENDED_RETAINED_MAX).unwrap() + 2;
        for id in 0..ended {
            store.create(&plan(id, i64::from(id))).await.unwrap();
            store
                .end(
                    &ResourceMonitorId::from_bits(id),
                    ResourceMonitorEnding {
                        reason: ResourceMonitorEndReason::Finished,
                        ended_at: MonitorTime::from_unix_micros(i64::from(id)),
                    },
                )
                .await
                .unwrap();
        }
        start_resource_monitor::execute(start(999), &store)
            .await
            .unwrap();
        let kept = store.list().await.unwrap();
        assert_eq!(kept.len(), RESOURCE_MONITORS_ENDED_RETAINED_MAX + 1);
        assert!(
            store
                .get(&ResourceMonitorId::from_bits(0))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .get(&ResourceMonitorId::from_bits(1))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            store
                .get(&ResourceMonitorId::from_bits(2))
                .await
                .unwrap()
                .is_some()
        );
    }
}
