//! One JSON Lines file per recording, `<id>.jsonl`: a `monitor` line with the plan, a `sample`
//! line per sample, and an `ended` line once it ends. The store reads every recording's summary
//! from its file once and keeps it current through its own writes, which the directory lock makes
//! the only ones, so listings read no files.

use std::{
    collections::{BTreeSet, HashMap},
    fs::{File, OpenOptions},
    io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Context as _, bail};
use mimux_application::resource_monitors::resource_monitor_store::{
    AppendResourceSampleError, ResourceMonitorStore, ResourceMonitorStoreError, ResourceRecording,
};
use mimux_models::{
    SessionName,
    resource_monitors::{
        CpuPercent, MemoryBytes, MonitorTime, ProcessCommand, ProcessId, ResourceMonitor,
        ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorId, ResourceMonitorLabel,
        ResourceMonitorPlan, ResourceMonitorSchedule,
        reading::{LoadAverage, SystemUsage},
        sample::{
            MultiplexerCompanions, MultiplexerServerUsage, ProcessGroupUsage, ProcessUsage,
            ResourceSample, SESSIONS_PER_SAMPLE_MAX, SessionUsage, TOP_PROCESSES_PER_SESSION_MAX,
        },
    },
    system_settings::TerminalMultiplexer,
};
use serde::{Deserialize, Serialize};

use super::directory_lock::{DirectoryLock, OpenResourceMonitorStoreError};

mod traffic_lines;

const FORMAT_VERSION: u32 = 1;
const EXTENSION: &str = "jsonl";
/// Bounds what reading one recording holds in memory; a schedule's samples stay below it, and a
/// recording that would outgrow it takes no more.
const RECORDING_BYTES_MAX: u64 = 64 * 1024 * 1024;
/// What samples leave of [`RECORDING_BYTES_MAX`] for the `ended` line.
const ENDED_LINE_BYTES_RESERVED: u64 = 1024;
const LINE_BYTES_MAX: u64 = 1024 * 1024;
/// The end of a file read to find its last line.
const TAIL_BYTES: u64 = 64 * 1024;
/// Bounds the files read from a directory holding unexpected ones.
const FILES_LISTED_MAX: usize = 256;

/// Keeps recordings as files in one directory, whose lock it holds while any clone lives.
#[derive(Clone, Debug)]
pub struct JsonlResourceMonitorStore {
    directory: Arc<StoreDirectory>,
}

#[derive(Debug)]
struct StoreDirectory {
    path: PathBuf,
    /// Read from the files on first use; each write updates it while holding it.
    summaries: Mutex<Option<Summaries>>,
    _lock: DirectoryLock,
}

#[derive(Debug, Default)]
struct Summaries {
    readable: HashMap<ResourceMonitorId, ResourceMonitor>,
    unreadable: BTreeSet<ResourceMonitorId>,
}

impl Summaries {
    /// The running recording `id`, which takes samples and an ending.
    fn running(&mut self, id: &ResourceMonitorId) -> anyhow::Result<&mut ResourceMonitor> {
        let monitor = self
            .readable
            .get_mut(id)
            .with_context(|| format!("no resource monitor recording {id}"))?;
        if monitor.ending.is_some() {
            bail!("resource monitor recording {id} ended");
        }
        Ok(monitor)
    }
}

impl JsonlResourceMonitorStore {
    /// Creates `directory` and takes its lock, failing while another store holds it.
    pub fn open(directory: PathBuf) -> Result<Self, OpenResourceMonitorStoreError> {
        let lock = DirectoryLock::acquire(&directory)?;
        Ok(Self {
            directory: Arc::new(StoreDirectory {
                path: directory,
                summaries: Mutex::default(),
                _lock: lock,
            }),
        })
    }

    /// Runs `work` on a blocking thread with the summaries, so a write and the summary it changes
    /// complete together even when the caller stops waiting.
    async fn with_summaries<T: Send + 'static>(
        &self,
        work: impl FnOnce(&StoreDirectory, &mut Summaries) -> anyhow::Result<T> + Send + 'static,
    ) -> Result<T, ResourceMonitorStoreError> {
        let directory = Arc::clone(&self.directory);
        blocking(move || {
            let mut summaries = directory
                .summaries
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let loaded = match summaries.take() {
                Some(loaded) => loaded,
                None => load(&directory.path)?,
            };
            work(&directory, summaries.insert(loaded))
        })
        .await
    }
}

impl StoreDirectory {
    fn recording_path(&self, id: &ResourceMonitorId) -> PathBuf {
        self.path.join(format!("{id}.{EXTENSION}"))
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ResourceMonitorStoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ResourceMonitorStoreError(error.into()))?
        .map_err(ResourceMonitorStoreError)
}

