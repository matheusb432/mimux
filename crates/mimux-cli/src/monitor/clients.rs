//! `mimux monitor clients`: what paired browsers reported about their pages, stream connections,
//! and failures, as this box keeps it.

use std::{
    fmt::Write as _,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_models::connections::{
    PairedDeviceId,
    client_event::{
        CLIENT_EVENT_RETENTION, ClientEventTime, PageVisibility, StoredClientEvent,
        summary::{ClientEventTally, events_by_device},
        text::listing_text,
    },
};
use mimux_wire::client_event_fields::encode_client_event_fields;
use serde::Serialize;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const SINCE_MIN: Duration = Duration::from_mins(1);

/// What one listing read.
struct Listing {
    since: ClientEventTime,
    events: Vec<StoredClientEvent>,
    unreadable: u32,
}

pub(super) async fn run(
    port: mimux_models::connections::ConfiguredServerPort,
    since: Duration,
    device: Option<PairedDeviceId>,
    json: bool,
) -> Result<Outcome, Error> {
    let since = now().saturating_sub(since);
    let listing = rpc::connect(port)
        .await?
        .list_client_events_since(since, device.as_ref())
        .await
        .map_err(|status| rpc::error(&status))?;
    let listing = Listing {
        since,
        events: listing.events,
        unreadable: listing.unreadable,
    };
    if json {
        return Outcome::json(ExitCode::Success, &ClientEventsReport::from(&listing));
    }
    Ok(Outcome::success(render(&listing)))
}

fn render(listing: &Listing) -> String {
    let mut text = format!("since: {}\n", listing.since);
    if listing.unreadable > 0 {
        let _ = writeln!(
            text,
            "unreadable: {} events this build cannot read",
            listing.unreadable
        );
    }
    if listing.events.is_empty() {
        text.push_str("No paired browser reported events since then.");
        return text;
    }
    text.push('\n');
    text.push_str(listing_text(&listing.events, None).trim_end());
    text
}

fn now() -> ClientEventTime {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    ClientEventTime::from_unix_millis(millis)
}

/// Reads how far back to list, such as `90m`, `24h`, or `14d`: 1 minute to the 30 days the
/// server keeps events.
pub(super) fn parse_since(value: &str) -> Result<Duration, String> {
    let duration = match value.strip_suffix('d') {
        Some(days) => days
            .parse::<u64>()
            .ok()
            .and_then(|days| days.checked_mul(24))
            .map(Duration::from_hours)
            .ok_or_else(|| "expected a duration such as 90m, 24h, or 14d".to_owned())?,
        None => super::parse_duration(value)?,
    };
    if !(SINCE_MIN..=CLIENT_EVENT_RETENTION).contains(&duration) {
        return Err("expected 1 minute to 30 days".to_owned());
    }
    Ok(duration)
}

pub(super) fn parse_device(value: &str) -> Result<PairedDeviceId, String> {
    PairedDeviceId::parse(value.to_owned())
        .map_err(|_| "expected a device ID as `mimux devices list` prints it".to_owned())
}

/// Times are RFC 3339 UTC instants to the millisecond; durations among the fields are in
/// milliseconds.
#[derive(Serialize)]
struct ClientEventsReport {
    schema_version: u8,
    since: String,
    /// Kept events this build could not read.
    unreadable: u32,
    devices: Vec<DeviceRecord>,
}

#[derive(Serialize)]
struct DeviceRecord {
    /// Absent for reports no paired device made.
    #[serde(skip_serializing_if = "Option::is_none")]
    device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_label: Option<String>,
    tally: TallyRecord,
    /// Earliest first.
    events: Vec<EventRecord>,
}

#[derive(Serialize)]
struct TallyRecord {
    events: u32,
    visible_ms: u64,
    page_starts: u32,
    sessions_opened: u32,
    open_failures_at_bootstrap: u32,
    open_failures_at_handshake: u32,
    open_timeouts: u32,
    opens_abandoned: u32,
    sessions_lost_visible: u32,
    sessions_lost_hidden: u32,
    /// Both of the next two.
    sessions_unresponsive: u32,
    sessions_unresponsive_visible: u32,
    sessions_unresponsive_hidden: u32,
    terminal_open_failures: u32,
    terminals_failed: u32,
    gateway_moves: u32,
    service_worker_fallbacks: u32,
    panics: u32,
    errors: u32,
    warnings: u32,
}

impl From<&ClientEventTally> for TallyRecord {
    fn from(tally: &ClientEventTally) -> Self {
        Self {
            events: tally.events,
            visible_ms: u64::try_from(tally.visible.as_millis()).unwrap_or(u64::MAX),
            page_starts: tally.page_starts,
            sessions_opened: tally.sessions_opened,
            open_failures_at_bootstrap: tally.open_failures_at_bootstrap,
            open_failures_at_handshake: tally.open_failures_at_handshake,
            open_timeouts: tally.open_timeouts,
            opens_abandoned: tally.opens_abandoned,
            sessions_lost_visible: tally.sessions_lost_visible,
            sessions_lost_hidden: tally.sessions_lost_hidden,
            sessions_unresponsive: tally
                .sessions_unresponsive_visible
                .saturating_add(tally.sessions_unresponsive_hidden),
            sessions_unresponsive_visible: tally.sessions_unresponsive_visible,
            sessions_unresponsive_hidden: tally.sessions_unresponsive_hidden,
            terminal_open_failures: tally.terminal_open_failures,
            terminals_failed: tally.terminals_failed,
            gateway_moves: tally.gateway_moves,
            service_worker_fallbacks: tally.service_worker_fallbacks,
            panics: tally.panics,
            errors: tally.errors,
            warnings: tally.warnings,
        }
    }
}

#[derive(Serialize)]
struct EventRecord {
    id: i64,
    occurred_at: String,
    received_at: String,
    page_visible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    gateway: Option<String>,
    kind: &'static str,
    fields: serde_json::Value,
}

impl From<&StoredClientEvent> for EventRecord {
    fn from(stored: &StoredClientEvent) -> Self {
        let event = &stored.event;
        Self {
            id: stored.id.get(),
            occurred_at: event.occurred_at.to_string(),
            received_at: stored.received_at.to_string(),
            page_visible: event.page == PageVisibility::Visible,
            gateway: event.gateway.as_ref().map(ToString::to_string),
            kind: event.kind.name(),
            fields: encode_client_event_fields(&event.kind),
        }
    }
}

impl From<&Listing> for ClientEventsReport {
    fn from(listing: &Listing) -> Self {
        Self {
            schema_version: super::SCHEMA_VERSION,
            since: listing.since.to_string(),
            unreadable: listing.unreadable,
            devices: events_by_device(&listing.events)
                .iter()
                .map(|group| DeviceRecord {
                    device_id: group.device.map(|device| device.id.as_str().to_owned()),
                    device_label: group
                        .device
                        .and_then(|device| device.label.as_ref())
                        .map(|label| label.as_str().to_owned()),
                    tally: TallyRecord::from(&group.tally),
                    events: group
                        .events
                        .iter()
                        .copied()
                        .map(EventRecord::from)
                        .collect(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::client_event::{
        ClientEvent, ClientEventKey, ClientEventKind, StoredClientEventId,
    };

    use super::*;

    #[test]
    fn since_reads_minutes_hours_and_days_within_retention() {
        assert_eq!(parse_since("90m"), Ok(Duration::from_mins(90)));
        assert_eq!(parse_since("14d"), Ok(Duration::from_hours(14 * 24)));
        assert_eq!(parse_since("30d"), Ok(CLIENT_EVENT_RETENTION));
        for refused in ["31d", "30s", "d", "soon"] {
            assert!(parse_since(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn json_events_carry_their_kind_and_fields() {
        let listing = Listing {
            since: ClientEventTime::from_unix_millis(0),
            events: vec![StoredClientEvent {
                id: StoredClientEventId::new(9),
                device: None,
                received_at: ClientEventTime::from_unix_millis(2_000),
                event: ClientEvent {
                    key: ClientEventKey::new(1),
                    occurred_at: ClientEventTime::from_unix_millis(1_000),
                    page: PageVisibility::Hidden,
                    gateway: None,
                    kind: ClientEventKind::PageShown {
                        hidden_for: Duration::from_millis(750),
                    },
                },
            }],
            unreadable: 0,
        };

        let report = serde_json::to_value(ClientEventsReport::from(&listing)).unwrap();

        assert_eq!(
            report["devices"][0]["events"][0],
            serde_json::json!({
                "id": 9,
                "occurred_at": "1970-01-01T00:00:01.000Z",
                "received_at": "1970-01-01T00:00:02.000Z",
                "page_visible": false,
                "kind": "page_shown",
                "fields": { "hidden_for_ms": 750 },
            })
        );
        assert_eq!(report["devices"][0]["tally"]["events"], 1);
        assert!(report["devices"][0].get("device_id").is_none());
    }

    #[test]
    fn an_empty_listing_says_so() {
        let listing = Listing {
            since: ClientEventTime::from_unix_millis(0),
            events: Vec::new(),
            unreadable: 2,
        };
        assert_eq!(
            render(&listing),
            "since: 1970-01-01T00:00:00.000Z\nunreadable: 2 events this build cannot read\n\
             No paired browser reported events since then."
        );
    }
}
