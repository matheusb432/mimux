//! Records what this box's multiplexer, sessions, mimux, and system use through the server's
//! resource monitors; reports and snapshots are the text the server renders. It also reads what
//! paired browsers reported about their connections.

use std::{fmt::Write as _, time::Duration};

use mimux_client::{
    MimuxClient, RpcError, RpcErrorKind, client_events::ClientEventListing, request,
};
use mimux_models::{
    connections::{
        ConfiguredServerPort,
        client_event::{ClientEventTime, text::listing_text},
    },
    resource_monitors::{
        ResourceMonitor, ResourceMonitorId, ResourceMonitorLabel, ResourceMonitorSchedule,
        report::ReportTopCount,
    },
};
use mimux_wire::pb;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server};

const MINUTES_DEFAULT: u32 = 60;
/// How far back a clients answer reaches, which holds the stretch a decision about the phone's
/// connections reads.
const CLIENTS_WINDOW: Duration = Duration::from_hours(14 * 24);
/// Bounds the events a clients answer shows per device; its tally counts them all.
const CLIENT_EVENTS_SHOWN_PER_DEVICE: usize = 40;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    action: MonitorAction,
    /// For report and stop.
    id: Option<String>,
    /// For start: 1 to 1440; defaults to 60.
    minutes: Option<u32>,
    /// For start: 5 to 600; defaults to 30, longer past 12 hours.
    interval_seconds: Option<u32>,
    /// For start: up to 64 characters.
    label: Option<String>,
    /// For report and snapshot: top sessions by CPU and memory, 1 to 32; defaults to 8.
    top: Option<u32>,
}

/// start, list, report on, or stop recordings; snapshot samples now; clients reads 14 days of
/// browser reports.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq)]
#[serde(rename_all = "lowercase")]
enum MonitorAction {
    Start,
    List,
    Report,
    Stop,
    Snapshot,
    Clients,
}

impl MonitorAction {
    const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::List => "list",
            Self::Report => "report",
            Self::Stop => "stop",
            Self::Snapshot => "snapshot",
            Self::Clients => "clients",
        }
    }
}

/// What the call asks of the monitors, decoded from the parameters.
#[derive(Debug, PartialEq)]
enum Request {
    Start {
        schedule: ResourceMonitorSchedule,
        label: Option<ResourceMonitorLabel>,
    },
    List,
    Report {
        id: ResourceMonitorId,
        top: Option<ReportTopCount>,
    },
    Stop(ResourceMonitorId),
    Snapshot {
        top: Option<ReportTopCount>,
    },
    Clients,
}

impl TryFrom<Parameters> for Request {
    type Error = ToolError;

    fn try_from(parameters: Parameters) -> Result<Self, Self::Error> {
        refuse_stray_fields(&parameters)?;
        let invalid = |error: &dyn std::fmt::Display| ToolError::InvalidInput(error.to_string());
        let action = parameters.action;
        Ok(match action {
            MonitorAction::Start => {
                let minutes = parameters.minutes.unwrap_or(MINUTES_DEFAULT);
                let interval = parameters
                    .interval_seconds
                    .map(|seconds| Duration::from_secs(seconds.into()));
                let schedule =
                    ResourceMonitorSchedule::try_new(Duration::from_mins(minutes.into()), interval)
                        .map_err(|error| invalid(&error))?;
                let label = parameters
                    .label
                    .map(ResourceMonitorLabel::try_new)
                    .transpose()
                    .map_err(|error| invalid(&error))?;
                Self::Start { schedule, label }
            }
            MonitorAction::List => Self::List,
            MonitorAction::Report => Self::Report {
                id: parse_id(action, parameters.id)?,
                top: parse_top(parameters.top)?,
            },
            MonitorAction::Stop => Self::Stop(parse_id(action, parameters.id)?),
            MonitorAction::Snapshot => Self::Snapshot {
                top: parse_top(parameters.top)?,
            },
            MonitorAction::Clients => Self::Clients,
        })
    }
}