impl ResourceMonitorStore for JsonlResourceMonitorStore {
    async fn create(&self, plan: &ResourceMonitorPlan) -> Result<(), ResourceMonitorStoreError> {
        let line = encode(&RecordLine::Monitor(MonitorLine::from(plan)))?;
        let plan = plan.clone();
        self.with_summaries(move |directory, summaries| {
            let path = directory.recording_path(&plan.id);
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .with_context(|| format!("creating {}", path.display()))?;
            file.write_all(&line)
                .with_context(|| format!("writing {}", path.display()))?;
            summaries.readable.insert(
                plan.id.clone(),
                ResourceMonitor {
                    plan,
                    ending: None,
                    sample_count: 0,
                    last_sample_at: None,
                },
            );
            Ok(())
        })
        .await
    }

    async fn append_sample(
        &self,
        id: &ResourceMonitorId,
        sample: &ResourceSample,
    ) -> Result<(), AppendResourceSampleError> {
        let line = encode(&RecordLine::Sample(SampleLine::from(sample)))?;
        let id = id.clone();
        let sampled_at = sample.sampled_at;
        let appended = self
            .with_summaries(move |directory, summaries| {
                let monitor = summaries.running(&id)?;
                let appended = append(
                    &directory.recording_path(&id),
                    &line,
                    RECORDING_BYTES_MAX - ENDED_LINE_BYTES_RESERVED,
                )?;
                if appended == Appended::Written {
                    monitor.sample_count = monitor.sample_count.saturating_add(1);
                    monitor.last_sample_at = Some(sampled_at);
                }
                Ok(appended)
            })
            .await?;
        match appended {
            Appended::Written => Ok(()),
            Appended::Full => Err(AppendResourceSampleError::Full),
        }
    }

    async fn end(
        &self,
        id: &ResourceMonitorId,
        ending: ResourceMonitorEnding,
    ) -> Result<(), ResourceMonitorStoreError> {
        let id = id.clone();
        self.with_summaries(move |directory, summaries| {
            let monitor = summaries.running(&id)?;
            let line = encode(&RecordLine::Ended(EndedLine {
                reason: EndReasonLine::from(ending.reason),
                at: ending.ended_at.unix_micros(),
                samples: monitor.sample_count,
                last_sample_at: monitor.last_sample_at.map(MonitorTime::unix_micros),
            }))
            .map_err(|error| error.0)?;
            let path = directory.recording_path(&id);
            if append(&path, &line, RECORDING_BYTES_MAX)? == Appended::Full {
                bail!("{} has no room left for its ending", path.display());
            }
            monitor.ending = Some(ending);
            Ok(())
        })
        .await
    }

    async fn list(&self) -> Result<Vec<ResourceMonitor>, ResourceMonitorStoreError> {
        self.with_summaries(|_, summaries| {
            let mut monitors = summaries.readable.values().cloned().collect::<Vec<_>>();
            monitors.sort_by(|left, right| {
                right
                    .plan
                    .started_at
                    .cmp(&left.plan.started_at)
                    .then_with(|| left.plan.id.cmp(&right.plan.id))
            });
            Ok(monitors)
        })
        .await
    }

    async fn list_unreadable(&self) -> Result<Vec<ResourceMonitorId>, ResourceMonitorStoreError> {
        self.with_summaries(|_, summaries| Ok(summaries.unreadable.iter().cloned().collect()))
            .await
    }

    async fn get(
        &self,
        id: &ResourceMonitorId,
    ) -> Result<Option<ResourceMonitor>, ResourceMonitorStoreError> {
        let id = id.clone();
        self.with_summaries(move |_, summaries| Ok(summaries.readable.get(&id).cloned()))
            .await
    }

    async fn read(
        &self,
        id: &ResourceMonitorId,
    ) -> Result<Option<ResourceRecording>, ResourceMonitorStoreError> {
        let id = id.clone();
        let path = self
            .with_summaries(move |directory, summaries| {
                Ok(summaries
                    .readable
                    .contains_key(&id)
                    .then(|| directory.recording_path(&id)))
            })
            .await?;
        let Some(path) = path else {
            return Ok(None);
        };
        blocking(move || read_recording(&path).map(Some)).await
    }

    async fn delete(&self, id: &ResourceMonitorId) -> Result<(), ResourceMonitorStoreError> {
        let id = id.clone();
        self.with_summaries(move |directory, summaries| {
            let path = directory.recording_path(&id);
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error).with_context(|| format!("deleting {}", path.display()));
                }
                _ => {}
            }
            summaries.readable.remove(&id);
            summaries.unreadable.remove(&id);
            Ok(())
        })
        .await
    }
}

