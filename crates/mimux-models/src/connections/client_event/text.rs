//! Compact text for client events, as `mimux monitor clients` prints them and the `monitor`
//! tool answers: one line per event of space-separated `key=value` tokens and bare flags, with
//! free text quoted.

use std::{fmt::Write as _, time::Duration};

use super::{
    ClientEventKind, PageVisibility, ReportingDevice, SessionClose, StoredClientEvent,
    summary::{ClientEventTally, events_by_device},
};
use crate::{RemoteHostPowerDown, RemoteHostShutdownKind, RemoteHostSleepReason};

/// Each device's events under a `device:` line and a `tally:` line, earliest first, with a blank
/// line between devices. With `latest_per_device`, a device shows only that many of its latest
/// events, after an `earlier:` line counting the rest; its tally still counts every event.
#[must_use]
pub fn listing_text(events: &[StoredClientEvent], latest_per_device: Option<usize>) -> String {
    let mut text = String::new();
    for (index, group) in events_by_device(events).iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        let _ = writeln!(text, "device: {}", device_text(group.device));
        let _ = writeln!(text, "tally: {}", tally_text(&group.tally));
        let shown =
            latest_per_device.map_or(group.events.len(), |latest| latest.min(group.events.len()));
        let earlier = group.events.len() - shown;
        if earlier > 0 {
            let _ = writeln!(text, "earlier: {earlier} events");
        }
        for stored in &group.events[earlier..] {
            let _ = writeln!(text, "{}", event_text(stored));
        }
    }
    text
}

/// A device as listings name it: its label and ID, or the local socket for reports without one.
#[must_use]
pub fn device_text(device: Option<&ReportingDevice>) -> String {
    match device {
        Some(ReportingDevice {
            id,
            label: Some(label),
        }) => format!("{} ({})", label.as_str(), id.as_str()),
        Some(ReportingDevice { id, label: None }) => format!("{} (no longer paired)", id.as_str()),
        None => "unpaired local client".to_owned(),
    }
}

/// The tally's nonzero counts after its events and foreground time.
#[must_use]
pub fn tally_text(tally: &ClientEventTally) -> String {
    let mut text = format!(
        "events={} visible={}",
        tally.events,
        duration_text(tally.visible)
    );
    for (key, count) in [
        ("starts", tally.page_starts),
        ("opened", tally.sessions_opened),
        ("open_failed_bootstrap", tally.open_failures_at_bootstrap),
        ("open_failed_handshake", tally.open_failures_at_handshake),
        ("open_timed_out", tally.open_timeouts),
        ("open_abandoned", tally.opens_abandoned),
        ("lost_visible", tally.sessions_lost_visible),
        ("lost_hidden", tally.sessions_lost_hidden),
        ("unresponsive_visible", tally.sessions_unresponsive_visible),
        ("unresponsive_hidden", tally.sessions_unresponsive_hidden),
        ("terminal_open_failed", tally.terminal_open_failures),
        ("terminal_failed", tally.terminals_failed),
        ("moves", tally.gateway_moves),
        ("sw_fallbacks", tally.service_worker_fallbacks),
        ("panics", tally.panics),
        ("errors", tally.errors),
        ("warnings", tally.warnings),
    ] {
        if count > 0 {
            let _ = write!(text, " {key}={count}");
        }
    }
    text
}

/// One event: when it happened by the device's clock, its kind, whether the page was hidden, the
/// box it concerns, and the kind's own fields.
#[must_use]
pub fn event_text(stored: &StoredClientEvent) -> String {
    let event = &stored.event;
    let mut text = format!("{} {}", event.occurred_at, event.kind.name());
    if event.page == PageVisibility::Hidden {
        text.push_str(" hidden");
    }
    if let Some(gateway) = &event.gateway {
        let _ = write!(text, " gateway={gateway}");
    }
    write_kind_fields(&mut text, &event.kind);
    text
}