/// Refuses the first field given that applies to other actions than the call's.
fn refuse_stray_fields(parameters: &Parameters) -> Result<(), ToolError> {
    use MonitorAction::{Report, Snapshot, Start, Stop};

    let fields: [(&str, bool, &[MonitorAction]); 5] = [
        ("id", parameters.id.is_some(), &[Report, Stop]),
        ("minutes", parameters.minutes.is_some(), &[Start]),
        (
            "interval_seconds",
            parameters.interval_seconds.is_some(),
            &[Start],
        ),
        ("label", parameters.label.is_some(), &[Start]),
        ("top", parameters.top.is_some(), &[Report, Snapshot]),
    ];
    let Some((field, _, actions)) = fields
        .iter()
        .find(|(_, given, actions)| *given && !actions.contains(&parameters.action))
    else {
        return Ok(());
    };
    let actions = actions
        .iter()
        .map(|action| action.name())
        .collect::<Vec<_>>();
    Err(ToolError::InvalidInput(format!(
        "{field} applies only to {}",
        actions.join(" and ")
    )))
}

fn parse_id(action: MonitorAction, raw: Option<String>) -> Result<ResourceMonitorId, ToolError> {
    let raw =
        raw.ok_or_else(|| ToolError::InvalidInput(format!("action={} needs id", action.name())))?;
    ResourceMonitorId::try_new(raw).map_err(|error| ToolError::InvalidInput(error.to_string()))
}

fn parse_top(raw: Option<u32>) -> Result<Option<ReportTopCount>, ToolError> {
    let invalid = |_| ToolError::InvalidInput(format!("top is 1 to {}", ReportTopCount::MAX));
    raw.map(|top| ReportTopCount::try_new(top).map_err(invalid))
        .transpose()
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let call = Request::try_from(parameters)?;
    let connection = server.connect().await?;
    let client = &connection.client;
    match call {
        Request::Start { schedule, label } => {
            let id = client
                .resource_monitors()
                .start_resource_monitor(request(pb::StartResourceMonitorRequest {
                    duration_seconds: whole_seconds(schedule.duration()),
                    interval_seconds: Some(whole_seconds(schedule.interval())),
                    label: label.map(|label| label.to_string()),
                }))
                .await
                .map_err(monitor_error)?
                .into_inner()
                .monitor_id;
            let id = ResourceMonitorId::try_new(id).map_err(|_| ToolError::InvalidResponse {
                what: "resource monitor",
                source: mimux_wire::DecodeModelError::InvalidField("monitor_id"),
            })?;
            let monitor = get(client, &id).await?;
            Ok(render_started(&monitor, connection.port))
        }
        Request::List => {
            let monitors = client
                .resource_monitors()
                .list_resource_monitors(request(pb::ListResourceMonitorsRequest {}))
                .await
                .map_err(monitor_error)?
                .into_inner()
                .monitors
                .into_iter()
                .map(decode_monitor)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(render_monitors(&monitors))
        }
        Request::Report { id, top } => Ok(client
            .resource_monitors()
            .get_resource_monitor_report(request(pb::GetResourceMonitorReportRequest {
                monitor_id: id.to_string(),
                top_count: top.map(top_count),
            }))
            .await
            .map_err(monitor_error)?
            .into_inner()
            .text),
        Request::Stop(id) => {
            client
                .resource_monitors()
                .stop_resource_monitor(request(pb::StopResourceMonitorRequest {
                    monitor_id: id.to_string(),
                }))
                .await
                .map_err(monitor_error)?;
            let monitor = get(client, &id).await?;
            Ok(format!("{monitor}\n"))
        }
        Request::Snapshot { top } => Ok(client
            .resource_monitors()
            .get_resource_snapshot(request(pb::GetResourceSnapshotRequest {
                top_count: top.map(top_count),
            }))
            .await
            .map_err(monitor_error)?
            .into_inner()
            .text),
        Request::Clients => {
            let since = client_event_now().saturating_sub(CLIENTS_WINDOW);
            let listing = client
                .list_client_events_since(since, None)
                .await
                .map_err(ToolError::rpc)?;
            Ok(render_clients(since, &listing))
        }
    }
}

fn client_event_now() -> ClientEventTime {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    ClientEventTime::from_unix_millis(millis)
}

