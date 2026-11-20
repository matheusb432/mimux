//! Runs resource monitor recordings: one sampling task per running recording. Shutdown stops the
//! tasks without ending their recordings, so the next server resumes those whose deadline is
//! still ahead.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use mimux_application::resource_monitors::{
    record_resource_sample::{self, NextResourceSample, RecordResourceSample},
    resume_resource_monitors::{self, ResumeResourceMonitors},
    start_resource_monitor::{self, StartResourceMonitor, StartResourceMonitorError},
    stop_resource_monitor::{self, StopResourceMonitor, StopResourceMonitorError},
};
use mimux_infra::resource_monitors::{
    JsonlResourceMonitorStore, OpenResourceMonitorStoreError, ProcResourceReader,
    ResourceMultiplexer, monitor_time_now, random_resource_monitor_id,
};
use mimux_models::resource_monitors::{
    MonitorTime, ProcessId, ResourceMonitorId, ResourceMonitorLabel, ResourceMonitorPlan,
    ResourceMonitorSchedule,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::traffic::TrafficAccounting;

/// The recordings of this server, or why it keeps none.
#[derive(Clone)]
pub(crate) struct ResourceMonitors(Result<Arc<Recorder>, MonitorsUnavailable>);

/// Why a server keeps no recordings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MonitorsUnavailable {
    /// It does not run on Linux, or was composed without monitors.
    Unsupported,
    /// Another server holds the monitors directory this one would use.
    Held { holder: Option<ProcessId> },
    /// The monitors directory could not be opened; the log says why.
    DirectoryFailed,
}

impl MonitorsUnavailable {
    /// What a caller is told, with what to do about it.
    pub(crate) fn message(self) -> String {
        match self {
            Self::Unsupported => "resource monitors are unavailable on this server".to_owned(),
            Self::Held { holder } => {
                let holder = holder.map_or_else(String::new, |pid| format!(" (pid {pid})"));
                format!(
                    "another mimux-server{holder} holds this server's resource monitor \
                     directory; use that server, or stop it and restart this one"
                )
            }
            Self::DirectoryFailed => "the resource monitor directory could not be opened; the \
                                      server log says why"
                .to_owned(),
        }
    }
}