/// Appends the fields of `kind`.
fn write_kind_fields(text: &mut String, kind: &ClientEventKind) {
    match kind {
        ClientEventKind::PageStarted(start) => {
            let _ = write!(
                text,
                " navigation={} previous={}",
                start.navigation.as_str(),
                start.previous_page_end.as_str()
            );
            if let Some(reason) = start.restart_reason {
                let _ = write!(text, " restart={}", reason.as_str());
            }
        }
        ClientEventKind::PageHidden => {}
        ClientEventKind::PageShown { hidden_for } => {
            let _ = write!(text, " hidden_for={}", duration_text(*hidden_for));
        }
        ClientEventKind::SessionOpened { .. }
        | ClientEventKind::SessionOpenFailed { .. }
        | ClientEventKind::SessionOpenInterrupted { .. }
        | ClientEventKind::SessionClosed { .. }
        | ClientEventKind::SessionUnresponsive { .. } => write_session_fields(text, kind),
        ClientEventKind::TerminalOpenFailed { stage, after } => {
            let _ = write!(
                text,
                " stage={} after={}",
                stage.as_str(),
                duration_text(*after)
            );
        }
        ClientEventKind::TerminalFailed { cause } => {
            let _ = write!(text, " cause={}", cause.as_str());
        }
        ClientEventKind::GatewayMoved { from, cause } => {
            if let Some(from) = from {
                let _ = write!(text, " from={from}");
            }
            let _ = write!(text, " cause={}", cause.as_str());
        }
        ClientEventKind::BoxGoingDown { down } => {
            let _ = write!(text, " down={}", power_down_name(*down));
        }
        ClientEventKind::ServiceWorkerFallback { cause } => {
            let _ = write!(text, " cause={}", cause.as_str());
        }
        ClientEventKind::Panic { message } => {
            let _ = write!(text, " message={:?}", message.as_str());
        }
        ClientEventKind::Logged {
            severity,
            message,
            repeats,
        } => {
            let _ = write!(text, " severity={}", severity.as_str());
            if *repeats > 0 {
                let _ = write!(text, " repeats={repeats}");
            }
            let _ = write!(text, " message={:?}", message.as_str());
        }
    }
}

/// Appends the fields of a stream session's `kind`.
fn write_session_fields(text: &mut String, kind: &ClientEventKind) {
    match kind {
        ClientEventKind::SessionOpened {
            bootstrap,
            handshake,
        } => {
            let _ = write!(
                text,
                " bootstrap={} handshake={}",
                duration_text(*bootstrap),
                duration_text(*handshake)
            );
        }
        ClientEventKind::SessionOpenFailed {
            stage,
            timed_out,
            after,
            message,
        } => {
            let _ = write!(text, " stage={}", stage.as_str());
            if *timed_out {
                text.push_str(" timed_out");
            }
            let _ = write!(
                text,
                " after={} message={:?}",
                duration_text(*after),
                message.as_str()
            );
        }
        ClientEventKind::SessionOpenInterrupted {
            stage,
            after,
            interruption,
        } => {
            let _ = write!(
                text,
                " stage={} after={} by={}",
                stage.as_str(),
                duration_text(*after),
                interruption.as_str()
            );
        }
        ClientEventKind::SessionClosed { lifetime, close } => {
            let _ = write!(text, " lifetime={}", duration_text(*lifetime));
            match close {
                SessionClose::Clean { code, reason } => {
                    let _ = write!(text, " clean code={code} reason={:?}", reason.as_str());
                }
                SessionClose::Lost { message } => {
                    let _ = write!(text, " lost message={:?}", message.as_str());
                }
            }
        }
        ClientEventKind::SessionUnresponsive { lifetime, cause } => {
            let _ = write!(text, " lifetime={}", duration_text(*lifetime));
            if let Some(cause) = cause {
                let _ = write!(text, " cause={}", cause.as_str());
            }
        }
        _ => {}
    }
}

/// A duration in its two largest units, such as `340ms`, `2.5s`, `4m10s`, or `3h20m`.
#[must_use]
pub fn duration_text(duration: Duration) -> String {
    let millis = duration.as_millis();
    let seconds = duration.as_secs();
    match seconds {
        0 => format!("{millis}ms"),
        1..60 => format!("{seconds}.{}s", millis % 1_000 / 100),
        60..3_600 => format!("{}m{}s", seconds / 60, seconds % 60),
        _ => format!("{}h{}m", seconds / 3_600, seconds / 60 % 60),
    }
}