/// A `since:` header, then each device's tally and latest events.
fn render_clients(since: ClientEventTime, listing: &ClientEventListing) -> String {
    let mut text = format!("since: {since}\n");
    if listing.unreadable > 0 {
        let _ = writeln!(text, "unreadable: {}", listing.unreadable);
    }
    if listing.events.is_empty() {
        text.push_str("no paired browser reported events since then\n");
        return text;
    }
    text.push_str(&listing_text(
        &listing.events,
        Some(CLIENT_EVENTS_SHOWN_PER_DEVICE),
    ));
    text
}

async fn get(client: &MimuxClient, id: &ResourceMonitorId) -> Result<ResourceMonitor, ToolError> {
    client
        .resource_monitors()
        .get_resource_monitor(request(pb::GetResourceMonitorRequest {
            monitor_id: id.to_string(),
        }))
        .await
        .map_err(monitor_error)?
        .into_inner()
        .monitor
        .ok_or(ToolError::InvalidResponse {
            what: "resource monitor",
            source: mimux_wire::DecodeModelError::MissingField("monitor"),
        })
        .and_then(decode_monitor)
}

fn decode_monitor(monitor: pb::ResourceMonitor) -> Result<ResourceMonitor, ToolError> {
    ResourceMonitor::try_from(monitor).map_err(|source| ToolError::InvalidResponse {
        what: "resource monitor",
        source,
    })
}

/// Points unknown monitors and refused state changes at the listing, which shows each
/// monitor's state.
fn monitor_error(status: tonic::Status) -> ToolError {
    let error = RpcError::from(status);
    match error.kind() {
        RpcErrorKind::NotFound | RpcErrorKind::Conflict => ToolError::Refused(format!(
            "{}; action=list shows each kept monitor and its state",
            crate::rpc_text(&error)
        )),
        RpcErrorKind::InvalidArgument | RpcErrorKind::Unavailable | RpcErrorKind::Unexpected => {
            ToolError::Rpc(error)
        }
    }
}

/// Bounded by the schedule's 24 hours.
fn whole_seconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

fn top_count(top: ReportTopCount) -> u32 {
    u32::try_from(top.get()).unwrap_or(ReportTopCount::MAX)
}

/// The recording's line, then how to wait for it to end and read its report.
fn render_started(monitor: &ResourceMonitor, port: ConfiguredServerPort) -> String {
    let id = &monitor.plan.id;
    format!(
        "{monitor}\nwait with `mimux --port {port} monitor wait {id}` as a background process, \
         then call monitor with action=report and id={id}\n"
    )
}

