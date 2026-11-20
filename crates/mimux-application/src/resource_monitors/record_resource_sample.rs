use std::time::Duration;

use mimux_models::resource_monitors::{
    MonitorTime, ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorPlan,
    sample::{SampleBaseline, sample_resources},
};
use thiserror::Error;

use super::resource_monitor_store::{
    AppendResourceSampleError, ResourceMonitorStore, ResourceMonitorStoreError,
};
use crate::ports::{ResourceReadError, ResourceReader, TrafficReader};

#[derive(Debug)]
pub struct RecordResourceSample {
    pub plan: ResourceMonitorPlan,
    /// What the recording's previous sample read; absent for its first since it started or
    /// resumed.
    pub baseline: Option<SampleBaseline>,
    pub now: MonitorTime,
}

#[derive(Debug)]
pub struct ResourceSampleRecorded {
    /// For the next sample: the new reading's, or the previous one when reading failed.
    pub baseline: Option<SampleBaseline>,
    pub next: NextResourceSample,
    /// Why this sample was not recorded, or the recording not ended; recording goes on.
    pub failure: Option<RecordResourceSampleError>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextResourceSample {
    After(Duration),
    /// The recording ended: finished at its deadline, or interrupted once the store could keep no
    /// more of its samples.
    Ended(ResourceMonitorEndReason),
}

#[derive(Debug, Error)]
pub enum RecordResourceSampleError {
    #[error(transparent)]
    Read(#[from] ResourceReadError),
    #[error("the recording grew as large as its store keeps one, so it ended")]
    Full,
    #[error(transparent)]
    Store(#[from] ResourceMonitorStoreError),
}

impl From<AppendResourceSampleError> for RecordResourceSampleError {
    fn from(error: AppendResourceSampleError) -> Self {
        match error {
            AppendResourceSampleError::Full => Self::Full,
            AppendResourceSampleError::Store(error) => Self::Store(error),
        }
    }
}

/// Samples the recording now, with the traffic since its previous sample, then ends it once its
/// deadline has come, or as interrupted when the store can keep no more of its samples; otherwise
/// it says when the next sample is due, on the recording's interval grid. Any other failed read or
/// write skips this sample without ending the recording.
#[cqrsy::command]
pub async fn execute(
    command: RecordResourceSample,
    reader: &impl ResourceReader,
    traffic: &impl TrafficReader,
    store: &impl ResourceMonitorStore,
) -> ResourceSampleRecorded {
    let RecordResourceSample {
        plan,
        baseline,
        now,
    } = command;
    let mut failure = None;
    let baseline = match reader.read_resources().await {
        Ok(reading) => {
            let sampled = sample_resources(&reading, baseline.as_ref())
                .with_traffic(traffic.read_traffic(), baseline.as_ref());
            if let Err(error) = store.append_sample(&plan.id, &sampled.sample).await {
                failure = Some(error.into());
            }
            Some(sampled.baseline)
        }
        Err(error) => {
            failure = Some(error.into());
            baseline
        }
    };
    let reason = if matches!(failure, Some(RecordResourceSampleError::Full)) {
        ResourceMonitorEndReason::Interrupted
    } else if now < plan.deadline() {
        return ResourceSampleRecorded {
            baseline,
            next: NextResourceSample::After(
                plan.next_sample_at(now).saturating_duration_since(now),
            ),
            failure,
        };
    } else {
        ResourceMonitorEndReason::Finished
    };
    let ending = ResourceMonitorEnding {
        reason,
        ended_at: now,
    };
    if let Err(error) = store.end(&plan.id, ending).await {
        failure = Some(error.into());
    }
    ResourceSampleRecorded {
        baseline,
        next: NextResourceSample::Ended(reason),
        failure,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::resource_monitors::{
        CpuPercent, ResourceMonitorState, traffic::TrafficUsage,
    };

    use super::*;
    use crate::resource_monitors::{
        fakes::{self, FakeReader, FakeStore, FakeTraffic, plan, reading},
        record_resource_sample,
    };

    #[tokio::test]
    async fn samples_measure_cpu_from_the_previous_reading_until_the_deadline() {
        let plan = plan(1, 0);
        let store = FakeStore::default();
        store.create(&plan).await.unwrap();
        let reader = FakeReader::new([reading(100, 0), reading(130, 1500), reading(160, 1500)]);
        let traffic =
            FakeTraffic::new([fakes::traffic(10), fakes::traffic(25), fakes::traffic(25)]);
        let mut baseline = None;
        let mut nexts = Vec::new();
        for seconds in [0, 30, 120] {
            let recorded = record_resource_sample::execute(
                RecordResourceSample {
                    plan: plan.clone(),
                    baseline: baseline.take(),
                    now: MonitorTime::from_unix_micros(seconds * 1_000_000),
                },
                &reader,
                &traffic,
                &store,
            )
            .await;
            assert!(recorded.failure.is_none(), "{:?}", recorded.failure);
            baseline = recorded.baseline;
            nexts.push(recorded.next);
        }
        assert_eq!(
            nexts,
            [
                NextResourceSample::After(Duration::from_secs(30)),
                NextResourceSample::After(Duration::from_secs(30)),
                NextResourceSample::Ended(ResourceMonitorEndReason::Finished),
            ]
        );
        let shares = store
            .samples(&plan.id)
            .iter()
            .map(|sample| sample.sessions[0].cpu)
            .collect::<Vec<_>>();
        assert_eq!(
            shares,
            [None, CpuPercent::try_new(50.0).ok(), Some(CpuPercent::ZERO)]
        );
        let traffic = store
            .samples(&plan.id)
            .into_iter()
            .map(|sample| sample.traffic)
            .collect::<Vec<_>>();
        assert_eq!(
            traffic,
            [
                None,
                Some(fakes::traffic(15)),
                Some(TrafficUsage::default())
            ]
        );
        let monitor = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(monitor.state(), ResourceMonitorState::Finished);
    }

    #[tokio::test]
    async fn a_recording_its_store_cannot_grow_ends_as_interrupted() {
        let plan = plan(1, 0);
        let store = FakeStore::with_samples_max(1);
        store.create(&plan).await.unwrap();
        let reader = FakeReader::new([reading(100, 0), reading(130, 1500)]);
        let mut recorded = Vec::new();
        for seconds in [0, 30] {
            recorded.push(
                record_resource_sample::execute(
                    RecordResourceSample {
                        plan: plan.clone(),
                        baseline: None,
                        now: MonitorTime::from_unix_micros(seconds * 1_000_000),
                    },
                    &reader,
                    &FakeTraffic::default(),
                    &store,
                )
                .await,
            );
        }
        assert_eq!(
            recorded[1].next,
            NextResourceSample::Ended(ResourceMonitorEndReason::Interrupted)
        );
        assert!(matches!(
            recorded[1].failure,
            Some(RecordResourceSampleError::Full)
        ));
        let monitor = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(monitor.state(), ResourceMonitorState::Interrupted);
        assert_eq!(
            monitor.ending.map(|ending| ending.ended_at),
            Some(MonitorTime::from_unix_micros(30_000_000))
        );
        assert_eq!(monitor.sample_count, 1);
    }

    #[tokio::test]
    async fn a_failed_read_skips_the_sample_and_keeps_the_baseline() {
        let plan = plan(1, 0);
        let store = FakeStore::default();
        store.create(&plan).await.unwrap();
        let recorded = record_resource_sample::execute(
            RecordResourceSample {
                plan: plan.clone(),
                baseline: None,
                now: MonitorTime::from_unix_micros(10_000_000),
            },
            &FakeReader::default(),
            &FakeTraffic::default(),
            &store,
        )
        .await;
        assert!(matches!(
            recorded.failure,
            Some(RecordResourceSampleError::Read(_))
        ));
        assert_eq!(
            recorded.next,
            NextResourceSample::After(Duration::from_secs(20))
        );
        assert_eq!(store.samples(&plan.id), []);
    }
}
