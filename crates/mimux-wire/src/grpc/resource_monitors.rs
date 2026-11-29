use std::time::Duration;

use mimux_models::resource_monitors::{
    CpuPercent, MonitorTime, ResourceMonitor, ResourceMonitorEndReason, ResourceMonitorEnding,
    ResourceMonitorId, ResourceMonitorLabel, ResourceMonitorPlan, ResourceMonitorSchedule,
    ResourceMonitorState,
    report::{
        CpuSummary, MemorySummary, MultiplexerServerSummary, ProcessGroupSummary, ProcessSummary,
        ResourceReport, SessionSummary, SystemSummary,
    },
    sample::{
        MultiplexerCompanions, MultiplexerServerUsage, ProcessGroupUsage, ProcessUsage,
        SessionUsage,
    },
    snapshot::ResourceSnapshot,
    traffic::{
        ClientTraffic, QuicTraffic, TrafficBytes, TrafficClient, TrafficRoute, TrafficStreamKind,
        TrafficUsage,
    },
};

use super::DecodeModelError;
use crate::pb;

fn seconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

fn share(cpu: Option<CpuPercent>) -> Option<f32> {
    cpu.map(CpuPercent::get)
}

impl From<ResourceMonitorState> for pb::ResourceMonitorState {
    fn from(state: ResourceMonitorState) -> Self {
        match state {
            ResourceMonitorState::Running => Self::Running,
            ResourceMonitorState::Finished => Self::Finished,
            ResourceMonitorState::Stopped => Self::Stopped,
            ResourceMonitorState::Interrupted => Self::Interrupted,
        }
    }
}

impl From<&ResourceMonitor> for pb::ResourceMonitor {
    fn from(monitor: &ResourceMonitor) -> Self {
        let plan = &monitor.plan;
        Self {
            id: plan.id.to_string(),
            label: plan.label.as_ref().map(ToString::to_string),
            state: pb::ResourceMonitorState::from(monitor.state()).into(),
            started_at_unix_micros: plan.started_at.unix_micros(),
            deadline_unix_micros: plan.deadline().unix_micros(),
            duration_seconds: seconds(plan.schedule.duration()),
            interval_seconds: seconds(plan.schedule.interval()),
            sample_count: monitor.sample_count,
            last_sample_at_unix_micros: monitor.last_sample_at.map(MonitorTime::unix_micros),
            ended_at_unix_micros: monitor.ending.map(|ending| ending.ended_at.unix_micros()),
        }
    }
}

impl TryFrom<pb::ResourceMonitor> for ResourceMonitor {
    type Error = DecodeModelError;

    fn try_from(monitor: pb::ResourceMonitor) -> Result<Self, Self::Error> {
        let reason = match pb::ResourceMonitorState::try_from(monitor.state) {
            Ok(pb::ResourceMonitorState::Running) => None,
            Ok(pb::ResourceMonitorState::Finished) => Some(ResourceMonitorEndReason::Finished),
            Ok(pb::ResourceMonitorState::Stopped) => Some(ResourceMonitorEndReason::Stopped),
            Ok(pb::ResourceMonitorState::Interrupted) => {
                Some(ResourceMonitorEndReason::Interrupted)
            }
            Ok(pb::ResourceMonitorState::Unspecified) | Err(_) => {
                return Err(DecodeModelError::UnknownEnum("state"));
            }
        };
        let ending = reason
            .map(|reason| {
                monitor
                    .ended_at_unix_micros
                    .map(|ended_at| ResourceMonitorEnding {
                        reason,
                        ended_at: MonitorTime::from_unix_micros(ended_at),
                    })
                    .ok_or(DecodeModelError::MissingField("ended_at_unix_micros"))
            })
            .transpose()?;
        Ok(Self {
            plan: ResourceMonitorPlan {
                id: ResourceMonitorId::try_new(monitor.id)
                    .map_err(|_| DecodeModelError::InvalidField("id"))?,
                label: monitor
                    .label
                    .map(ResourceMonitorLabel::try_new)
                    .transpose()
                    .map_err(|_| DecodeModelError::InvalidField("label"))?,
                started_at: MonitorTime::from_unix_micros(monitor.started_at_unix_micros),
                schedule: ResourceMonitorSchedule::try_new(
                    Duration::from_secs(monitor.duration_seconds.into()),
                    Some(Duration::from_secs(monitor.interval_seconds.into())),
                )
                .map_err(|_| DecodeModelError::InvalidField("interval_seconds"))?,
            },
            ending,
            sample_count: monitor.sample_count,
            last_sample_at: monitor
                .last_sample_at_unix_micros
                .map(MonitorTime::from_unix_micros),
        })
    }
}

