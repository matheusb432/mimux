//! One instant's usage, measured over a short window, outside any recording.

use std::{
    fmt::{self, Display, Formatter},
    time::Duration,
};

use super::{
    CompactDuration, CpuPercent, HERDR_CORE_HOLDERS_NAME, multiplexer_server_name, plural,
    report::ReportTopCount,
    sample::{
        MultiplexerCompanions, MultiplexerServerUsage, ProcessGroupUsage, ResourceSample,
        SessionUsage,
    },
    traffic::{TrafficUsage, write_clients},
};

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceSnapshot {
    /// Its sessions are the busiest and largest, busiest first.
    pub sample: ResourceSample,
    /// Every session the sample held.
    pub session_count: u32,
    /// How long the CPU shares were measured over.
    pub window: Duration,
    /// What the server exchanged with its clients since it started.
    pub traffic: TrafficUsage,
}

impl ResourceSnapshot {
    /// Keeps `top` sessions of `sample` by CPU and `top` by memory.
    #[must_use]
    pub fn new(
        mut sample: ResourceSample,
        traffic: TrafficUsage,
        window: Duration,
        top: ReportTopCount,
    ) -> Self {
        let session_count = u32::try_from(sample.sessions.len())
            .unwrap_or(u32::MAX)
            .saturating_add(sample.sessions_omitted);
        let share = |session: &SessionUsage| session.cpu.map_or(0.0, CpuPercent::get);
        sample.sessions.sort_by(|left, right| {
            share(right)
                .total_cmp(&share(left))
                .then(right.rss.cmp(&left.rss))
        });
        let mut by_memory = (0..sample.sessions.len()).collect::<Vec<_>>();
        by_memory
            .sort_by(|left, right| sample.sessions[*right].rss.cmp(&sample.sessions[*left].rss));
        let mut shown = vec![false; sample.sessions.len()];
        for index in (0..sample.sessions.len())
            .take(top.get())
            .chain(by_memory.into_iter().take(top.get()))
        {
            shown[index] = true;
        }
        sample.sessions = std::mem::take(&mut sample.sessions)
            .into_iter()
            .zip(shown)
            .filter_map(|(session, shown)| shown.then_some(session))
            .collect();
        Self {
            sample,
            session_count,
            window,
            traffic,
        }
    }
}

fn write_share(formatter: &mut Formatter<'_>, cpu: Option<CpuPercent>) -> fmt::Result {
    match cpu {
        Some(cpu) => write!(formatter, "cpu {cpu}, "),
        None => Ok(()),
    }
}

fn write_group(
    formatter: &mut Formatter<'_>,
    name: &str,
    group: &ProcessGroupUsage,
) -> fmt::Result {
    write!(formatter, "{name}: ")?;
    write_share(formatter, group.cpu)?;
    writeln!(
        formatter,
        "rss {}, {} {}",
        group.rss,
        group.processes,
        plural(group.processes, "process", "processes")
    )
}

/// Its line, and its holders' line under herdr-core.
fn write_multiplexer_server(
    formatter: &mut Formatter<'_>,
    server: &MultiplexerServerUsage,
    session_count: u32,
) -> fmt::Result {
    write!(
        formatter,
        "{}: pid {}, ",
        multiplexer_server_name(server.multiplexer()),
        server.pid
    )?;
    write_share(formatter, server.cpu)?;
    write!(
        formatter,
        "rss {}, {} {}, ",
        server.rss,
        server.threads,
        plural(server.threads, "thread", "threads"),
    )?;
    if let MultiplexerCompanions::Tmux {
        clients,
        control_clients,
    } = server.companions
    {
        write!(
            formatter,
            "{clients} {}, {control_clients} control {}, ",
            plural(clients, "client", "clients"),
            plural(control_clients, "client", "clients"),
        )?;
    }
    writeln!(
        formatter,
        "{session_count} {}",
        plural(session_count, "session", "sessions")
    )?;
    if let MultiplexerCompanions::HerdrCore {
        holders: Some(holders),
    } = &server.companions
    {
        write_group(formatter, HERDR_CORE_HOLDERS_NAME, holders)?;
    }
    Ok(())
}