pub(crate) struct Recorder {
    pub(crate) store: JsonlResourceMonitorStore,
    pub(crate) reader: ProcResourceReader,
    pub(crate) traffic: TrafficAccounting,
    running: Mutex<RunningRecordings>,
    /// Serializes starts, so concurrent ones cannot both pass the running limit.
    starts: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct RunningRecordings {
    tasks: HashMap<ResourceMonitorId, RunningRecording>,
    /// Set once the server shuts down, after which nothing starts.
    closed: bool,
}

struct RunningRecording {
    cancellation: CancellationToken,
    task: JoinHandle<()>,
}

/// Why a monitor could not start.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StartError {
    #[error("{}", .0.message())]
    Unavailable(MonitorsUnavailable),
    #[error("the server is shutting down")]
    ShuttingDown,
    #[error(transparent)]
    Start(#[from] StartResourceMonitorError),
    #[error("generating a resource monitor ID failed")]
    Identity(#[source] anyhow::Error),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StopError {
    #[error("{}", .0.message())]
    Unavailable(MonitorsUnavailable),
    #[error(transparent)]
    Stop(#[from] StopResourceMonitorError),
}

impl ResourceMonitors {
    pub(crate) const fn disabled() -> Self {
        Self(Err(MonitorsUnavailable::Unsupported))
    }

    /// Keeps recordings under `directory`, whose lock it holds for the server's life, and
    /// attributes usage to `multiplexer`'s sessions; disabled where the kernel offers no `/proc`
    /// or another server holds the directory.
    pub(crate) fn new(
        directory: PathBuf,
        multiplexer: Option<ResourceMultiplexer>,
        traffic: TrafficAccounting,
    ) -> Self {
        if !cfg!(target_os = "linux") {
            return Self::disabled();
        }
        let store = match JsonlResourceMonitorStore::open(directory) {
            Ok(store) => store,
            Err(error) => {
                let unavailable = match &error {
                    OpenResourceMonitorStoreError::Held { holder, .. } => {
                        MonitorsUnavailable::Held { holder: *holder }
                    }
                    OpenResourceMonitorStoreError::Io { .. } => {
                        MonitorsUnavailable::DirectoryFailed
                    }
                };
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::new(error)),
                    "this server records no resource monitors"
                );
                return Self(Err(unavailable));
            }
        };
        Self(Ok(Arc::new(Recorder {
            store,
            reader: ProcResourceReader::new(multiplexer),
            traffic,
            running: Mutex::default(),
            starts: tokio::sync::Mutex::new(()),
        })))
    }

    pub(crate) fn recorder(&self) -> Result<&Recorder, MonitorsUnavailable> {
        self.0.as_deref().map_err(|unavailable| *unavailable)
    }

    /// Refuses once shutdown began, so every recording it reports started is sampled until
    /// shutdown stops it.
    pub(crate) async fn start(
        &self,
        label: Option<ResourceMonitorLabel>,
        schedule: ResourceMonitorSchedule,
    ) -> Result<ResourceMonitorPlan, StartError> {
        let recorder = self
            .0
            .as_ref()
            .map_err(|unavailable| StartError::Unavailable(*unavailable))?;
        let _turn = recorder.starts.lock().await;
        if recorder.running().closed {
            return Err(StartError::ShuttingDown);
        }
        let plan = start_resource_monitor::execute(
            StartResourceMonitor {
                id: random_resource_monitor_id().map_err(StartError::Identity)?,
                label,
                schedule,
                now: monitor_time_now(),
            },
            &recorder.store,
        )
        .await?;
        tracing::info!(
            monitor = %plan.id,
            duration_seconds = plan.schedule.duration().as_secs(),
            interval_seconds = plan.schedule.interval().as_secs(),
            "resource monitor started"
        );
        Recorder::spawn(recorder, plan.clone());
        Ok(plan)
    }

    /// Stops sampling the recording, then ends it as stopped.
    pub(crate) async fn stop(&self, id: ResourceMonitorId) -> Result<(), StopError> {
        let recorder = self
            .0
            .as_ref()
            .map_err(|unavailable| StopError::Unavailable(*unavailable))?;
        let running = recorder.running().tasks.remove(&id);
        if let Some(running) = running {
            running.cancellation.cancel();
            if let Err(error) = running.task.await {
                tracing::warn!(monitor = %id, %error, "a resource monitor's sampling task failed");
            }
        }
        stop_resource_monitor::execute(
            StopResourceMonitor {
                id: id.clone(),
                now: monitor_time_now(),
            },
            &recorder.store,
        )
        .await?;
        tracing::info!(monitor = %id, "resource monitor stopped");
        Ok(())
    }

    /// Resumes the recordings a previous server left running, and ends those whose deadline
    /// passed meanwhile as interrupted.
    pub(crate) async fn resume(&self) {
        let Ok(recorder) = &self.0 else {
            return;
        };
        let outcome = resume_resource_monitors::execute(
            ResumeResourceMonitors {
                now: monitor_time_now(),
            },
            &recorder.store,
        )
        .await;
        match outcome {
            Ok(outcome) => {
                for id in &outcome.interrupted {
                    tracing::info!(monitor = %id, "resource monitor interrupted");
                }
                for plan in outcome.resumed {
                    tracing::info!(monitor = %plan.id, "resource monitor resumed");
                    Recorder::spawn(recorder, plan);
                }
            }
            Err(error) => tracing::warn!(
                error = format!("{:#}", anyhow::Error::new(error)),
                "resource monitors could not resume"
            ),
        }
    }

    /// Stops every sampling task, leaving its recording to resume, and starts no more; a start
    /// under way finishes first.
    pub(crate) async fn shutdown(&self) {
        let Ok(recorder) = &self.0 else {
            return;
        };
        let _turn = recorder.starts.lock().await;
        let running = {
            let mut running = recorder.running();
            running.closed = true;
            std::mem::take(&mut running.tasks)
        };
        for recording in running.values() {
            recording.cancellation.cancel();
        }
        for (id, recording) in running {
            if let Err(error) = recording.task.await {
                tracing::warn!(monitor = %id, %error, "a resource monitor's sampling task failed");
            }
        }
    }
}

impl Recorder {
    fn running(&self) -> MutexGuard<'_, RunningRecordings> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn spawn(recorder: &Arc<Self>, plan: ResourceMonitorPlan) {
        let mut running = recorder.running();
        if running.closed {
            return;
        }
        let cancellation = CancellationToken::new();
        let id = plan.id.clone();
        let task = tokio::spawn(record(Arc::clone(recorder), plan, cancellation.clone()));
        running
            .tasks
            .insert(id, RunningRecording { cancellation, task });
    }
}

