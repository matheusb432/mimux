#![allow(clippy::unwrap_used, reason = "test fakes")]

use std::{
    collections::{HashMap, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mimux_models::{
    SessionName,
    resource_monitors::{
        MemoryBytes, MonitorTime, ProcessCommand, ProcessId, ResourceMonitor,
        ResourceMonitorEnding, ResourceMonitorId, ResourceMonitorPlan, ResourceMonitorSchedule,
        reading::{
            LoadAverage, MultiplexerLayout, MultiplexerReading, PaneReading, ProcessReading,
            ResourceReading, SystemUsage, TmuxReading,
        },
        sample::ResourceSample,
        traffic::{TrafficBytes, TrafficClient, TrafficStreamKind, TrafficUsage},
    },
};

use super::resource_monitor_store::{
    AppendResourceSampleError, ResourceMonitorStore, ResourceMonitorStoreError, ResourceRecording,
};
use crate::ports::{ResourceReadError, ResourceReader, TrafficReader};

/// A tally of `sent` terminal bytes to a local client.
pub(crate) fn traffic(sent: u64) -> TrafficUsage {
    let mut usage = TrafficUsage::default();
    usage.add_stream(
        &TrafficClient::Local,
        TrafficStreamKind::Terminal,
        TrafficBytes { sent, received: 0 },
    );
    usage
}

pub(crate) fn schedule() -> ResourceMonitorSchedule {
    ResourceMonitorSchedule::try_new(Duration::from_mins(2), Some(Duration::from_secs(30))).unwrap()
}

pub(crate) fn plan(id: u32, started_at_micros: i64) -> ResourceMonitorPlan {
    ResourceMonitorPlan {
        id: ResourceMonitorId::from_bits(id),
        label: None,
        started_at: MonitorTime::from_unix_micros(started_at_micros),
        schedule: schedule(),
    }
}

/// A reading at `seconds` since boot of one session whose pane's process used `cpu_ticks`.
pub(crate) fn reading(seconds: u64, cpu_ticks: u64) -> ResourceReading {
    ResourceReading {
        read_at: MonitorTime::from_unix_micros(i64::try_from(seconds).unwrap() * 1_000_000),
        uptime: Duration::from_secs(seconds),
        ticks_per_second: 100,
        processes: vec![
            ProcessReading {
                pid: ProcessId::new(10),
                parent_pid: ProcessId::new(1),
                started_after_boot_ticks: 0,
                command: ProcessCommand::new("tmux: server".to_owned()),
                cpu_ticks: 0,
                reaped_children_cpu_ticks: 0,
                rss: MemoryBytes::MIB,
                threads: 1,
            },
            ProcessReading {
                pid: ProcessId::new(20),
                parent_pid: ProcessId::new(10),
                started_after_boot_ticks: 0,
                command: ProcessCommand::new("cargo".to_owned()),
                cpu_ticks,
                reaped_children_cpu_ticks: 0,
                rss: MemoryBytes::GIB,
                threads: 4,
            },
        ],
        multiplexer: MultiplexerLayout::Read(MultiplexerReading::Tmux(TmuxReading {
            server_pid: ProcessId::new(10),
            panes: vec![PaneReading {
                session: SessionName::try_new("work".to_owned()).unwrap(),
                pid: ProcessId::new(20),
            }],
            clients: Vec::new(),
        })),
        mimux_server_pid: ProcessId::new(30),
        system: SystemUsage {
            cpu_count: 4,
            load_average: LoadAverage {
                one_minute: 1.0,
                five_minutes: 1.0,
                fifteen_minutes: 1.0,
            },
            memory_total: MemoryBytes::GIB.saturating_mul(8),
            memory_available: MemoryBytes::GIB.saturating_mul(4),
        },
    }
}

/// Hands out its readings in order, failing once they run out.
/// Hands out its tallies in order, then empty ones.
#[derive(Default)]
pub(crate) struct FakeTraffic(Mutex<VecDeque<TrafficUsage>>);

impl FakeTraffic {
    pub(crate) fn new(tallies: impl IntoIterator<Item = TrafficUsage>) -> Self {
        Self(Mutex::new(tallies.into_iter().collect()))
    }
}

impl TrafficReader for FakeTraffic {
    fn read_traffic(&self) -> TrafficUsage {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .unwrap_or_default()
    }
}

#[derive(Default)]
pub(crate) struct FakeReader(Mutex<VecDeque<ResourceReading>>);

impl FakeReader {
    pub(crate) fn new(readings: impl IntoIterator<Item = ResourceReading>) -> Self {
        Self(Mutex::new(readings.into_iter().collect()))
    }
}

impl ResourceReader for FakeReader {
    fn read_resources(&self) -> impl Future<Output = Result<ResourceReading, ResourceReadError>> {
        std::future::ready(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .ok_or_else(|| ResourceReadError::Failed(anyhow::anyhow!("no reading left"))),
        )
    }
}

#[derive(Default)]
pub(crate) struct FakeStore {
    recordings: Mutex<HashMap<ResourceMonitorId, ResourceRecording>>,
    unreadable: Mutex<Vec<ResourceMonitorId>>,
    /// How many samples one recording holds before appends fail as full; unbounded when absent.
    samples_max: Option<usize>,
}

impl FakeStore {
    pub(crate) fn with_samples_max(samples_max: usize) -> Self {
        Self {
            samples_max: Some(samples_max),
            ..Self::default()
        }
    }

    /// Holds a recording under `id` that it cannot read.
    pub(crate) fn hold_unreadable(&self, id: ResourceMonitorId) {
        lock(&self.unreadable).push(id);
    }

    pub(crate) fn samples(&self, id: &ResourceMonitorId) -> Vec<ResourceSample> {
        self.recordings()
            .get(id)
            .map_or_default(|recording| recording.samples.clone())
    }

    fn recordings(&self) -> MutexGuard<'_, HashMap<ResourceMonitorId, ResourceRecording>> {
        lock(&self.recordings)
    }

    fn update(
        &self,
        id: &ResourceMonitorId,
        change: impl FnOnce(&mut ResourceRecording),
    ) -> Result<(), ResourceMonitorStoreError> {
        let mut recordings = self.recordings();
        let recording = recordings
            .get_mut(id)
            .ok_or_else(|| ResourceMonitorStoreError(anyhow::anyhow!("no recording {id}")))?;
        change(recording);
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

type StoreResult<T> = Result<T, ResourceMonitorStoreError>;

impl ResourceMonitorStore for FakeStore {
    fn create(&self, plan: &ResourceMonitorPlan) -> impl Future<Output = StoreResult<()>> {
        let mut recordings = self.recordings();
        let created = if recordings.contains_key(&plan.id) {
            Err(ResourceMonitorStoreError(anyhow::anyhow!("exists")))
        } else {
            recordings.insert(
                plan.id.clone(),
                ResourceRecording {
                    monitor: ResourceMonitor {
                        plan: plan.clone(),
                        ending: None,
                        sample_count: 0,
                        last_sample_at: None,
                    },
                    samples: Vec::new(),
                },
            );
            Ok(())
        };
        std::future::ready(created)
    }

    fn append_sample(
        &self,
        id: &ResourceMonitorId,
        sample: &ResourceSample,
    ) -> impl Future<Output = Result<(), AppendResourceSampleError>> {
        let full = self
            .samples_max
            .is_some_and(|samples_max| self.samples(id).len() >= samples_max);
        let appended = if full {
            Err(AppendResourceSampleError::Full)
        } else {
            self.update(id, |recording| {
                recording.monitor.sample_count += 1;
                recording.monitor.last_sample_at = Some(sample.sampled_at);
                recording.samples.push(sample.clone());
            })
            .map_err(AppendResourceSampleError::from)
        };
        std::future::ready(appended)
    }

    fn end(
        &self,
        id: &ResourceMonitorId,
        ending: ResourceMonitorEnding,
    ) -> impl Future<Output = StoreResult<()>> {
        std::future::ready(self.update(id, |recording| recording.monitor.ending = Some(ending)))
    }

    fn list(&self) -> impl Future<Output = StoreResult<Vec<ResourceMonitor>>> {
        let mut monitors = self
            .recordings()
            .values()
            .map(|recording| recording.monitor.clone())
            .collect::<Vec<_>>();
        monitors.sort_by_key(|monitor| std::cmp::Reverse(monitor.plan.started_at));
        std::future::ready(Ok(monitors))
    }

    fn list_unreadable(&self) -> impl Future<Output = StoreResult<Vec<ResourceMonitorId>>> {
        std::future::ready(Ok(lock(&self.unreadable).clone()))
    }

    fn get(
        &self,
        id: &ResourceMonitorId,
    ) -> impl Future<Output = StoreResult<Option<ResourceMonitor>>> {
        std::future::ready(Ok(self
            .recordings()
            .get(id)
            .map(|recording| recording.monitor.clone())))
    }

    fn read(
        &self,
        id: &ResourceMonitorId,
    ) -> impl Future<Output = StoreResult<Option<ResourceRecording>>> {
        std::future::ready(Ok(self.recordings().get(id).cloned()))
    }

    fn delete(&self, id: &ResourceMonitorId) -> impl Future<Output = StoreResult<()>> {
        self.recordings().remove(id);
        lock(&self.unreadable).retain(|unreadable| unreadable != id);
        std::future::ready(Ok(()))
    }
}