impl Display for ResourceSnapshot {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let sample = &self.sample;
        writeln!(
            formatter,
            "snapshot: {}, cpu over {}",
            sample.sampled_at,
            CompactDuration(self.window)
        )?;
        if let Some(multiplexer) = sample.multiplexer_unread {
            writeln!(
                formatter,
                "{} and sessions: missing, as {} did not answer",
                multiplexer_server_name(multiplexer),
                multiplexer.as_str()
            )?;
        }
        if let Some(server) = &sample.multiplexer_server {
            write_multiplexer_server(formatter, server, self.session_count)?;
        }
        if let Some(server) = &sample.mimux_server {
            write_group(formatter, "mimux-server", server)?;
        }
        if let Some(gui) = &sample.mimux_gui {
            write_group(formatter, "mimux-gui", gui)?;
        }
        let system = sample.system;
        writeln!(
            formatter,
            "system: {} CPUs, load {:.2} {:.2} {:.2}, memory available {} of {}",
            system.cpu_count,
            system.load_average.one_minute,
            system.load_average.five_minutes,
            system.load_average.fifteen_minutes,
            system.memory_available,
            system.memory_total
        )?;
        if self.session_count > 0 {
            writeln!(
                formatter,
                "sessions: {}, showing {} by CPU and memory",
                self.session_count,
                sample.sessions.len()
            )?;
        }
        for session in &sample.sessions {
            write!(formatter, "- {}: ", session.name)?;
            write_share(formatter, session.cpu)?;
            write!(
                formatter,
                "rss {}, {} {}, {} {}",
                session.rss,
                session.processes,
                plural(session.processes, "process", "processes"),
                session.panes,
                plural(session.panes, "pane", "panes"),
            )?;
            if let Some(clients) = session.clients {
                write!(
                    formatter,
                    ", {clients} {}",
                    plural(clients, "client", "clients")
                )?;
            }
            writeln!(formatter)?;
            for process in &session.top_processes {
                write!(formatter, "  - {} pid {}: ", process.command, process.pid)?;
                write_share(formatter, process.cpu)?;
                writeln!(formatter, "rss {}", process.rss)?;
            }
        }
        if !self.traffic.is_empty() {
            writeln!(
                formatter,
                "traffic since the server started, sent to each client and received from it:"
            )?;
            write_clients(formatter, &self.traffic, |_| None)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        resource_monitors::{
            MemoryBytes, MonitorTime, ProcessId,
            reading::{LoadAverage, SystemUsage},
        },
        system_settings::TerminalMultiplexer,
    };

    fn session(name: &str, cpu: f32, rss_mib: u64) -> SessionUsage {
        SessionUsage {
            name: SessionName::try_new(name.to_owned()).unwrap(),
            cpu: CpuPercent::try_new(cpu).ok(),
            rss: MemoryBytes::MIB.saturating_mul(rss_mib),
            processes: 2,
            panes: 1,
            clients: Some(1),
            top_processes: Vec::new(),
        }
    }

    #[test]
    fn shows_the_busiest_and_the_largest_sessions_busiest_first() {
        let sample = ResourceSample {
            sampled_at: MonitorTime::from_unix_micros(0),
            multiplexer_unread: None,
            multiplexer_server: None,
            sessions: vec![
                session("big", 0.0, 4000),
                session("busy", 90.0, 10),
                session("quiet", 0.0, 5),
            ],
            sessions_omitted: 0,
            mimux_server: None,
            mimux_gui: None,
            system: SystemUsage {
                cpu_count: 4,
                load_average: LoadAverage {
                    one_minute: 0.5,
                    five_minutes: 0.25,
                    fifteen_minutes: 0.0,
                },
                memory_total: MemoryBytes::GIB.saturating_mul(8),
                memory_available: MemoryBytes::GIB.saturating_mul(4),
            },
            traffic: None,
        };
        let snapshot = ResourceSnapshot::new(
            sample,
            TrafficUsage::default(),
            Duration::from_secs(1),
            ReportTopCount::try_new(1).unwrap(),
        );
        assert_eq!(snapshot.session_count, 3);
        assert_eq!(
            snapshot.to_string(),
            "snapshot: 1970-01-01T00:00:00Z, cpu over 1s\n\
             system: 4 CPUs, load 0.50 0.25 0.00, memory available 4.00 GiB of 8.00 GiB\n\
             sessions: 3, showing 2 by CPU and memory\n\
             - busy: cpu 90.0%, rss 10.0 MiB, 2 processes, 1 pane, 1 client\n\
             - big: cpu 0.0%, rss 3.91 GiB, 2 processes, 1 pane, 1 client\n"
        );
        let mut unread = snapshot.sample.clone();
        unread.multiplexer_unread = Some(TerminalMultiplexer::Tmux);
        unread.sessions.clear();
        let unread = ResourceSnapshot::new(
            unread,
            TrafficUsage::default(),
            Duration::from_secs(1),
            ReportTopCount::DEFAULT,
        );
        assert!(
            unread.to_string().starts_with(
                "snapshot: 1970-01-01T00:00:00Z, cpu over 1s\n\
                 tmux server and sessions: missing, as tmux did not answer\n\
                 system: "
            ),
            "{unread}"
        );

        let mut herdr_core = snapshot.sample;
        herdr_core.sessions.truncate(1);
        herdr_core.sessions[0].clients = None;
        herdr_core.multiplexer_server = Some(MultiplexerServerUsage {
            pid: ProcessId::new(10),
            cpu: CpuPercent::try_new(1.5).ok(),
            rss: MemoryBytes::MIB.saturating_mul(40),
            threads: 6,
            companions: MultiplexerCompanions::HerdrCore {
                holders: Some(ProcessGroupUsage {
                    cpu: Some(CpuPercent::ZERO),
                    rss: MemoryBytes::MIB.saturating_mul(8),
                    processes: 1,
                }),
            },
        });
        let herdr_core = ResourceSnapshot::new(
            herdr_core,
            TrafficUsage::default(),
            Duration::from_secs(1),
            ReportTopCount::DEFAULT,
        );
        assert_eq!(
            herdr_core.to_string(),
            "snapshot: 1970-01-01T00:00:00Z, cpu over 1s\n\
             herdr-core server: pid 10, cpu 1.5%, rss 40.0 MiB, 6 threads, 1 session\n\
             herdr-core holders: cpu 0.0%, rss 8.0 MiB, 1 process\n\
             system: 4 CPUs, load 0.50 0.25 0.00, memory available 4.00 GiB of 8.00 GiB\n\
             sessions: 1, showing 1 by CPU and memory\n\
             - busy: cpu 90.0%, rss 10.0 MiB, 2 processes, 1 pane\n"
        );
        let mut unread = herdr_core.sample;
        unread.multiplexer_server = None;
        unread.multiplexer_unread = Some(TerminalMultiplexer::HerdrCore);
        assert!(
            ResourceSnapshot::new(
                unread,
                TrafficUsage::default(),
                Duration::from_secs(1),
                ReportTopCount::DEFAULT
            )
            .to_string()
            .contains("\nherdr-core server and sessions: missing, as herdr-core did not answer\n")
        );
    }