/// Samples `plan` on its schedule until it ends or `cancellation` stops it.
async fn record(
    recorder: Arc<Recorder>,
    plan: ResourceMonitorPlan,
    cancellation: CancellationToken,
) {
    let clock = ScheduleClock::start();
    let mut baseline = None;
    let mut failed = FailedSamples::default();
    loop {
        let sampled = record_resource_sample::execute(
            RecordResourceSample {
                plan: plan.clone(),
                baseline: baseline.take(),
                now: clock.now(),
            },
            &recorder.reader,
            &recorder.traffic,
            &recorder.store,
        )
        .await;
        match sampled.failure {
            Some(failure) if failed.fail() => tracing::warn!(
                monitor = %plan.id,
                error = format!("{:#}", anyhow::Error::new(failure)),
                "a resource monitor sample failed; the log notes when samples succeed again"
            ),
            Some(_) => {}
            None => {
                if let Some(failures) = failed.succeed() {
                    tracing::info!(
                        monitor = %plan.id,
                        failures,
                        "resource monitor samples succeed again"
                    );
                }
            }
        }
        baseline = sampled.baseline;
        let wait = match sampled.next {
            NextResourceSample::After(wait) => wait,
            NextResourceSample::Ended(reason) => {
                tracing::info!(
                    monitor = %plan.id,
                    ?reason,
                    failures = failed.0,
                    "resource monitor ended"
                );
                break;
            }
        };
        tokio::select! {
            () = cancellation.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
    recorder.running().tasks.remove(&plan.id);
}

/// A recording's failed samples in a row, so the log notes the first and the recovery rather
/// than each one.
#[derive(Debug, Default)]
struct FailedSamples(u32);

impl FailedSamples {
    /// Counts a failure, telling whether it is the first in a row.
    const fn fail(&mut self) -> bool {
        self.0 = self.0.saturating_add(1);
        self.0 == 1
    }

    /// Ends a run of failures, telling how many there were.
    fn succeed(&mut self) -> Option<u32> {
        (self.0 > 0).then(|| std::mem::take(&mut self.0))
    }
}

/// The wall-clock time sampling began, advanced by the monotonic clock since, so stepping the
/// system clock neither stretches nor shortens a recording's schedule.
struct ScheduleClock {
    began: Instant,
    began_at: MonitorTime,
}

impl ScheduleClock {
    fn start() -> Self {
        Self {
            began: Instant::now(),
            began_at: monitor_time_now(),
        }
    }

    fn now(&self) -> MonitorTime {
        self.began_at.saturating_add(self.began.elapsed())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::time::Duration;

    use mimux_application::resource_monitors::resource_monitor_store::ResourceMonitorStore as _;

    use super::*;

    #[test]
    fn a_run_of_failed_samples_is_noted_at_its_first_failure_and_its_recovery() {
        let mut failed = FailedSamples::default();
        assert_eq!(failed.succeed(), None);
        assert!(failed.fail());
        assert!(!failed.fail());
        assert!(!failed.fail());
        assert_eq!(failed.succeed(), Some(3));
        assert_eq!(failed.succeed(), None);
        assert!(failed.fail());
    }

    #[tokio::test]
    async fn a_start_after_shutdown_began_is_refused_and_records_nothing() {
        let root = tempfile::tempdir().unwrap();
        let monitors = ResourceMonitors::new(
            root.path().join("monitors"),
            None,
            TrafficAccounting::default(),
        );
        monitors.shutdown().await;
        let schedule =
            ResourceMonitorSchedule::try_new(Duration::from_mins(1), Some(Duration::from_secs(5)))
                .unwrap();
        assert!(matches!(
            monitors.start(None, schedule).await,
            Err(StartError::ShuttingDown)
        ));
        let recorder = monitors.recorder().unwrap();
        assert_eq!(recorder.store.list().await.unwrap(), []);
    }
}