impl From<CpuSummary> for pb::CpuSummary {
    fn from(cpu: CpuSummary) -> Self {
        Self {
            average_percent: cpu.average.get(),
            median_percent: cpu.median.get(),
            p95_percent: cpu.p95.get(),
            max_percent: cpu.max.get(),
            sample_count: cpu.samples,
        }
    }
}

impl From<MemorySummary> for pb::MemorySummary {
    fn from(rss: MemorySummary) -> Self {
        Self {
            first_bytes: rss.first.get(),
            last_bytes: rss.last.get(),
            max_bytes: rss.max.get(),
        }
    }
}

impl From<&MultiplexerServerSummary> for pb::MultiplexerServerSummary {
    fn from(server: &MultiplexerServerSummary) -> Self {
        Self {
            multiplexer: pb::TerminalMultiplexer::from(server.multiplexer).into(),
            pid: server.pid.get(),
            restarts: server.restarts,
            cpu: server.cpu.map(Into::into),
            rss: Some(server.rss.into()),
            threads_max: server.threads_max,
            clients_last: server.clients.map(|clients| clients.last),
            clients_max: server.clients.map(|clients| clients.max),
            sessions_last: server.sessions_last,
            sessions_max: server.sessions_max,
            holders: server.holders.as_ref().map(Into::into),
        }
    }
}

impl From<&ProcessSummary> for pb::ProcessSummary {
    fn from(process: &ProcessSummary) -> Self {
        Self {
            pid: process.pid.get(),
            command: process.command.to_string(),
            sample_count: process.samples,
            cpu_average_percent: share(process.cpu_average),
            cpu_max_percent: share(process.cpu_max),
            rss_last_bytes: process.rss_last.get(),
            rss_max_bytes: process.rss_max.get(),
        }
    }
}

impl From<&SessionSummary> for pb::SessionSummary {
    fn from(session: &SessionSummary) -> Self {
        Self {
            name: session.name.to_string(),
            sample_count: session.samples,
            cpu: session.cpu.map(Into::into),
            rss: Some(session.rss.into()),
            processes_last: session.processes_last,
            processes_max: session.processes_max,
            clients_last: session.clients.map(|clients| clients.last),
            clients_max: session.clients.map(|clients| clients.max),
            top_processes: session.top_processes.iter().map(Into::into).collect(),
        }
    }
}

impl From<&ProcessGroupSummary> for pb::ProcessGroupSummary {
    fn from(group: &ProcessGroupSummary) -> Self {
        Self {
            sample_count: group.samples,
            cpu: group.cpu.map(Into::into),
            rss: Some(group.rss.into()),
            processes_last: group.processes_last,
            processes_max: group.processes_max,
        }
    }
}

impl From<&SystemSummary> for pb::SystemSummary {
    fn from(system: &SystemSummary) -> Self {
        Self {
            cpu_count: system.cpu_count,
            load_average_mean: system.load_average_mean,
            load_average_max: system.load_average_max,
            memory_total_bytes: system.memory_total.get(),
            memory_available_min_bytes: system.memory_available_min.get(),
            memory_available_last_bytes: system.memory_available_last.get(),
        }
    }
}

impl From<&ResourceReport> for pb::ResourceReport {
    fn from(report: &ResourceReport) -> Self {
        let coverage = report.coverage;
        Self {
            monitor: Some((&report.monitor).into()),
            first_sample_at_unix_micros: coverage.first_sample_at.map(MonitorTime::unix_micros),
            last_sample_at_unix_micros: coverage.last_sample_at.map(MonitorTime::unix_micros),
            sample_count: coverage.sample_count,
            gap_count: coverage.gap_count,
            gap_seconds: coverage.gap_total.as_secs(),
            multiplexer_server: report.multiplexer_server.as_ref().map(Into::into),
            session_count: report.session_count,
            sessions: report.sessions.iter().map(Into::into).collect(),
            mimux_server: report.mimux_server.as_ref().map(Into::into),
            mimux_gui: report.mimux_gui.as_ref().map(Into::into),
            system: report.system.as_ref().map(Into::into),
            observations: report
                .observations
                .iter()
                .map(ToString::to_string)
                .collect(),
            traffic: report.traffic.as_ref().map_or_else(Vec::new, |summary| {
                summary
                    .usage
                    .clients()
                    .iter()
                    .map(|traffic| client_traffic(traffic, summary.peak(traffic.client())))
                    .collect()
            }),
            traffic_intervals: report
                .traffic
                .as_ref()
                .map_or(0, |summary| summary.intervals),
        }
    }
}

