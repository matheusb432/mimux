//! `mimux monitor`: server-owned recordings of multiplexer, session, mimux, and system resource
//! usage, and the events paired browsers report.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    connections::ConfiguredServerPort,
    resource_monitors::{
        MonitorTime, ResourceMonitor, ResourceMonitorId, ResourceMonitorLabel,
        ResourceMonitorSchedule, ResourceMonitorState, report::ReportTopCount,
        traffic::TrafficStreamKind,
    },
};
use mimux_wire::pb;
use serde::Serialize;
use tonic::Code;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

mod clients;

const SCHEMA_VERSION: u8 = 2;
const WAIT_POLL_MIN: Duration = Duration::from_secs(2);
const WAIT_POLL_MAX: Duration = Duration::from_secs(30);
/// How long past its deadline `wait` keeps polling a recording that has not ended, as while the
/// server restarts.
const WAIT_GRACE_MIN: Duration = Duration::from_mins(2);

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start recording resource usage on this machine and print the recording.
    Start {
        /// How long to record, such as 90m or 2h: 1 minute to 24 hours.
        #[arg(long = "for", value_name = "DURATION", default_value = "1h", value_parser = parse_duration)]
        duration: Duration,
        /// How often to sample, such as 30s: 5 seconds to 10 minutes, and at most 1440 intervals
        /// over the duration. Defaults to 30s, or less often when the duration needs it.
        #[arg(long = "every", value_name = "INTERVAL", value_parser = parse_duration)]
        interval: Option<Duration>,
        /// A name for the recording: up to 64 characters, without quotes or control characters.
        #[arg(long, value_parser = parse_label)]
        label: Option<ResourceMonitorLabel>,
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
    /// List the kept recordings, newest first.
    List {
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Report a recording's samples so far as compact text.
    Report {
        #[arg(value_parser = parse_id)]
        id: ResourceMonitorId,
        /// How many sessions to show by CPU and by memory, 1 to 32. Defaults to 8.
        #[arg(long, value_parser = parse_top)]
        top: Option<ReportTopCount>,
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Stop a running recording; its samples stay readable.
    Stop {
        #[arg(value_parser = parse_id)]
        id: ResourceMonitorId,
        /// Emit the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Wait until a recording ends, then print it. Exits 0 when it finished, and 3 when it was
    /// stopped or interrupted.
    Wait {
        #[arg(value_parser = parse_id)]
        id: ResourceMonitorId,
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Print what paired browsers reported about their pages, stream connections, and failures,
    /// by device with each one's tally, earliest first.
    Clients {
        /// How far back, such as 90m, 24h, or 14d: 1 minute to the 30 days the server keeps.
        #[arg(long, value_name = "DURATION", default_value = "24h", value_parser = clients::parse_since)]
        since: Duration,
        /// Only this paired device's events, by the ID `mimux devices list` prints.
        #[arg(long, value_name = "DEVICE_ID", value_parser = clients::parse_device)]
        device: Option<mimux_models::connections::PairedDeviceId>,
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
    /// Sample usage now, measuring CPU over about a second.
    Snapshot {
        /// How many sessions to show by CPU and by memory, 1 to 32. Defaults to 8.
        #[arg(long, value_parser = parse_top)]
        top: Option<ReportTopCount>,
        /// Emit a versioned JSON report.
        #[arg(long)]
        json: bool,
    },
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    match arguments.command {
        Command::Start {
            duration,
            interval,
            label,
            json,
        } => {
            let schedule = ResourceMonitorSchedule::try_new(duration, interval)
                .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
            start(port, schedule, label, json).await
        }
        Command::List { json } => list(port, json).await,
        Command::Report { id, top, json } => report(port, &id, top, json).await,
        Command::Stop { id, json } => {
            rpc::connect(port)
                .await?
                .resource_monitors()
                .stop_resource_monitor(request(pb::StopResourceMonitorRequest {
                    monitor_id: id.to_string(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation("Stopped", id.to_string(), json)
        }
        Command::Wait { id, json } => wait(port, &id, json).await,
        Command::Clients {
            since,
            device,
            json,
        } => clients::run(port, since, device, json).await,
        Command::Snapshot { top, json } => snapshot(port, top, json).await,
    }
}

async fn start(
    port: ConfiguredServerPort,
    schedule: ResourceMonitorSchedule,
    label: Option<ResourceMonitorLabel>,
    json: bool,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let id = client
        .resource_monitors()
        .start_resource_monitor(request(pb::StartResourceMonitorRequest {
            duration_seconds: whole_seconds(schedule.duration()),
            interval_seconds: Some(whole_seconds(schedule.interval())),
            label: label.map(|label| label.to_string()),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .monitor_id;
    let id = ResourceMonitorId::try_new(id)
        .map_err(|_| Error::Unexpected("Mimux sent an invalid resource monitor ID".to_owned()))?;
    let monitor = get(&client, &id)
        .await
        .map_err(|status| rpc::error(&status))?;
    monitor_outcome(ExitCode::Success, &monitor, json)
}

async fn list(port: ConfiguredServerPort, json: bool) -> Result<Outcome, Error> {
    let monitors = rpc::connect(port)
        .await?
        .resource_monitors()
        .list_resource_monitors(request(pb::ListResourceMonitorsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .monitors
        .into_iter()
        .map(decode_monitor)
        .collect::<Result<Vec<_>, _>>()?;
    if json {
        return Outcome::json(
            ExitCode::Success,
            &MonitorsReport {
                schema_version: SCHEMA_VERSION,
                monitors: monitors.iter().map(MonitorRecord::from).collect(),
            },
        );
    }
    if monitors.is_empty() {
        return Ok(Outcome::success("No resource monitors are kept."));
    }
    Ok(Outcome::success(
        monitors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

async fn report(
    port: ConfiguredServerPort,
    id: &ResourceMonitorId,
    top: Option<ReportTopCount>,
    json: bool,
) -> Result<Outcome, Error> {
    let response = rpc::connect(port)
        .await?
        .resource_monitors()
        .get_resource_monitor_report(request(pb::GetResourceMonitorReportRequest {
            monitor_id: id.to_string(),
            top_count: top.map(top_count),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    if !json {
        return Ok(Outcome::success(response.text));
    }
    let report = response
        .report
        .ok_or_else(|| Error::Unexpected("Mimux omitted the report".to_owned()))?;
    Outcome::json(
        ExitCode::Success,
        &ReportReport {
            schema_version: SCHEMA_VERSION,
            report: ReportRecord::try_from(report)?,
        },
    )
}

async fn snapshot(
    port: ConfiguredServerPort,
    top: Option<ReportTopCount>,
    json: bool,
) -> Result<Outcome, Error> {
    let response = rpc::connect(port)
        .await?
        .resource_monitors()
        .get_resource_snapshot(request(pb::GetResourceSnapshotRequest {
            top_count: top.map(top_count),
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    if !json {
        return Ok(Outcome::success(response.text));
    }
    let snapshot = response
        .snapshot
        .ok_or_else(|| Error::Unexpected("Mimux omitted the snapshot".to_owned()))?;
    Outcome::json(
        ExitCode::Success,
        &SnapshotReport {
            schema_version: SCHEMA_VERSION,
            snapshot: SnapshotRecord::from(snapshot),
        },
    )
}

/// Polls the recording until it ends, riding out a server restart, and gives up once it runs
/// well past its deadline.
async fn wait(
    port: ConfiguredServerPort,
    id: &ResourceMonitorId,
    json: bool,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let mut monitor = get(&client, id)
        .await
        .map_err(|status| rpc::error(&status))?;
    let interval = monitor.plan.schedule.interval();
    let poll = interval.clamp(WAIT_POLL_MIN, WAIT_POLL_MAX);
    let give_up_at = Instant::now()
        + monitor.plan.deadline().saturating_duration_since(now())
        + interval.saturating_mul(2).max(WAIT_GRACE_MIN);
    let mut tolerated = None;
    while monitor.state() == ResourceMonitorState::Running {
        if let Some(error) = give_up(id, Instant::now(), give_up_at, tolerated.as_ref()) {
            return Err(error);
        }
        tokio::time::sleep(poll).await;
        match get(&client, id).await {
            Ok(current) => {
                monitor = current;
                tolerated = None;
            }
            Err(status) if is_transient(&status) => tolerated = Some(status),
            Err(status) => return Err(rpc::error(&status)),
        }
    }
    let code = if monitor.state() == ResourceMonitorState::Finished {
        ExitCode::Success
    } else {
        ExitCode::Inactive
    };
    monitor_outcome(code, &monitor, json)
}

/// Why `wait` stops polling a recording that has not ended once `now` reaches `give_up_at`: the
/// failure its last poll tolerated, or else the recording running past its deadline.
fn give_up(
    id: &ResourceMonitorId,
    now: Instant,
    give_up_at: Instant,
    tolerated: Option<&tonic::Status>,
) -> Option<Error> {
    if now < give_up_at {
        return None;
    }
    Some(Error::Unavailable(match tolerated {
        Some(status) => format!(
            "stopped waiting for resource monitor {id} past its deadline because the server \
             could not answer: {}",
            rpc::error(status)
        ),
        None => format!("resource monitor {id} is still running past its deadline"),
    }))
}

fn is_transient(status: &tonic::Status) -> bool {
    matches!(
        status.code(),
        Code::Unavailable | Code::Unknown | Code::DeadlineExceeded | Code::Cancelled
    )
}

async fn get(
    client: &MimuxClient,
    id: &ResourceMonitorId,
) -> Result<ResourceMonitor, tonic::Status> {
    let monitor = client
        .resource_monitors()
        .get_resource_monitor(request(pb::GetResourceMonitorRequest {
            monitor_id: id.to_string(),
        }))
        .await?
        .into_inner()
        .monitor
        .ok_or_else(|| tonic::Status::internal("Mimux omitted the resource monitor"))?;
    ResourceMonitor::try_from(monitor).map_err(|error| {
        tonic::Status::internal(format!("Mimux sent an invalid resource monitor: {error}"))
    })
}

fn decode_monitor(monitor: pb::ResourceMonitor) -> Result<ResourceMonitor, Error> {
    ResourceMonitor::try_from(monitor).map_err(|error| {
        Error::Unexpected(format!("Mimux sent an invalid resource monitor: {error}"))
    })
}

fn monitor_outcome(
    code: ExitCode,
    monitor: &ResourceMonitor,
    json: bool,
) -> Result<Outcome, Error> {
    if json {
        return Outcome::json(
            code,
            &MonitorReport {
                schema_version: SCHEMA_VERSION,
                monitor: MonitorRecord::from(monitor),
            },
        );
    }
    Ok(Outcome::stdout(code, monitor.to_string()))
}

fn now() -> MonitorTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    MonitorTime::from_unix_micros(micros)
}

fn whole_seconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

fn top_count(top: ReportTopCount) -> u32 {
    u32::try_from(top.get()).unwrap_or(ReportTopCount::MAX)
}

fn time_text(micros: i64) -> String {
    MonitorTime::from_unix_micros(micros).to_string()
}

/// Reads friendly durations such as `30s`, `90m`, `2h`, or `1h30m`, in whole seconds.
fn parse_duration(value: &str) -> Result<Duration, String> {
    let duration = jiff::fmt::friendly::SpanParser::new()
        .parse_unsigned_duration(value)
        .map_err(|_| "expected a duration such as 30s, 90m, or 2h".to_owned())?;
    if duration.subsec_nanos() != 0 {
        return Err("durations are whole seconds".to_owned());
    }
    Ok(duration)
}

fn parse_id(value: &str) -> Result<ResourceMonitorId, String> {
    ResourceMonitorId::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_label(value: &str) -> Result<ResourceMonitorLabel, String> {
    ResourceMonitorLabel::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_top(value: &str) -> Result<ReportTopCount, String> {
    value
        .parse::<u32>()
        .ok()
        .and_then(|count| ReportTopCount::try_new(count).ok())
        .ok_or_else(|| "expected 1 to 32 sessions".to_owned())
}

#[derive(Serialize)]
struct MonitorReport {
    schema_version: u8,
    monitor: MonitorRecord,
}

#[derive(Serialize)]
struct MonitorsReport {
    schema_version: u8,
    monitors: Vec<MonitorRecord>,
}

/// Times are RFC 3339 UTC instants.
#[derive(Serialize)]
struct MonitorRecord {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    state: &'static str,
    started_at: String,
    deadline: String,
    duration_seconds: u64,
    interval_seconds: u64,
    sample_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_sample_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ended_at: Option<String>,
}

impl From<&ResourceMonitor> for MonitorRecord {
    fn from(monitor: &ResourceMonitor) -> Self {
        let plan = &monitor.plan;
        Self {
            id: plan.id.to_string(),
            label: plan.label.as_ref().map(ToString::to_string),
            state: monitor.state().as_str(),
            started_at: plan.started_at.to_string(),
            deadline: plan.deadline().to_string(),
            duration_seconds: plan.schedule.duration().as_secs(),
            interval_seconds: plan.schedule.interval().as_secs(),
            sample_count: monitor.sample_count,
            last_sample_at: monitor.last_sample_at.map(|at| at.to_string()),
            ended_at: monitor.ending.map(|ending| ending.ended_at.to_string()),
        }
    }
}

#[derive(Serialize)]
struct ReportReport {
    schema_version: u8,
    report: ReportRecord,
}

/// CPU shares are percentages of one CPU; memory is resident bytes summed over processes.
#[derive(Serialize)]
struct ReportRecord {
    monitor: MonitorRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    first_sample_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_sample_at: Option<String>,
    sample_count: u32,
    gap_count: u32,
    gap_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    multiplexer_server: Option<MultiplexerServerSummaryRecord>,
    session_count: u32,
    sessions: Vec<SessionSummaryRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mimux_server: Option<GroupSummaryRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mimux_gui: Option<GroupSummaryRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<SystemSummaryRecord>,
    observations: Vec<String>,
    /// Summed over the samples that measured traffic.
    traffic: Vec<ClientTrafficRecord>,
    traffic_intervals: u32,
}

impl TryFrom<pb::ResourceReport> for ReportRecord {
    type Error = Error;

    fn try_from(report: pb::ResourceReport) -> Result<Self, Self::Error> {
        let monitor = report
            .monitor
            .ok_or_else(|| Error::Unexpected("Mimux omitted the report's monitor".to_owned()))?;
        Ok(Self {
            monitor: MonitorRecord::from(&decode_monitor(monitor)?),
            first_sample_at: report.first_sample_at_unix_micros.map(time_text),
            last_sample_at: report.last_sample_at_unix_micros.map(time_text),
            sample_count: report.sample_count,
            gap_count: report.gap_count,
            gap_seconds: report.gap_seconds,
            multiplexer_server: report.multiplexer_server.map(Into::into),
            session_count: report.session_count,
            sessions: report.sessions.into_iter().map(Into::into).collect(),
            mimux_server: report.mimux_server.map(Into::into),
            mimux_gui: report.mimux_gui.map(Into::into),
            system: report.system.map(Into::into),
            observations: report.observations,
            traffic: report.traffic.into_iter().map(Into::into).collect(),
            traffic_intervals: report.traffic_intervals,
        })
    }
}

#[derive(Serialize)]
struct CpuRecord {
    average_percent: f32,
    median_percent: f32,
    p95_percent: f32,
    max_percent: f32,
    sample_count: u32,
}

impl From<pb::CpuSummary> for CpuRecord {
    fn from(cpu: pb::CpuSummary) -> Self {
        Self {
            average_percent: cpu.average_percent,
            median_percent: cpu.median_percent,
            p95_percent: cpu.p95_percent,
            max_percent: cpu.max_percent,
            sample_count: cpu.sample_count,
        }
    }
}

#[derive(Serialize)]
struct MemoryRecord {
    first_bytes: u64,
    last_bytes: u64,
    max_bytes: u64,
}

impl From<pb::MemorySummary> for MemoryRecord {
    fn from(rss: pb::MemorySummary) -> Self {
        Self {
            first_bytes: rss.first_bytes,
            last_bytes: rss.last_bytes,
            max_bytes: rss.max_bytes,
        }
    }
}

/// `tmux` or `herdr-core`; absent for a multiplexer this CLI does not know.
fn multiplexer_name(multiplexer: i32) -> Option<&'static str> {
    match pb::TerminalMultiplexer::try_from(multiplexer).ok()? {
        pb::TerminalMultiplexer::Tmux => Some("tmux"),
        pb::TerminalMultiplexer::HerdrCore => Some("herdr-core"),
        pb::TerminalMultiplexer::Unspecified => None,
    }
}

/// tmux's server or herdr-core's core.
#[derive(Serialize)]
struct MultiplexerServerSummaryRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    multiplexer: Option<&'static str>,
    pid: u32,
    restarts: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<CpuRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rss: Option<MemoryRecord>,
    threads_max: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients_last: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients_max: Option<u32>,
    sessions_last: u32,
    sessions_max: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    holders: Option<GroupSummaryRecord>,
}

impl From<pb::MultiplexerServerSummary> for MultiplexerServerSummaryRecord {
    fn from(server: pb::MultiplexerServerSummary) -> Self {
        Self {
            multiplexer: multiplexer_name(server.multiplexer),
            pid: server.pid,
            restarts: server.restarts,
            cpu: server.cpu.map(Into::into),
            rss: server.rss.map(Into::into),
            threads_max: server.threads_max,
            clients_last: server.clients_last,
            clients_max: server.clients_max,
            sessions_last: server.sessions_last,
            sessions_max: server.sessions_max,
            holders: server.holders.map(Into::into),
        }
    }
}

#[derive(Serialize)]
struct SessionSummaryRecord {
    name: String,
    sample_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<CpuRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rss: Option<MemoryRecord>,
    processes_last: u32,
    processes_max: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients_last: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients_max: Option<u32>,
    top_processes: Vec<ProcessSummaryRecord>,
}

impl From<pb::SessionSummary> for SessionSummaryRecord {
    fn from(session: pb::SessionSummary) -> Self {
        Self {
            name: session.name,
            sample_count: session.sample_count,
            cpu: session.cpu.map(Into::into),
            rss: session.rss.map(Into::into),
            processes_last: session.processes_last,
            processes_max: session.processes_max,
            clients_last: session.clients_last,
            clients_max: session.clients_max,
            top_processes: session.top_processes.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Serialize)]
struct ProcessSummaryRecord {
    pid: u32,
    command: String,
    sample_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_average_percent: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_max_percent: Option<f32>,
    rss_last_bytes: u64,
    rss_max_bytes: u64,
}

impl From<pb::ProcessSummary> for ProcessSummaryRecord {
    fn from(process: pb::ProcessSummary) -> Self {
        Self {
            pid: process.pid,
            command: process.command,
            sample_count: process.sample_count,
            cpu_average_percent: process.cpu_average_percent,
            cpu_max_percent: process.cpu_max_percent,
            rss_last_bytes: process.rss_last_bytes,
            rss_max_bytes: process.rss_max_bytes,
        }
    }
}

#[derive(Serialize)]
struct GroupSummaryRecord {
    sample_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu: Option<CpuRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rss: Option<MemoryRecord>,
    processes_last: u32,
    processes_max: u32,
}

impl From<pb::ProcessGroupSummary> for GroupSummaryRecord {
    fn from(group: pb::ProcessGroupSummary) -> Self {
        Self {
            sample_count: group.sample_count,
            cpu: group.cpu.map(Into::into),
            rss: group.rss.map(Into::into),
            processes_last: group.processes_last,
            processes_max: group.processes_max,
        }
    }
}

#[derive(Serialize)]
struct SystemSummaryRecord {
    cpu_count: u32,
    load_average_mean: f32,
    load_average_max: f32,
    memory_total_bytes: u64,
    memory_available_min_bytes: u64,
    memory_available_last_bytes: u64,
}

impl From<pb::SystemSummary> for SystemSummaryRecord {
    fn from(system: pb::SystemSummary) -> Self {
        Self {
            cpu_count: system.cpu_count,
            load_average_mean: system.load_average_mean,
            load_average_max: system.load_average_max,
            memory_total_bytes: system.memory_total_bytes,
            memory_available_min_bytes: system.memory_available_min_bytes,
            memory_available_last_bytes: system.memory_available_last_bytes,
        }
    }
}

#[derive(Serialize)]
struct SnapshotReport {
    schema_version: u8,
    snapshot: SnapshotRecord,
}

#[derive(Serialize)]
struct SnapshotRecord {
    sampled_at: String,
    window_millis: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    multiplexer_server: Option<MultiplexerServerUsageRecord>,
    session_count: u32,
    sessions: Vec<SessionUsageRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mimux_server: Option<GroupUsageRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mimux_gui: Option<GroupUsageRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<SystemUsageRecord>,
    /// Since the server started.
    traffic: Vec<ClientTrafficRecord>,
}

impl From<pb::ResourceSnapshot> for SnapshotRecord {
    fn from(snapshot: pb::ResourceSnapshot) -> Self {
        Self {
            sampled_at: time_text(snapshot.sampled_at_unix_micros),
            window_millis: snapshot.window_millis,
            multiplexer_server: snapshot.multiplexer_server.map(|server| {
                MultiplexerServerUsageRecord {
                    multiplexer: multiplexer_name(server.multiplexer),
                    pid: server.pid,
                    cpu_percent: server.cpu_percent,
                    rss_bytes: server.rss_bytes,
                    threads: server.threads,
                    clients: server.clients,
                    control_clients: server.control_clients,
                    holders: server.holders.map(Into::into),
                }
            }),
            session_count: snapshot.session_count,
            sessions: snapshot
                .sessions
                .into_iter()
                .map(|session| SessionUsageRecord {
                    name: session.name,
                    cpu_percent: session.cpu_percent,
                    rss_bytes: session.rss_bytes,
                    processes: session.processes,
                    panes: session.panes,
                    clients: session.clients,
                    top_processes: session
                        .top_processes
                        .into_iter()
                        .map(|process| ProcessUsageRecord {
                            pid: process.pid,
                            command: process.command,
                            cpu_percent: process.cpu_percent,
                            rss_bytes: process.rss_bytes,
                        })
                        .collect(),
                })
                .collect(),
            mimux_server: snapshot.mimux_server.map(Into::into),
            mimux_gui: snapshot.mimux_gui.map(Into::into),
            system: snapshot.system.map(|system| SystemUsageRecord {
                cpu_count: system.cpu_count,
                load_average_1m: system.load_average_1m,
                load_average_5m: system.load_average_5m,
                load_average_15m: system.load_average_15m,
                memory_total_bytes: system.memory_total_bytes,
                memory_available_bytes: system.memory_available_bytes,
            }),
            traffic: snapshot.traffic.into_iter().map(Into::into).collect(),
        }
    }
}

/// What the server exchanged with one client: sent counts bytes to the client, received bytes
/// from it.
#[derive(Serialize)]
struct ClientTrafficRecord {
    client: TrafficClientRecord,
    streams: Vec<StreamTrafficRecord>,
    calls: Vec<CallTrafficRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quic: Option<QuicTrafficRecord>,
    sessions_open: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    interval_peak: Option<TrafficBytesRecord>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TrafficClientRecord {
    Device {
        id: String,
        label: String,
    },
    Local,
    Address {
        address: String,
    },
    Others,
    /// A client kind this CLI does not know.
    Unknown,
}

#[derive(Serialize)]
struct TrafficBytesRecord {
    sent: u64,
    received: u64,
}

#[derive(Serialize)]
struct StreamTrafficRecord {
    kind: &'static str,
    sent: u64,
    received: u64,
}

#[derive(Serialize)]
struct CallTrafficRecord {
    /// A gRPC method's path, `http` for other requests, or `other_methods`.
    route: String,
    calls: u64,
    sent: u64,
    received: u64,
}

#[derive(Serialize)]
struct QuicTrafficRecord {
    connections: u64,
    datagrams_sent: u64,
    datagrams_received: u64,
    bytes_sent: u64,
    bytes_received: u64,
    ack_frames_sent: u64,
    ack_frames_received: u64,
    lost_packets: u64,
    lost_bytes: u64,
}

impl From<pb::TrafficBytes> for TrafficBytesRecord {
    fn from(bytes: pb::TrafficBytes) -> Self {
        Self {
            sent: bytes.sent,
            received: bytes.received,
        }
    }
}

impl From<pb::ClientTraffic> for ClientTrafficRecord {
    fn from(traffic: pb::ClientTraffic) -> Self {
        use pb::{call_traffic::Route, traffic_client::Client};

        let client = match traffic.client.and_then(|client| client.client) {
            Some(Client::Device(device)) => TrafficClientRecord::Device {
                id: device.id,
                label: device.label,
            },
            Some(Client::Local(_)) => TrafficClientRecord::Local,
            Some(Client::Address(address)) => TrafficClientRecord::Address { address },
            Some(Client::Others(_)) => TrafficClientRecord::Others,
            None => TrafficClientRecord::Unknown,
        };
        let bytes = |bytes: Option<pb::TrafficBytes>| bytes.unwrap_or_default();
        Self {
            client,
            streams: traffic
                .streams
                .into_iter()
                .map(|stream| {
                    let kind = pb::TrafficStreamKind::try_from(stream.kind)
                        .ok()
                        .and_then(|kind| TrafficStreamKind::try_from(kind).ok())
                        .map_or("unknown", TrafficStreamKind::as_str);
                    let bytes = bytes(stream.bytes);
                    StreamTrafficRecord {
                        kind,
                        sent: bytes.sent,
                        received: bytes.received,
                    }
                })
                .collect(),
            calls: traffic
                .calls
                .into_iter()
                .map(|call| {
                    let route = match call.route {
                        Some(Route::GrpcMethod(path)) => path,
                        Some(Route::Http(_)) => "http".to_owned(),
                        Some(Route::OtherMethods(_)) => "other_methods".to_owned(),
                        None => "unknown".to_owned(),
                    };
                    let bytes = bytes(call.bytes);
                    CallTrafficRecord {
                        route,
                        calls: call.calls,
                        sent: bytes.sent,
                        received: bytes.received,
                    }
                })
                .collect(),
            quic: traffic.quic.map(|quic| {
                let bytes = bytes(quic.bytes);
                QuicTrafficRecord {
                    connections: quic.connections,
                    datagrams_sent: quic.datagrams_sent,
                    datagrams_received: quic.datagrams_received,
                    bytes_sent: bytes.sent,
                    bytes_received: bytes.received,
                    ack_frames_sent: quic.ack_frames_sent,
                    ack_frames_received: quic.ack_frames_received,
                    lost_packets: quic.lost_packets,
                    lost_bytes: quic.lost_bytes,
                }
            }),
            sessions_open: traffic.sessions_open,
            interval_peak: traffic.interval_peak.map(Into::into),
        }
    }
}

/// tmux's server or herdr-core's core.
#[derive(Serialize)]
struct MultiplexerServerUsageRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    multiplexer: Option<&'static str>,
    pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_percent: Option<f32>,
    rss_bytes: u64,
    threads: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    control_clients: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    holders: Option<GroupUsageRecord>,
}

#[derive(Serialize)]
struct SessionUsageRecord {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_percent: Option<f32>,
    rss_bytes: u64,
    processes: u32,
    panes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    clients: Option<u32>,
    top_processes: Vec<ProcessUsageRecord>,
}

#[derive(Serialize)]
struct ProcessUsageRecord {
    pid: u32,
    command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_percent: Option<f32>,
    rss_bytes: u64,
}

#[derive(Serialize)]
struct GroupUsageRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_percent: Option<f32>,
    rss_bytes: u64,
    processes: u32,
}

impl From<pb::ProcessGroupUsage> for GroupUsageRecord {
    fn from(group: pb::ProcessGroupUsage) -> Self {
        Self {
            cpu_percent: group.cpu_percent,
            rss_bytes: group.rss_bytes,
            processes: group.processes,
        }
    }
}

#[derive(Serialize)]
struct SystemUsageRecord {
    cpu_count: u32,
    load_average_1m: f32,
    load_average_5m: f32,
    load_average_15m: f32,
    memory_total_bytes: u64,
    memory_available_bytes: u64,
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;
    use crate::cli::{self, Cli};

    /// The monitor command `arguments` parse to, or `None` when they do not parse.
    fn monitor_command(arguments: &[&str]) -> Option<Command> {
        let parsed = Cli::try_parse_from(["mimux", "monitor"].iter().chain(arguments)).ok()?;
        match parsed.command {
            cli::Command::Monitor(arguments) => Some(arguments.command),
            _ => None,
        }
    }

    #[test]
    fn start_reads_friendly_durations_and_a_label() {
        assert!(matches!(
            monitor_command(&[
                "start", "--for", "2h", "--every", "30s", "--label", "tmux", "--json",
            ]),
            Some(Command::Start {
                duration,
                interval: Some(interval),
                label: Some(label),
                json: true,
            }) if duration == Duration::from_hours(2)
                && interval == Duration::from_secs(30)
                && label.as_ref() == "tmux"
        ));
        assert!(matches!(
            monitor_command(&["start"]),
            Some(Command::Start {
                duration,
                interval: None,
                label: None,
                json: false,
            }) if duration == Duration::from_hours(1)
        ));
        assert_eq!(parse_duration("1h30m"), Ok(Duration::from_mins(90)));
        for invalid in ["2x", "1.5s", ""] {
            assert!(parse_duration(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn wait_gives_up_naming_the_failure_it_last_tolerated() {
        let id = ResourceMonitorId::from_bits(0xa1);
        let give_up_at = Instant::now();
        let refused = tonic::Status::unavailable("tcp connect error: Connection refused");
        let before = give_up_at.checked_sub(Duration::from_secs(1)).unwrap();
        assert!(give_up(&id, before, give_up_at, Some(&refused)).is_none());
        let unreachable = give_up(&id, give_up_at, give_up_at, Some(&refused)).unwrap();
        assert!(matches!(unreachable, Error::Unavailable(_)));
        let message = unreachable.to_string();
        assert!(
            message.starts_with(
                "stopped waiting for resource monitor 000000a1 past its deadline because the \
                 server could not answer: "
            ) && message.contains("Connection refused"),
            "{message}"
        );
        assert_eq!(
            give_up(&id, give_up_at, give_up_at, None)
                .unwrap()
                .to_string(),
            "resource monitor 000000a1 is still running past its deadline"
        );
    }

    #[test]
    fn verbs_take_a_monitor_id_and_bounded_top_counts() {
        assert!(matches!(
            monitor_command(&["wait", "a1b2c3d4"]),
            Some(Command::Wait { json: false, .. })
        ));
        assert!(matches!(
            monitor_command(&["report", "a1b2c3d4", "--top", "3"]),
            Some(Command::Report { top: Some(top), .. }) if top.get() == 3
        ));
        assert!(monitor_command(&["stop", "A1B2C3D4"]).is_none());
        assert!(monitor_command(&["report", "a1b2c3d4", "--top", "33"]).is_none());
        assert!(matches!(
            monitor_command(&["snapshot", "--json"]),
            Some(Command::Snapshot {
                json: true,
                top: None
            })
        ));
        assert!(matches!(
            monitor_command(&["list"]),
            Some(Command::List { json: false })
        ));
    }

    #[test]
    fn json_traffic_names_each_client_route_and_stream_kind() {
        let traffic = pb::ClientTraffic {
            client: Some(pb::TrafficClient {
                client: Some(pb::traffic_client::Client::Address("100.64.0.7".to_owned())),
            }),
            streams: vec![pb::StreamTraffic {
                kind: pb::TrafficStreamKind::Terminal.into(),
                bytes: Some(pb::TrafficBytes {
                    sent: 900,
                    received: 40,
                }),
            }],
            calls: vec![pb::CallTraffic {
                route: Some(pb::call_traffic::Route::Http(true)),
                calls: 2,
                bytes: None,
            }],
            quic: None,
            sessions_open: 1,
            interval_peak: None,
        };
        assert_eq!(
            serde_json::to_value(ClientTrafficRecord::from(traffic)).unwrap(),
            serde_json::json!({
                "client": {"kind": "address", "address": "100.64.0.7"},
                "streams": [{"kind": "terminal", "sent": 900, "received": 40}],
                "calls": [{"route": "http", "calls": 2, "sent": 0, "received": 0}],
                "sessions_open": 1,
            })
        );
    }
}