fn encode(line: &RecordLine) -> Result<Vec<u8>, ResourceMonitorStoreError> {
    let mut bytes =
        serde_json::to_vec(line).map_err(|error| ResourceMonitorStoreError(error.into()))?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Appended {
    Written,
    /// The file would have outgrown its bound, so it holds nothing more.
    Full,
}

/// Writes the line in one append, so a concurrent reader sees it whole or not at all, after
/// ending a last line that a crash cut short; refuses it when the file would outgrow
/// `file_bytes_max`.
fn append(path: &Path, line: &[u8], file_bytes_max: u64) -> anyhow::Result<Appended> {
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let length = file.metadata()?.len();
    let mut last_byte = *b"\n";
    if length > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last_byte)?;
    }
    let bytes = if last_byte == *b"\n" {
        line.to_vec()
    } else {
        [b"\n", line].concat()
    };
    if length.saturating_add(bytes.len() as u64) > file_bytes_max {
        return Ok(Appended::Full);
    }
    file.write_all(&bytes)
        .with_context(|| format!("appending to {}", path.display()))?;
    Ok(Appended::Written)
}

/// Summarizes every recording in `directory`, setting aside those it cannot read.
fn load(directory: &Path) -> anyhow::Result<Summaries> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Summaries::default());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("listing {}", directory.display()));
        }
    };
    let mut summaries = Summaries::default();
    for entry in entries.take(FILES_LISTED_MAX) {
        let path = entry?.path();
        let id = path
            .extension()
            .filter(|extension| *extension == EXTENSION)
            .and(path.file_stem())
            .and_then(|stem| stem.to_str())
            .and_then(|stem| ResourceMonitorId::try_new(stem.to_owned()).ok());
        let Some(id) = id else {
            continue;
        };
        match summarize(&path) {
            Ok(monitor) if monitor.plan.id == id => {
                summaries.readable.insert(id, monitor);
            }
            outcome => {
                let error = outcome.map_or_else(
                    |error| format!("{error:#}"),
                    |monitor| format!("it holds recording {}", monitor.plan.id),
                );
                tracing::warn!(
                    path = %path.display(),
                    error,
                    "an unreadable resource monitor recording waits for the next start to delete it"
                );
                summaries.unreadable.insert(id);
            }
        }
    }
    Ok(summaries)
}

/// Reads a recording's summary from its plan and its `ended` line once it ended, and from every
/// sample while it runs.
fn summarize(path: &Path) -> anyhow::Result<ResourceMonitor> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let length = file.metadata()?.len();
    let mut reader = BufReader::new(&mut file);
    let mut header = Vec::new();
    (&mut reader)
        .take(LINE_BYTES_MAX)
        .read_until(b'\n', &mut header)?;
    let RecordLine::Monitor(header) = serde_json::from_slice(&header)
        .with_context(|| format!("reading the plan in {}", path.display()))?
    else {
        bail!("{} does not start with a plan", path.display());
    };
    let plan = header.into_plan()?;
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))?;
    let mut tail = Vec::new();
    (&mut file).take(TAIL_BYTES).read_to_end(&mut tail)?;
    let last_line = tail
        .trim_suffix(b"\n")
        .rsplit(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    if let Ok(RecordLine::Ended(ended)) = serde_json::from_slice::<RecordLine>(last_line) {
        return Ok(ResourceMonitor {
            plan,
            ending: Some(ended.ending()),
            sample_count: ended.samples,
            last_sample_at: ended.last_sample_at.map(MonitorTime::from_unix_micros),
        });
    }
    read_recording(path).map(|recording| recording.monitor)
}