impl From<&MultiplexerServerUsage> for pb::MultiplexerServerUsage {
    fn from(server: &MultiplexerServerUsage) -> Self {
        let (clients, control_clients, holders) = match &server.companions {
            MultiplexerCompanions::Tmux {
                clients,
                control_clients,
            } => (Some(*clients), Some(*control_clients), None),
            MultiplexerCompanions::HerdrCore { holders } => {
                (None, None, holders.as_ref().map(Into::into))
            }
        };
        Self {
            multiplexer: pb::TerminalMultiplexer::from(server.multiplexer()).into(),
            pid: server.pid.get(),
            cpu_percent: share(server.cpu),
            rss_bytes: server.rss.get(),
            threads: server.threads,
            clients,
            control_clients,
            holders,
        }
    }
}

impl From<&ProcessUsage> for pb::ProcessUsage {
    fn from(process: &ProcessUsage) -> Self {
        Self {
            pid: process.pid.get(),
            command: process.command.to_string(),
            cpu_percent: share(process.cpu),
            rss_bytes: process.rss.get(),
        }
    }
}

impl From<&SessionUsage> for pb::SessionUsage {
    fn from(session: &SessionUsage) -> Self {
        Self {
            name: session.name.to_string(),
            cpu_percent: share(session.cpu),
            rss_bytes: session.rss.get(),
            processes: session.processes,
            panes: session.panes,
            clients: session.clients,
            top_processes: session.top_processes.iter().map(Into::into).collect(),
        }
    }
}

impl From<&ProcessGroupUsage> for pb::ProcessGroupUsage {
    fn from(group: &ProcessGroupUsage) -> Self {
        Self {
            cpu_percent: share(group.cpu),
            rss_bytes: group.rss.get(),
            processes: group.processes,
        }
    }
}

impl From<&ResourceSnapshot> for pb::ResourceSnapshot {
    fn from(snapshot: &ResourceSnapshot) -> Self {
        let sample = &snapshot.sample;
        let system = sample.system;
        Self {
            sampled_at_unix_micros: sample.sampled_at.unix_micros(),
            window_millis: u32::try_from(snapshot.window.as_millis()).unwrap_or(u32::MAX),
            multiplexer_server: sample.multiplexer_server.as_ref().map(Into::into),
            session_count: snapshot.session_count,
            sessions: sample.sessions.iter().map(Into::into).collect(),
            mimux_server: sample.mimux_server.as_ref().map(Into::into),
            mimux_gui: sample.mimux_gui.as_ref().map(Into::into),
            system: Some(pb::SystemUsage {
                cpu_count: system.cpu_count,
                load_average_1m: system.load_average.one_minute,
                load_average_5m: system.load_average.five_minutes,
                load_average_15m: system.load_average.fifteen_minutes,
                memory_total_bytes: system.memory_total.get(),
                memory_available_bytes: system.memory_available.get(),
            }),
            traffic: clients_traffic(&snapshot.traffic),
        }
    }
}

fn clients_traffic(usage: &TrafficUsage) -> Vec<pb::ClientTraffic> {
    usage
        .clients()
        .iter()
        .map(|traffic| client_traffic(traffic, None))
        .collect()
}

fn client_traffic(
    traffic: &ClientTraffic,
    interval_peak: Option<TrafficBytes>,
) -> pb::ClientTraffic {
    use pb::{call_traffic::Route, traffic_client::Client};

    let quic = traffic.quic();
    pb::ClientTraffic {
        client: Some(pb::TrafficClient {
            client: Some(match traffic.client() {
                TrafficClient::Device(device) => Client::Device(pb::TrafficDevice {
                    id: device.id.as_str().to_owned(),
                    label: device.label.as_str().to_owned(),
                }),
                TrafficClient::Local => Client::Local(true),
                TrafficClient::Address(address) => Client::Address(address.to_string()),
                TrafficClient::Others => Client::Others(true),
            }),
        }),
        streams: traffic
            .streams()
            .map(|(kind, bytes)| pb::StreamTraffic {
                kind: pb::TrafficStreamKind::from(kind).into(),
                bytes: Some(bytes.into()),
            })
            .collect(),
        calls: traffic
            .routes()
            .iter()
            .filter(|(_, call)| !call.is_zero())
            .map(|(route, call)| pb::CallTraffic {
                route: Some(match route {
                    TrafficRoute::Grpc(method) => Route::GrpcMethod(method.as_str().to_owned()),
                    TrafficRoute::Http => Route::Http(true),
                    TrafficRoute::OtherMethods => Route::OtherMethods(true),
                }),
                calls: call.calls,
                bytes: Some(call.bytes.into()),
            })
            .collect(),
        quic: (!quic.is_zero()).then(|| quic.into()),
        sessions_open: traffic.sessions_open(),
        interval_peak: interval_peak.map(Into::into),
    }
}

