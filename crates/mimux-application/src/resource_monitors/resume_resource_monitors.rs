use mimux_models::resource_monitors::{
    MonitorTime, ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorId,
    ResourceMonitorPlan,
};

use super::resource_monitor_store::{ResourceMonitorStore, ResourceMonitorStoreError};

#[derive(Debug)]
pub struct ResumeResourceMonitors {
    pub now: MonitorTime,
}

#[derive(Debug, Default)]
pub struct ResumedResourceMonitors {
    /// Recordings whose deadline is still ahead, which the caller samples again.
    pub resumed: Vec<ResourceMonitorPlan>,
    /// Recordings whose deadline passed while no server sampled them, now ended as interrupted.
    pub interrupted: Vec<ResourceMonitorId>,
}

/// Picks up the recordings a previous server left without an ending, as when it shut down
/// mid-recording: those before their deadline resume, and the rest end as interrupted at their
/// last sample.
#[cqrsy::command]
pub async fn execute(
    command: ResumeResourceMonitors,
    store: &impl ResourceMonitorStore,
) -> Result<ResumedResourceMonitors, ResourceMonitorStoreError> {
    let mut outcome = ResumedResourceMonitors::default();
    for monitor in store.list().await? {
        if monitor.ending.is_some() {
            continue;
        }
        if command.now < monitor.plan.deadline() {
            outcome.resumed.push(monitor.plan);
            continue;
        }
        let ending = ResourceMonitorEnding {
            reason: ResourceMonitorEndReason::Interrupted,
            ended_at: monitor.last_sample_at.unwrap_or(monitor.plan.started_at),
        };
        store.end(&monitor.plan.id, ending).await?;
        outcome.interrupted.push(monitor.plan.id);
    }
    Ok(outcome)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::resource_monitors::ResourceMonitorState;

    use super::*;
    use crate::resource_monitors::{
        fakes::{FakeStore, plan},
        resume_resource_monitors,
    };

    #[tokio::test]
    async fn unended_recordings_resume_before_their_deadline_and_are_interrupted_after() {
        let store = FakeStore::default();
        // Two minutes long, started at zero, one minute ago, and long ago.
        let current = plan(1, 60_000_000);
        let lapsed = plan(2, 0);
        let ended = plan(3, 30_000_000);
        for plan in [&current, &lapsed, &ended] {
            store.create(plan).await.unwrap();
        }
        store
            .end(
                &ended.id,
                ResourceMonitorEnding {
                    reason: ResourceMonitorEndReason::Stopped,
                    ended_at: MonitorTime::from_unix_micros(40_000_000),
                },
            )
            .await
            .unwrap();
        let outcome = resume_resource_monitors::execute(
            ResumeResourceMonitors {
                now: MonitorTime::from_unix_micros(150_000_000),
            },
            &store,
        )
        .await
        .unwrap();
        assert_eq!(outcome.resumed, [current]);
        assert_eq!(outcome.interrupted, std::slice::from_ref(&lapsed.id));
        let lapsed = store.get(&lapsed.id).await.unwrap().unwrap();
        assert_eq!(lapsed.state(), ResourceMonitorState::Interrupted);
        assert_eq!(
            lapsed.ending.map(|ending| ending.ended_at),
            Some(lapsed.plan.started_at)
        );
        let ended = store.get(&ended.id).await.unwrap().unwrap();
        assert_eq!(ended.state(), ResourceMonitorState::Stopped);
    }
}