/// Reads every sample, skipping lines a crash cut short, and how the recording ended.
fn read_recording(path: &Path) -> anyhow::Result<ResourceRecording> {
    let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    if file.metadata()?.len() > RECORDING_BYTES_MAX {
        bail!("{} exceeds its size bound", path.display());
    }
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut plan = None;
    let mut samples = Vec::new();
    let mut ending = None;
    let mut damaged = 0_u32;
    loop {
        line.clear();
        let read = (&mut reader)
            .take(LINE_BYTES_MAX)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        match (serde_json::from_slice::<RecordLine>(&line), &plan) {
            (Ok(RecordLine::Monitor(header)), None) => plan = Some(header.into_plan()?),
            (_, None) => bail!("{} does not start with a plan", path.display()),
            (Ok(RecordLine::Sample(sample)), Some(_)) => match sample.into_sample() {
                Ok(sample) => samples.push(sample),
                Err(_) => damaged += 1,
            },
            (Ok(RecordLine::Ended(ended)), Some(_)) => {
                ending = Some(ended.ending());
                break;
            }
            (Ok(RecordLine::Monitor(_)) | Err(_), Some(_)) => damaged += 1,
        }
    }
    if damaged > 0 {
        tracing::warn!(
            path = %path.display(),
            damaged,
            "skipped damaged lines in a resource monitor recording"
        );
    }
    let plan = plan.with_context(|| format!("{} is empty", path.display()))?;
    Ok(ResourceRecording {
        monitor: ResourceMonitor {
            plan,
            ending,
            sample_count: u32::try_from(samples.len()).unwrap_or(u32::MAX),
            last_sample_at: samples.last().map(|sample| sample.sampled_at),
        },
        samples,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RecordLine {
    Monitor(MonitorLine),
    Sample(SampleLine),
    Ended(EndedLine),
}

#[derive(Deserialize, Serialize)]
struct MonitorLine {
    version: u32,
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    started_at: i64,
    duration_millis: u64,
    interval_millis: u64,
}

impl From<&ResourceMonitorPlan> for MonitorLine {
    fn from(plan: &ResourceMonitorPlan) -> Self {
        Self {
            version: FORMAT_VERSION,
            id: plan.id.to_string(),
            label: plan.label.as_ref().map(ToString::to_string),
            started_at: plan.started_at.unix_micros(),
            duration_millis: millis(plan.schedule.duration()),
            interval_millis: millis(plan.schedule.interval()),
        }
    }
}

impl MonitorLine {
    fn into_plan(self) -> anyhow::Result<ResourceMonitorPlan> {
        if self.version != FORMAT_VERSION {
            bail!("recording format {} is not {FORMAT_VERSION}", self.version);
        }
        Ok(ResourceMonitorPlan {
            id: ResourceMonitorId::try_new(self.id)?,
            label: self.label.map(ResourceMonitorLabel::try_new).transpose()?,
            started_at: MonitorTime::from_unix_micros(self.started_at),
            schedule: ResourceMonitorSchedule::try_new(
                Duration::from_millis(self.duration_millis),
                Some(Duration::from_millis(self.interval_millis)),
            )?,
        })
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[derive(Deserialize, Serialize)]
struct EndedLine {
    reason: EndReasonLine,
    at: i64,
    samples: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sample_at: Option<i64>,
}

impl EndedLine {
    fn ending(&self) -> ResourceMonitorEnding {
        ResourceMonitorEnding {
            reason: match self.reason {
                EndReasonLine::Finished => ResourceMonitorEndReason::Finished,
                EndReasonLine::Stopped => ResourceMonitorEndReason::Stopped,
                EndReasonLine::Interrupted => ResourceMonitorEndReason::Interrupted,
            },
            ended_at: MonitorTime::from_unix_micros(self.at),
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum EndReasonLine {
    Finished,
    Stopped,
    Interrupted,
}

impl From<ResourceMonitorEndReason> for EndReasonLine {
    fn from(reason: ResourceMonitorEndReason) -> Self {
        match reason {
            ResourceMonitorEndReason::Finished => Self::Finished,
            ResourceMonitorEndReason::Stopped => Self::Stopped,
            ResourceMonitorEndReason::Interrupted => Self::Interrupted,
        }
    }
}

/// Holds at most one multiplexer's server or unread flag.
#[derive(Deserialize, Serialize)]
struct SampleLine {
    at: i64,
    #[serde(default, skip_serializing_if = "is_false")]
    tmux_unread: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    herdr_core_unread: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tmux_server: Option<TmuxServerLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    herdr_core: Option<HerdrCoreLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sessions: Vec<SessionLine>,
    #[serde(default, skip_serializing_if = "is_zero")]
    sessions_omitted: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mimux_server: Option<GroupLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mimux_gui: Option<GroupLine>,
    system: SystemLine,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    traffic: Option<Vec<traffic_lines::ClientTrafficLine>>,
}

#[derive(Deserialize, Serialize)]
struct TmuxServerLine {
    pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<f32>,
    rss: u64,
    threads: u32,
    clients: u32,
    control_clients: u32,
}

#[derive(Deserialize, Serialize)]
struct HerdrCoreLine {
    pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<f32>,
    rss: u64,
    threads: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    holders: Option<GroupLine>,
}

#[derive(Deserialize, Serialize)]
struct SessionLine {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<f32>,
    rss: u64,
    processes: u32,
    panes: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clients: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    top: Vec<ProcessLine>,
}

#[derive(Deserialize, Serialize)]
struct ProcessLine {
    pid: u32,
    command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<f32>,
    rss: u64,
}

#[derive(Deserialize, Serialize)]
struct GroupLine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu: Option<f32>,
    rss: u64,
    processes: u32,
}

#[derive(Deserialize, Serialize)]
struct SystemLine {
    cpus: u32,
    load: [f32; 3],
    memory_total: u64,
    memory_available: u64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes skipped fields by reference"
)]
const fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes skipped fields by reference"
)]
const fn is_false(value: &bool) -> bool {
    !*value
}

fn share(cpu: Option<CpuPercent>) -> Option<f32> {
    cpu.map(CpuPercent::get)
}

fn decode_share(cpu: Option<f32>) -> anyhow::Result<Option<CpuPercent>> {
    Ok(cpu.map(CpuPercent::try_new).transpose()?)
}

impl From<&ProcessGroupUsage> for GroupLine {
    fn from(group: &ProcessGroupUsage) -> Self {
        Self {
            cpu: share(group.cpu),
            rss: group.rss.get(),
            processes: group.processes,
        }
    }
}

impl GroupLine {
    fn into_usage(self) -> anyhow::Result<ProcessGroupUsage> {
        Ok(ProcessGroupUsage {
            cpu: decode_share(self.cpu)?,
            rss: MemoryBytes::new(self.rss),
            processes: self.processes,
        })
    }
}

impl From<&ResourceSample> for SampleLine {
    fn from(sample: &ResourceSample) -> Self {
        let system = sample.system;
        let (tmux_server, herdr_core) = match &sample.multiplexer_server {
            Some(server) => match &server.companions {
                MultiplexerCompanions::Tmux {
                    clients,
                    control_clients,
                } => (
                    Some(TmuxServerLine {
                        pid: server.pid.get(),
                        cpu: share(server.cpu),
                        rss: server.rss.get(),
                        threads: server.threads,
                        clients: *clients,
                        control_clients: *control_clients,
                    }),
                    None,
                ),
                MultiplexerCompanions::HerdrCore { holders } => (
                    None,
                    Some(HerdrCoreLine {
                        pid: server.pid.get(),
                        cpu: share(server.cpu),
                        rss: server.rss.get(),
                        threads: server.threads,
                        holders: holders.as_ref().map(GroupLine::from),
                    }),
                ),
            },
            None => (None, None),
        };
        Self {
            at: sample.sampled_at.unix_micros(),
            tmux_unread: sample.multiplexer_unread == Some(TerminalMultiplexer::Tmux),
            herdr_core_unread: sample.multiplexer_unread == Some(TerminalMultiplexer::HerdrCore),
            tmux_server,
            herdr_core,
            sessions: sample
                .sessions
                .iter()
                .map(|session| SessionLine {
                    name: session.name.to_string(),
                    cpu: share(session.cpu),
                    rss: session.rss.get(),
                    processes: session.processes,
                    panes: session.panes,
                    clients: session.clients,
                    top: session
                        .top_processes
                        .iter()
                        .map(|process| ProcessLine {
                            pid: process.pid.get(),
                            command: process.command.to_string(),
                            cpu: share(process.cpu),
                            rss: process.rss.get(),
                        })
                        .collect(),
                })
                .collect(),
            sessions_omitted: sample.sessions_omitted,
            mimux_server: sample.mimux_server.as_ref().map(GroupLine::from),
            mimux_gui: sample.mimux_gui.as_ref().map(GroupLine::from),
            system: SystemLine {
                cpus: system.cpu_count,
                load: [
                    system.load_average.one_minute,
                    system.load_average.five_minutes,
                    system.load_average.fifteen_minutes,
                ],
                memory_total: system.memory_total.get(),
                memory_available: system.memory_available.get(),
            },
            traffic: sample.traffic.as_ref().map(traffic_lines::encode),
        }
    }
}

impl SampleLine {
    fn into_sample(self) -> anyhow::Result<ResourceSample> {
        if self.sessions.len() > SESSIONS_PER_SAMPLE_MAX {
            bail!("a sample holds more sessions than its bound");
        }
        let multiplexer_unread = match (self.tmux_unread, self.herdr_core_unread) {
            (false, false) => None,
            (true, false) => Some(TerminalMultiplexer::Tmux),
            (false, true) => Some(TerminalMultiplexer::HerdrCore),
            (true, true) => bail!("a sample names two multiplexers that did not answer"),
        };
        if self.tmux_server.is_some() && self.herdr_core.is_some() {
            bail!("a sample holds two multiplexer servers");
        }
        if multiplexer_unread.is_some()
            && (self.tmux_server.is_some()
                || self.herdr_core.is_some()
                || !self.sessions.is_empty())
        {
            bail!("a sample whose multiplexer did not answer holds its figures");
        }
        let sessions = self
            .sessions
            .into_iter()
            .map(SessionLine::into_usage)
            .collect::<anyhow::Result<_>>()?;
        let [one_minute, five_minutes, fifteen_minutes] = self.system.load;
        Ok(ResourceSample {
            sampled_at: MonitorTime::from_unix_micros(self.at),
            multiplexer_unread,
            multiplexer_server: match (self.tmux_server, self.herdr_core) {
                (Some(server), _) => Some(MultiplexerServerUsage {
                    pid: ProcessId::new(server.pid),
                    cpu: decode_share(server.cpu)?,
                    rss: MemoryBytes::new(server.rss),
                    threads: server.threads,
                    companions: MultiplexerCompanions::Tmux {
                        clients: server.clients,
                        control_clients: server.control_clients,
                    },
                }),
                (None, Some(core)) => Some(MultiplexerServerUsage {
                    pid: ProcessId::new(core.pid),
                    cpu: decode_share(core.cpu)?,
                    rss: MemoryBytes::new(core.rss),
                    threads: core.threads,
                    companions: MultiplexerCompanions::HerdrCore {
                        holders: core.holders.map(GroupLine::into_usage).transpose()?,
                    },
                }),
                (None, None) => None,
            },
            sessions,
            sessions_omitted: self.sessions_omitted,
            mimux_server: self.mimux_server.map(GroupLine::into_usage).transpose()?,
            mimux_gui: self.mimux_gui.map(GroupLine::into_usage).transpose()?,
            system: SystemUsage {
                cpu_count: self.system.cpus,
                load_average: LoadAverage {
                    one_minute,
                    five_minutes,
                    fifteen_minutes,
                },
                memory_total: MemoryBytes::new(self.system.memory_total),
                memory_available: MemoryBytes::new(self.system.memory_available),
            },
            traffic: self.traffic.map(traffic_lines::decode).transpose()?,
        })
    }
}

impl SessionLine {
    fn into_usage(self) -> anyhow::Result<SessionUsage> {
        if self.top.len() > TOP_PROCESSES_PER_SESSION_MAX {
            bail!("a session lists more top processes than its bound");
        }
        Ok(SessionUsage {
            name: SessionName::try_new(self.name)?,
            cpu: decode_share(self.cpu)?,
            rss: MemoryBytes::new(self.rss),
            processes: self.processes,
            panes: self.panes,
            clients: self.clients,
            top_processes: self
                .top
                .into_iter()
                .map(|process| {
                    anyhow::Ok(ProcessUsage {
                        pid: ProcessId::new(process.pid),
                        command: ProcessCommand::new(process.command),
                        cpu: decode_share(process.cpu)?,
                        rss: MemoryBytes::new(process.rss),
                    })
                })
                .collect::<anyhow::Result<_>>()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        connections::{AuthenticatedDevice, ConnectionLabel, PairedDeviceId},
        resource_monitors::{
            ResourceMonitorState,
            traffic::{
                CallTraffic, GrpcMethod, QuicTraffic, TrafficBytes, TrafficClient, TrafficRoute,
                TrafficStreamKind, TrafficUsage,
            },
        },
    };

    use super::*;

    fn plan(id: u32, started_at: i64) -> ResourceMonitorPlan {
        ResourceMonitorPlan {
            id: ResourceMonitorId::from_bits(id),
            label: ResourceMonitorLabel::try_new("tmux ✓".to_owned()).ok(),
            started_at: MonitorTime::from_unix_micros(started_at),
            schedule: ResourceMonitorSchedule::try_new(
                Duration::from_hours(2),
                Some(Duration::from_secs(30)),
            )
            .unwrap(),
        }
    }

    /// A phone's terminal stream, one call, and its QUIC connection.
    fn traffic() -> TrafficUsage {
        let phone = TrafficClient::Device(AuthenticatedDevice {
            id: PairedDeviceId::parse("a".repeat(32)).unwrap(),
            label: ConnectionLabel::parse("iphone".to_owned()).unwrap(),
        });
        let mut traffic = TrafficUsage::default();
        traffic.add_stream(
            &phone,
            TrafficStreamKind::Terminal,
            TrafficBytes {
                sent: 900,
                received: 40,
            },
        );
        traffic.add_call(
            &TrafficClient::Address("100.64.0.7".parse().unwrap()),
            TrafficRoute::Grpc(GrpcMethod::try_new("/mimux.v1.S/M").unwrap()),
            CallTraffic {
                calls: 2,
                bytes: TrafficBytes {
                    sent: 30,
                    received: 20,
                },
            },
        );
        traffic.add_quic(
            &phone,
            QuicTraffic {
                connections: 1,
                datagrams_sent: 12,
                ack_frames_received: 9,
                ..QuicTraffic::default()
            },
        );
        traffic.add_sessions_open(&phone, 1);
        traffic
    }

    fn sample(at: i64) -> ResourceSample {
        ResourceSample {
            sampled_at: MonitorTime::from_unix_micros(at),
            multiplexer_unread: None,
            multiplexer_server: Some(MultiplexerServerUsage {
                pid: ProcessId::new(5563),
                cpu: CpuPercent::try_new(0.4).ok(),
                rss: MemoryBytes::MIB.saturating_mul(12),
                threads: 1,
                companions: MultiplexerCompanions::Tmux {
                    clients: 3,
                    control_clients: 2,
                },
            }),
            sessions: vec![SessionUsage {
                name: SessionName::try_new("work".to_owned()).unwrap(),
                cpu: None,
                rss: MemoryBytes::GIB,
                processes: 9,
                panes: 2,
                clients: Some(1),
                top_processes: vec![ProcessUsage {
                    pid: ProcessId::new(42),
                    command: ProcessCommand::new("rust-analyzer".to_owned()),
                    cpu: CpuPercent::try_new(12.5).ok(),
                    rss: MemoryBytes::MIB.saturating_mul(900),
                }],
            }],
            sessions_omitted: 0,
            mimux_server: Some(ProcessGroupUsage {
                cpu: CpuPercent::try_new(1.0).ok(),
                rss: MemoryBytes::MIB.saturating_mul(40),
                processes: 7,
            }),
            mimux_gui: None,
            system: SystemUsage {
                cpu_count: 16,
                load_average: LoadAverage {
                    one_minute: 2.5,
                    five_minutes: 1.75,
                    fifteen_minutes: 1.0,
                },
                memory_total: MemoryBytes::GIB.saturating_mul(32),
                memory_available: MemoryBytes::GIB.saturating_mul(20),
            },
            traffic: Some(traffic()),
        }
    }

    #[tokio::test]
    async fn recordings_round_trip_through_their_files() {
        let directory = tempfile::tempdir().unwrap();
        let monitors = directory.path().join("monitors");
        let store = JsonlResourceMonitorStore::open(monitors.clone()).unwrap();
        let plan = plan(0xa1, 1_000_000);
        store.create(&plan).await.unwrap();
        assert!(store.create(&plan).await.is_err());
        store
            .append_sample(&plan.id, &sample(2_000_000))
            .await
            .unwrap();
        store
            .append_sample(&plan.id, &sample(32_000_000))
            .await
            .unwrap();

        let running = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(running.state(), ResourceMonitorState::Running);
        assert_eq!(running.sample_count, 2);
        assert_eq!(
            running.last_sample_at,
            Some(MonitorTime::from_unix_micros(32_000_000))
        );
        drop(store);
        let store = JsonlResourceMonitorStore::open(monitors.clone()).unwrap();
        assert_eq!(store.get(&plan.id).await.unwrap(), Some(running));

        let ending = ResourceMonitorEnding {
            reason: ResourceMonitorEndReason::Stopped,
            ended_at: MonitorTime::from_unix_micros(40_000_000),
        };
        store.end(&plan.id, ending).await.unwrap();
        assert!(store.end(&plan.id, ending).await.is_err());
        let recording = store.read(&plan.id).await.unwrap().unwrap();
        assert_eq!(recording.monitor.plan, plan);
        assert_eq!(recording.monitor.ending, Some(ending));
        assert_eq!(recording.samples, [sample(2_000_000), sample(32_000_000)]);
        assert_eq!(
            store.get(&plan.id).await.unwrap().unwrap(),
            recording.monitor
        );
        drop(store);
        let store = JsonlResourceMonitorStore::open(monitors).unwrap();
        assert_eq!(store.list().await.unwrap(), [recording.monitor]);

        store.delete(&plan.id).await.unwrap();
        assert_eq!(store.get(&plan.id).await.unwrap(), None);
        assert_eq!(store.read(&plan.id).await.unwrap(), None);
    }

    #[tokio::test]
    async fn listings_put_the_newest_first_and_set_aside_foreign_or_broken_files() {
        let directory = tempfile::tempdir().unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        assert_eq!(store.list().await.unwrap(), []);
        store.create(&plan(1, 10)).await.unwrap();
        store.create(&plan(2, 20)).await.unwrap();
        drop(store);
        std::fs::write(directory.path().join("notes.jsonl"), "{}\n").unwrap();
        let header = String::from_utf8(
            encode(&RecordLine::Monitor(MonitorLine::from(&plan(0xf, 30)))).unwrap(),
        )
        .unwrap();
        let cut_short = &header[..header.len() / 2];
        std::fs::write(directory.path().join("0000000f.jsonl"), cut_short).unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let ids = store
            .list()
            .await
            .unwrap()
            .into_iter()
            .map(|monitor| monitor.plan.id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["00000002", "00000001"]);
        let unreadable = ResourceMonitorId::from_bits(0xf);
        assert_eq!(
            store.list_unreadable().await.unwrap(),
            std::slice::from_ref(&unreadable)
        );
        store.delete(&unreadable).await.unwrap();
        assert_eq!(store.list_unreadable().await.unwrap(), []);
        assert!(!directory.path().join("0000000f.jsonl").exists());
        assert!(directory.path().join("notes.jsonl").exists());
    }

    #[tokio::test]
    async fn herdr_core_samples_round_trip_without_client_counts() {
        let directory = tempfile::tempdir().unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let plan = plan(4, 0);
        store.create(&plan).await.unwrap();
        let mut herdr_core = sample(1);
        herdr_core.multiplexer_server = Some(MultiplexerServerUsage {
            pid: ProcessId::new(70),
            cpu: None,
            rss: MemoryBytes::MIB.saturating_mul(40),
            threads: 6,
            companions: MultiplexerCompanions::HerdrCore {
                holders: Some(ProcessGroupUsage {
                    cpu: None,
                    rss: MemoryBytes::MIB.saturating_mul(8),
                    processes: 2,
                }),
            },
        });
        herdr_core.sessions[0].clients = None;
        let mut unread = sample(2);
        unread.multiplexer_server = None;
        unread.sessions.clear();
        unread.multiplexer_unread = Some(TerminalMultiplexer::HerdrCore);
        store.append_sample(&plan.id, &herdr_core).await.unwrap();
        store.append_sample(&plan.id, &unread).await.unwrap();
        drop(store);

        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let recording = store.read(&plan.id).await.unwrap().unwrap();
        assert_eq!(recording.samples, [herdr_core, unread]);
    }

    #[tokio::test]
    async fn a_line_cut_short_by_a_crash_loses_only_itself() {
        let directory = tempfile::tempdir().unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let plan = plan(3, 0);
        store.create(&plan).await.unwrap();
        store.append_sample(&plan.id, &sample(1)).await.unwrap();
        drop(store);
        OpenOptions::new()
            .append(true)
            .open(directory.path().join("00000003.jsonl"))
            .unwrap()
            .write_all(b"{\"kind\":\"sample\",\"at\":")
            .unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let interrupted = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(interrupted.ending, None);
        assert_eq!(interrupted.sample_count, 1);
        assert_eq!(interrupted.last_sample_at, Some(sample(1).sampled_at));
        store.append_sample(&plan.id, &sample(3)).await.unwrap();
        let recording = store.read(&plan.id).await.unwrap().unwrap();
        assert_eq!(recording.samples, [sample(1), sample(3)]);
    }

    #[tokio::test]
    async fn a_recording_at_its_size_bound_takes_no_more_samples_but_still_ends() {
        let directory = tempfile::tempdir().unwrap();
        let store = JsonlResourceMonitorStore::open(directory.path().to_path_buf()).unwrap();
        let plan = plan(4, 0);
        store.create(&plan).await.unwrap();
        store.append_sample(&plan.id, &sample(1)).await.unwrap();
        let path = directory.path().join("00000004.jsonl");
        // A sparse file as long as the bound allows, short of the room its ending needs.
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(RECORDING_BYTES_MAX - ENDED_LINE_BYTES_RESERVED - 100)
            .unwrap();
        assert!(matches!(
            store.append_sample(&plan.id, &sample(2)).await,
            Err(AppendResourceSampleError::Full)
        ));
        let ending = ResourceMonitorEnding {
            reason: ResourceMonitorEndReason::Interrupted,
            ended_at: MonitorTime::from_unix_micros(2),
        };
        store.end(&plan.id, ending).await.unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() <= RECORDING_BYTES_MAX);
        let ended = store.get(&plan.id).await.unwrap().unwrap();
        assert_eq!(ended.ending, Some(ending));
        assert_eq!(ended.sample_count, 1);
    }
}