impl From<TrafficBytes> for pb::TrafficBytes {
    fn from(bytes: TrafficBytes) -> Self {
        Self {
            sent: bytes.sent,
            received: bytes.received,
        }
    }
}

impl From<QuicTraffic> for pb::QuicTraffic {
    fn from(quic: QuicTraffic) -> Self {
        Self {
            connections: quic.connections,
            datagrams_sent: quic.datagrams_sent,
            datagrams_received: quic.datagrams_received,
            bytes: Some(quic.bytes.into()),
            ack_frames_sent: quic.ack_frames_sent,
            ack_frames_received: quic.ack_frames_received,
            lost_packets: quic.lost_packets,
            lost_bytes: quic.lost_bytes,
        }
    }
}

impl TryFrom<pb::TrafficStreamKind> for TrafficStreamKind {
    type Error = DecodeModelError;

    fn try_from(kind: pb::TrafficStreamKind) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|candidate| pb::TrafficStreamKind::from(*candidate) == kind)
            .ok_or(DecodeModelError::UnknownEnum("kind"))
    }
}

impl From<TrafficStreamKind> for pb::TrafficStreamKind {
    fn from(kind: TrafficStreamKind) -> Self {
        match kind {
            TrafficStreamKind::Terminal => Self::Terminal,
            TrafficStreamKind::Activity => Self::Activity,
            TrafficStreamKind::ProfileTabs => Self::ProfileTabs,
            TrafficStreamKind::SystemSettings => Self::SystemSettings,
            TrafficStreamKind::CatalogChanges => Self::CatalogChanges,
            TrafficStreamKind::RemoteHosts => Self::RemoteHosts,
            TrafficStreamKind::Agents => Self::Agents,
            TrafficStreamKind::AppItems => Self::AppItems,
            TrafficStreamKind::Usage => Self::Usage,
            TrafficStreamKind::PhoneCard => Self::PhoneCard,
            TrafficStreamKind::Workspace => Self::Workspace,
            TrafficStreamKind::GitBranches => Self::GitBranches,
            TrafficStreamKind::TaskChanges => Self::TaskChanges,
            TrafficStreamKind::Pairing => Self::Pairing,
            TrafficStreamKind::ConnectionHeartbeat => Self::ConnectionHeartbeat,
            TrafficStreamKind::Unopened => Self::Unopened,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_kinds_round_trip() {
        for kind in TrafficStreamKind::ALL {
            assert_eq!(
                TrafficStreamKind::try_from(pb::TrafficStreamKind::from(kind)),
                Ok(kind)
            );
        }
        assert!(TrafficStreamKind::try_from(pb::TrafficStreamKind::Unspecified).is_err());
    }

    #[test]
    fn monitors_round_trip_and_need_an_end_once_ended() {
        let monitor = ResourceMonitor {
            plan: ResourceMonitorPlan {
                id: ResourceMonitorId::from_bits(0xbeef),
                label: ResourceMonitorLabel::try_new("tmux".to_owned()).ok(),
                started_at: MonitorTime::from_unix_micros(1_000_000),
                schedule: ResourceMonitorSchedule::try_new(
                    Duration::from_hours(2),
                    Some(Duration::from_secs(30)),
                )
                .unwrap(),
            },
            ending: Some(ResourceMonitorEnding {
                reason: ResourceMonitorEndReason::Stopped,
                ended_at: MonitorTime::from_unix_micros(9_000_000),
            }),
            sample_count: 3,
            last_sample_at: Some(MonitorTime::from_unix_micros(8_000_000)),
        };
        let message = pb::ResourceMonitor::from(&monitor);
        assert_eq!(message.state(), pb::ResourceMonitorState::Stopped);
        assert_eq!(message.deadline_unix_micros, 7_201_000_000);
        assert_eq!(ResourceMonitor::try_from(message.clone()), Ok(monitor));
        let unended = pb::ResourceMonitor {
            ended_at_unix_micros: None,
            ..message.clone()
        };
        assert_eq!(
            ResourceMonitor::try_from(unended),
            Err(DecodeModelError::MissingField("ended_at_unix_micros"))
        );
        let unspecified = pb::ResourceMonitor {
            state: 0,
            ..message
        };
        assert!(ResourceMonitor::try_from(unspecified).is_err());
    }
}