const fn power_down_name(down: RemoteHostPowerDown) -> &'static str {
    match down {
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle) => "sleep_idle",
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::LidClosed) => "sleep_lid_closed",
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Requested) => "sleep_requested",
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Unknown) => "sleep",
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::PowerOff) => "power_off",
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Reboot) => "reboot",
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Unknown) => "shutdown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        MachineName,
        connections::{
            ConnectionLabel, PairedDeviceId,
            client_event::{
                ClientEvent, ClientEventKey, ClientEventText, ClientEventTime, SessionOpenStage,
                SessionUnresponsiveCause, StoredClientEventId, TerminalOpenStage,
            },
        },
    };

    fn stored(page: PageVisibility, kind: ClientEventKind) -> StoredClientEvent {
        StoredClientEvent {
            id: StoredClientEventId::new(1),
            device: None,
            received_at: ClientEventTime::from_unix_millis(1_764_420_000_000),
            event: ClientEvent {
                key: ClientEventKey::new(7),
                occurred_at: ClientEventTime::from_unix_millis(1_764_420_000_250),
                page,
                gateway: Some(MachineName::try_new("tower".to_owned()).unwrap()),
                kind,
            },
        }
    }

    #[test]
    fn events_read_as_one_line_of_tokens_with_free_text_quoted() {
        assert_eq!(
            event_text(&stored(
                PageVisibility::Hidden,
                ClientEventKind::SessionClosed {
                    lifetime: Duration::from_secs(125),
                    close: SessionClose::Lost {
                        message: ClientEventText::cut("Connection \"lost\"."),
                    },
                },
            )),
            "2025-11-29T12:40:00.250Z session_closed hidden gateway=tower lifetime=2m5s lost \
             message=\"Connection \\\"lost\\\".\""
        );
        assert_eq!(
            event_text(&stored(
                PageVisibility::Visible,
                ClientEventKind::SessionOpenFailed {
                    stage: SessionOpenStage::Handshake,
                    timed_out: true,
                    after: Duration::from_millis(5_000),
                    message: ClientEventText::cut("timed out"),
                },
            )),
            "2025-11-29T12:40:00.250Z session_open_failed gateway=tower stage=handshake \
             timed_out after=5.0s message=\"timed out\""
        );
        assert_eq!(
            event_text(&stored(
                PageVisibility::Visible,
                ClientEventKind::SessionUnresponsive {
                    lifetime: Duration::from_secs(90),
                    cause: Some(SessionUnresponsiveCause::StreamsUnanswered),
                },
            )),
            "2025-11-29T12:40:00.250Z session_unresponsive gateway=tower lifetime=1m30s \
             cause=streams_unanswered"
        );
        assert_eq!(
            event_text(&stored(
                PageVisibility::Visible,
                ClientEventKind::TerminalOpenFailed {
                    stage: TerminalOpenStage::Hello,
                    after: Duration::from_millis(2_000),
                },
            )),
            "2025-11-29T12:40:00.250Z terminal_open_failed gateway=tower stage=hello after=2.0s"
        );
    }

    #[test]
    fn tallies_name_their_nonzero_counts() {
        let tally = ClientEventTally {
            events: 4,
            sessions_opened: 2,
            sessions_lost_visible: 1,
            sessions_unresponsive_visible: 2,
            sessions_unresponsive_hidden: 3,
            visible: Duration::from_secs(4_000),
            ..ClientEventTally::default()
        };
        assert_eq!(
            tally_text(&tally),
            "events=4 visible=1h6m opened=2 lost_visible=1 unresponsive_visible=2 \
             unresponsive_hidden=3"
        );
    }

    #[test]
    fn devices_read_by_label_and_id() {
        let id = PairedDeviceId::parse("0123456789abcdef0123456789abcdef".to_owned()).unwrap();
        let label = ConnectionLabel::parse("Phone".to_owned()).unwrap();
        assert_eq!(
            device_text(Some(&ReportingDevice {
                id: id.clone(),
                label: Some(label),
            })),
            "Phone (0123456789abcdef0123456789abcdef)"
        );
        assert_eq!(
            device_text(Some(&ReportingDevice { id, label: None })),
            "0123456789abcdef0123456789abcdef (no longer paired)"
        );
        assert_eq!(device_text(None), "unpaired local client");
    }

    #[test]
    fn listings_group_events_by_device_and_can_keep_only_the_latest() {
        let phone = ReportingDevice {
            id: PairedDeviceId::parse("0123456789abcdef0123456789abcdef".to_owned()).unwrap(),
            label: Some(ConnectionLabel::parse("Phone".to_owned()).unwrap()),
        };
        let at = |id: i64, seconds: i64, device: Option<&ReportingDevice>| StoredClientEvent {
            id: StoredClientEventId::new(id),
            device: device.cloned(),
            event: ClientEvent {
                occurred_at: ClientEventTime::from_unix_millis(1_764_420_000_000 + seconds * 1_000),
                gateway: None,
                ..stored(PageVisibility::Visible, ClientEventKind::PageHidden).event
            },
            ..stored(PageVisibility::Visible, ClientEventKind::PageHidden)
        };
        let events = [
            at(3, 30, Some(&phone)),
            at(2, 20, None),
            at(1, 10, Some(&phone)),
        ];

        assert_eq!(
            listing_text(&events, Some(1)),
            "device: Phone (0123456789abcdef0123456789abcdef)\n\
             tally: events=2 visible=0ms\n\
             earlier: 1 events\n\
             2025-11-29T12:40:30.000Z page_hidden\n\
             \n\
             device: unpaired local client\n\
             tally: events=1 visible=0ms\n\
             2025-11-29T12:40:20.000Z page_hidden\n"
        );
    }

    #[test]
    fn durations_keep_their_two_largest_units() {
        assert_eq!(duration_text(Duration::from_millis(340)), "340ms");
        assert_eq!(duration_text(Duration::from_millis(2_560)), "2.5s");
        assert_eq!(duration_text(Duration::from_secs(250)), "4m10s");
        assert_eq!(duration_text(Duration::from_mins(200)), "3h20m");
    }
}