/// One recording per line, newest first as the server lists them.
fn render_monitors(monitors: &[ResourceMonitor]) -> String {
    let mut text = String::new();
    for monitor in monitors {
        let _ = writeln!(text, "{monitor}");
    }
    if text.is_empty() {
        text.push_str("no monitors are kept\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::resource_monitors::{
        MonitorTime, ResourceMonitorEndReason, ResourceMonitorEnding, ResourceMonitorPlan,
    };

    use super::*;

    const STARTED_AT_MICROS: i64 = 1_794_150_000_000_000;

    #[test]
    fn the_field_docs_state_the_bounds_decoding_applies() {
        use mimux_models::resource_monitors::{
            RESOURCE_MONITOR_DURATION_MAX, RESOURCE_MONITOR_DURATION_MIN,
            RESOURCE_MONITOR_INTERVAL_DEFAULT, RESOURCE_MONITOR_INTERVAL_MAX,
            RESOURCE_MONITOR_INTERVAL_MIN,
        };

        let doc = crate::fixtures::field_doc::<Parameters>;
        assert!(doc("minutes").starts_with(&format!(
            "For start: {} to {}; defaults to {MINUTES_DEFAULT}",
            RESOURCE_MONITOR_DURATION_MIN.as_secs() / 60,
            RESOURCE_MONITOR_DURATION_MAX.as_secs() / 60,
        )));
        assert!(doc("interval_seconds").starts_with(&format!(
            "For start: {} to {}; defaults to {}",
            RESOURCE_MONITOR_INTERVAL_MIN.as_secs(),
            RESOURCE_MONITOR_INTERVAL_MAX.as_secs(),
            RESOURCE_MONITOR_INTERVAL_DEFAULT.as_secs(),
        )));
        assert!(doc("label").contains(&format!(
            "up to {} characters",
            ResourceMonitorLabel::CHARS_MAX
        )));
        assert!(doc("top").contains(&format!(
            "1 to {}; defaults to {}",
            ReportTopCount::MAX,
            ReportTopCount::DEFAULT.get()
        )));
    }

    #[test]
    fn clients_read_the_window_the_action_doc_names_and_take_no_fields() {
        let schema = serde_json::to_value(schemars::schema_for!(MonitorAction)).unwrap();
        let action_doc = schema["description"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            action_doc.contains(&format!(
                "clients reads {} days of browser reports",
                CLIENTS_WINDOW.as_secs() / 86_400
            )),
            "{action_doc}"
        );
        assert!(
            CLIENTS_WINDOW <= mimux_models::connections::client_event::CLIENT_EVENT_RETENTION,
            "the server keeps the window"
        );
        assert_eq!(
            Request::try_from(parameters(MonitorAction::Clients)).ok(),
            Some(Request::Clients)
        );
        assert_eq!(
            refusal(Parameters {
                minutes: Some(90),
                ..parameters(MonitorAction::Clients)
            }),
            "minutes applies only to start"
        );
    }

    #[test]
    fn clients_answer_with_each_devices_tally_and_latest_events() {
        use mimux_models::connections::client_event::{
            ClientEvent, ClientEventKey, ClientEventKind, PageVisibility, StoredClientEvent,
            StoredClientEventId,
        };

        let since = ClientEventTime::from_unix_millis(1_794_150_000_000);
        let events = (0..=i64::try_from(CLIENT_EVENTS_SHOWN_PER_DEVICE).unwrap())
            .map(|index| StoredClientEvent {
                id: StoredClientEventId::new(index),
                device: None,
                received_at: since,
                event: ClientEvent {
                    key: ClientEventKey::new(index.unsigned_abs()),
                    occurred_at: ClientEventTime::from_unix_millis(
                        since.unix_millis() + index * 1_000,
                    ),
                    page: PageVisibility::Hidden,
                    gateway: None,
                    kind: ClientEventKind::PageHidden,
                },
            })
            .collect();
        let text = render_clients(
            since,
            &ClientEventListing {
                events,
                unreadable: 1,
            },
        );

        assert!(
            text.starts_with(
                "since: 2026-11-08T15:00:00.000Z\nunreadable: 1\ndevice: unpaired local client\n\
                 tally: events=41 visible=0ms\nearlier: 1 events\n\
                 2026-11-08T15:00:01.000Z page_hidden hidden\n"
            ),
            "{text}"
        );
        assert_eq!(text.lines().count(), 5 + CLIENT_EVENTS_SHOWN_PER_DEVICE);
        assert_eq!(
            render_clients(since, &ClientEventListing::default()),
            "since: 2026-11-08T15:00:00.000Z\nno paired browser reported events since then\n"
        );
    }

    fn parameters(action: MonitorAction) -> Parameters {
        Parameters {
            action,
            id: None,
            minutes: None,
            interval_seconds: None,
            label: None,
            top: None,
        }
    }

    fn monitor(
        bits: u32,
        label: Option<&str>,
        ending: Option<ResourceMonitorEnding>,
    ) -> ResourceMonitor {
        ResourceMonitor {
            plan: ResourceMonitorPlan {
                id: ResourceMonitorId::from_bits(bits),
                label: label.map(|label| ResourceMonitorLabel::try_new(label.to_owned()).unwrap()),
                started_at: MonitorTime::from_unix_micros(STARTED_AT_MICROS),
                schedule: ResourceMonitorSchedule::try_new(
                    Duration::from_mins(30),
                    Some(Duration::from_secs(10)),
                )
                .unwrap(),
            },
            ending,
            sample_count: 3,
            last_sample_at: None,
        }
    }

    fn refusal(parameters: Parameters) -> String {
        match Request::try_from(parameters) {
            Err(ToolError::InvalidInput(message)) => message,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn starts_default_to_an_hour_and_take_minutes_an_interval_and_a_label() {
        assert_eq!(
            Request::try_from(parameters(MonitorAction::Start)).ok(),
            Some(Request::Start {
                schedule: ResourceMonitorSchedule::try_new(Duration::from_hours(1), None).unwrap(),
                label: None,
            })
        );
        let start = Request::try_from(Parameters {
            minutes: Some(90),
            interval_seconds: Some(5),
            label: Some("build".to_owned()),
            ..parameters(MonitorAction::Start)
        });
        assert!(
            matches!(&start, Ok(Request::Start { schedule, label: Some(label) })
                if schedule.duration() == Duration::from_mins(90)
                    && schedule.interval() == Duration::from_secs(5)
                    && label.as_ref() == "build"),
            "{start:?}"
        );
        assert_eq!(
            refusal(Parameters {
                minutes: Some(0),
                ..parameters(MonitorAction::Start)
            }),
            "a resource monitor runs from 1 minute to 24 hours"
        );
        assert_eq!(
            refusal(Parameters {
                minutes: Some(1440),
                interval_seconds: Some(30),
                ..parameters(MonitorAction::Start)
            }),
            "a resource monitor spans at most 1440 intervals; sample less often or record for less time"
        );
    }

    #[test]
    fn reports_and_stops_need_an_id_and_fields_apply_only_to_their_actions() {
        let id = || Some("a1b2c3d4".to_owned());
        assert!(matches!(
            Request::try_from(Parameters {
                id: id(),
                top: Some(3),
                ..parameters(MonitorAction::Report)
            }),
            Ok(Request::Report { top: Some(top), .. }) if top.get() == 3
        ));
        assert!(matches!(
            Request::try_from(Parameters {
                id: id(),
                ..parameters(MonitorAction::Stop)
            }),
            Ok(Request::Stop(id)) if id.as_ref() == "a1b2c3d4"
        ));
        assert_eq!(
            Request::try_from(parameters(MonitorAction::Snapshot)).ok(),
            Some(Request::Snapshot { top: None })
        );

        assert_eq!(
            refusal(parameters(MonitorAction::Stop)),
            "action=stop needs id"
        );
        assert_eq!(
            refusal(Parameters {
                id: Some("A1B2C3D4".to_owned()),
                ..parameters(MonitorAction::Report)
            }),
            "a resource monitor ID is 8 lowercase hexadecimal digits"
        );
        assert_eq!(
            refusal(Parameters {
                top: Some(33),
                ..parameters(MonitorAction::Snapshot)
            }),
            "top is 1 to 32"
        );
        assert_eq!(
            refusal(Parameters {
                id: id(),
                ..parameters(MonitorAction::List)
            }),
            "id applies only to report and stop"
        );
        assert_eq!(
            refusal(Parameters {
                id: id(),
                label: Some("build".to_owned()),
                ..parameters(MonitorAction::Stop)
            }),
            "label applies only to start"
        );
        assert_eq!(
            refusal(Parameters {
                top: Some(3),
                ..parameters(MonitorAction::Start)
            }),
            "top applies only to report and snapshot"
        );
    }

    #[test]
    fn a_start_shows_the_recording_and_how_to_wait_for_it() {
        let port = ConfiguredServerPort::try_new(4747).unwrap();

        assert_eq!(
            render_started(&monitor(0xa1b2_c3d4, Some("build"), None), port),
            "a1b2c3d4 running \"build\" started 2026-11-08T15:00:00Z deadline \
             2026-11-08T15:30:00Z every 10s, 3 samples\n\
             wait with `mimux --port 4747 monitor wait a1b2c3d4` as a background process, \
             then call monitor with action=report and id=a1b2c3d4\n"
        );
    }

    #[test]
    fn listings_show_one_recording_per_line() {
        let stopped = ResourceMonitorEnding {
            reason: ResourceMonitorEndReason::Stopped,
            ended_at: MonitorTime::from_unix_micros(STARTED_AT_MICROS + 60_000_000),
        };

        assert_eq!(
            render_monitors(&[
                monitor(2, None, None),
                monitor(1, Some("idle"), Some(stopped))
            ]),
            "00000002 running started 2026-11-08T15:00:00Z deadline 2026-11-08T15:30:00Z \
             every 10s, 3 samples\n\
             00000001 stopped \"idle\" started 2026-11-08T15:00:00Z ended \
             2026-11-08T15:01:00Z every 10s, 3 samples\n"
        );
        assert_eq!(render_monitors(&[]), "no monitors are kept\n");
    }
}