    #[test]
    fn snapshots_list_each_client_traffic_busiest_first() {
        use crate::{
            connections::{AuthenticatedDevice, ConnectionLabel, PairedDeviceId},
            resource_monitors::traffic::{
                CallTraffic, GrpcMethod, QuicTraffic, TrafficBytes, TrafficClient, TrafficRoute,
                TrafficStreamKind,
            },
        };

        let phone = TrafficClient::Device(AuthenticatedDevice {
            id: PairedDeviceId::parse("a".repeat(32)).unwrap(),
            label: ConnectionLabel::parse("iphone".to_owned()).unwrap(),
        });
        let mut traffic = TrafficUsage::default();
        traffic.add_stream(
            &TrafficClient::Local,
            TrafficStreamKind::Agents,
            TrafficBytes {
                sent: 100,
                received: 10,
            },
        );
        traffic.add_stream(
            &phone,
            TrafficStreamKind::Terminal,
            TrafficBytes {
                sent: 200 * 1024,
                received: 2048,
            },
        );
        traffic.add_call(
            &phone,
            TrafficRoute::Grpc(
                GrpcMethod::try_new("/mimux.v1.TerminalSessionService/ListTerminalSessions")
                    .unwrap(),
            ),
            CallTraffic {
                calls: 3,
                bytes: TrafficBytes {
                    sent: 3000,
                    received: 900,
                },
            },
        );
        traffic.add_quic(
            &phone,
            QuicTraffic {
                connections: 2,
                datagrams_sent: 1466,
                datagrams_received: 900,
                bytes: TrafficBytes {
                    sent: 300 * 1024,
                    received: 100 * 1024,
                },
                ack_frames_sent: 300,
                ack_frames_received: 800,
                lost_packets: 3,
                lost_bytes: 4096,
            },
        );
        traffic.add_sessions_open(&phone, 1);
        let mut sample = ResourceSnapshot::new(
            ResourceSample {
                sampled_at: MonitorTime::from_unix_micros(0),
                multiplexer_unread: None,
                multiplexer_server: None,
                sessions: Vec::new(),
                sessions_omitted: 0,
                mimux_server: None,
                mimux_gui: None,
                system: SystemUsage {
                    cpu_count: 4,
                    load_average: LoadAverage {
                        one_minute: 0.0,
                        five_minutes: 0.0,
                        fifteen_minutes: 0.0,
                    },
                    memory_total: MemoryBytes::GIB,
                    memory_available: MemoryBytes::GIB,
                },
                traffic: None,
            },
            traffic,
            Duration::from_secs(1),
            ReportTopCount::DEFAULT,
        )
        .to_string();
        let traffic_at = sample.find("traffic since").unwrap();
        assert_eq!(
            sample.split_off(traffic_at),
            "traffic since the server started, sent to each client and received from it:\n\
             - iphone (paired device): sent 202.9 KiB, received 2.9 KiB, 1 open session\n\
             \x20 quic: 1466 datagrams sent (300.0 KiB), 900 received (100.0 KiB), acks 300 sent \
             and 800 received, 3 packets lost (4.0 KiB), 2 connections\n\
             \x20 streams: terminal sent 200.0 KiB, received 2.0 KiB\n\
             \x20 calls: 3, sent 2.9 KiB, received 900 B\n\
             \x20 - TerminalSessionService/ListTerminalSessions: 3 calls, sent 2.9 KiB, received \
             900 B\n\
             - local: sent 100 B, received 10 B\n\
             \x20 streams: agents sent 100 B, received 10 B\n"
        );
    }
}
