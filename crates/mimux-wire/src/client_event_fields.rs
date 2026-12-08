//! The JSON object of a client event's kind-specific fields, beside the kind's name: the server's
//! store keeps it, and `mimux monitor clients --json` prints it.

use std::time::Duration;

use mimux_models::{
    MachineName, RemoteHostPowerDown, RemoteHostShutdownKind, RemoteHostSleepReason,
    connections::{
        client_event::{
            ClientEventKind, ClientEventText, GatewayMoveCause, LoggedSeverity,
            ServiceWorkerFallbackCause, SessionClose, SessionOpenInterruption, SessionOpenStage,
            SessionUnresponsiveCause, TerminalFailureCause, TerminalOpenStage,
        },
        client_start::{ClientStart, PageNavigation, PageRestartReason, PreviousPageEnd},
    },
};
use serde_json::{Map, Value, json};

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// The JSON object of `kind`'s fields.
#[must_use]
pub fn encode_client_event_fields(kind: &ClientEventKind) -> Value {
    match kind {
        ClientEventKind::PageStarted(start) => json!({
            "navigation": start.navigation.as_str(),
            "previous_page_end": start.previous_page_end.as_str(),
            "restart_reason": start.restart_reason.map(PageRestartReason::as_str),
        }),
        ClientEventKind::PageHidden => json!({}),
        ClientEventKind::PageShown { hidden_for } => {
            json!({ "hidden_for_ms": millis(*hidden_for) })
        }
        ClientEventKind::SessionOpened {
            bootstrap,
            handshake,
        } => json!({
            "bootstrap_ms": millis(*bootstrap),
            "handshake_ms": millis(*handshake),
        }),
        ClientEventKind::SessionOpenFailed {
            stage,
            timed_out,
            after,
            message,
        } => json!({
            "stage": stage.as_str(),
            "timed_out": timed_out,
            "after_ms": millis(*after),
            "message": message.as_str(),
        }),
        ClientEventKind::SessionOpenInterrupted {
            stage,
            after,
            interruption,
        } => json!({
            "stage": stage.as_str(),
            "after_ms": millis(*after),
            "interruption": interruption.as_str(),
        }),
        ClientEventKind::SessionClosed { lifetime, close } => match close {
            SessionClose::Clean { code, reason } => json!({
                "lifetime_ms": millis(*lifetime),
                "close": "clean",
                "code": code,
                "reason": reason.as_str(),
            }),
            SessionClose::Lost { message } => json!({
                "lifetime_ms": millis(*lifetime),
                "close": "lost",
                "message": message.as_str(),
            }),
        },
        ClientEventKind::SessionUnresponsive { lifetime, cause } => json!({
            "lifetime_ms": millis(*lifetime),
            "cause": cause.map(SessionUnresponsiveCause::as_str),
        }),
        ClientEventKind::TerminalOpenFailed { stage, after } => json!({
            "stage": stage.as_str(),
            "after_ms": millis(*after),
        }),
        ClientEventKind::TerminalFailed { cause } => json!({ "cause": cause.as_str() }),
        ClientEventKind::GatewayMoved { from, cause } => json!({
            "from": from.as_ref().map(ToString::to_string),
            "cause": cause.as_str(),
        }),
        ClientEventKind::BoxGoingDown { down } => {
            let (down, reason) = power_down_names(*down);
            json!({ "down": down, "reason": reason })
        }
        ClientEventKind::ServiceWorkerFallback { cause } => json!({ "cause": cause.as_str() }),
        ClientEventKind::Panic { message } => json!({ "message": message.as_str() }),
        ClientEventKind::Logged {
            severity,
            message,
            repeats,
        } => json!({
            "severity": severity.as_str(),
            "message": message.as_str(),
            "repeats": repeats,
        }),
    }
}

/// The kind that `kind`, a kind's name, and its `fields` describe, or `None` for a kind this
/// build does not know or fields it cannot read.
#[must_use]
pub fn decode_client_event_fields(kind: &str, fields: &Value) -> Option<ClientEventKind> {
    let Value::Object(fields) = fields else {
        return None;
    };
    let fields = Fields(fields);
    Some(match kind {
        "page_started" => ClientEventKind::PageStarted(ClientStart {
            navigation: PageNavigation::from_name(fields.text("navigation")?)?,
            previous_page_end: PreviousPageEnd::from_name(fields.text("previous_page_end")?)?,
            restart_reason: match fields.0.get("restart_reason")? {
                Value::Null => None,
                reason => Some(PageRestartReason::from_name(reason.as_str()?)?),
            },
        }),
        "page_hidden" => ClientEventKind::PageHidden,
        "page_shown" => ClientEventKind::PageShown {
            hidden_for: fields.duration("hidden_for_ms")?,
        },
        "session_opened" => ClientEventKind::SessionOpened {
            bootstrap: fields.duration("bootstrap_ms")?,
            handshake: fields.duration("handshake_ms")?,
        },
        "session_open_failed" => ClientEventKind::SessionOpenFailed {
            stage: SessionOpenStage::from_name(fields.text("stage")?)?,
            timed_out: fields.0.get("timed_out")?.as_bool()?,
            after: fields.duration("after_ms")?,
            message: fields.event_text("message")?,
        },
        "session_open_interrupted" => ClientEventKind::SessionOpenInterrupted {
            stage: SessionOpenStage::from_name(fields.text("stage")?)?,
            after: fields.duration("after_ms")?,
            interruption: SessionOpenInterruption::from_name(fields.text("interruption")?)?,
        },
        "session_closed" => ClientEventKind::SessionClosed {
            lifetime: fields.duration("lifetime_ms")?,
            close: match fields.text("close")? {
                "clean" => SessionClose::Clean {
                    code: u32::try_from(fields.0.get("code")?.as_u64()?).ok()?,
                    reason: fields.event_text("reason")?,
                },
                "lost" => SessionClose::Lost {
                    message: fields.event_text("message")?,
                },
                _ => return None,
            },
        },
        "session_unresponsive" => ClientEventKind::SessionUnresponsive {
            lifetime: fields.duration("lifetime_ms")?,
            // Rows of pages that predate causes hold none.
            cause: match fields.0.get("cause") {
                None | Some(Value::Null) => None,
                Some(cause) => Some(SessionUnresponsiveCause::from_name(cause.as_str()?)?),
            },
        },
        "terminal_open_failed" => ClientEventKind::TerminalOpenFailed {
            stage: TerminalOpenStage::from_name(fields.text("stage")?)?,
            after: fields.duration("after_ms")?,
        },
        "terminal_failed" => ClientEventKind::TerminalFailed {
            cause: TerminalFailureCause::from_name(fields.text("cause")?)?,
        },
        "gateway_moved" => ClientEventKind::GatewayMoved {
            from: match fields.0.get("from")? {
                Value::Null => None,
                from => Some(MachineName::try_new(from.as_str()?.to_owned()).ok()?),
            },
            cause: GatewayMoveCause::from_name(fields.text("cause")?)?,
        },
        "box_going_down" => ClientEventKind::BoxGoingDown {
            down: power_down_from_names(fields.text("down")?, fields.text("reason")?)?,
        },
        "service_worker_fallback" => ClientEventKind::ServiceWorkerFallback {
            cause: ServiceWorkerFallbackCause::from_name(fields.text("cause")?)?,
        },
        "panic" => ClientEventKind::Panic {
            message: fields.event_text("message")?,
        },
        "logged" => ClientEventKind::Logged {
            severity: LoggedSeverity::from_name(fields.text("severity")?)?,
            message: fields.event_text("message")?,
            repeats: u32::try_from(fields.0.get("repeats")?.as_u64()?).ok()?,
        },
        _ => return None,
    })
}

const POWER_DOWNS: [(RemoteHostPowerDown, &str, &str); 7] = [
    (
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle),
        "sleep",
        "idle",
    ),
    (
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::LidClosed),
        "sleep",
        "lid_closed",
    ),
    (
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Requested),
        "sleep",
        "requested",
    ),
    (
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Unknown),
        "sleep",
        "unknown",
    ),
    (
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::PowerOff),
        "shutdown",
        "power_off",
    ),
    (
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Reboot),
        "shutdown",
        "reboot",
    ),
    (
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Unknown),
        "shutdown",
        "unknown",
    ),
];

fn power_down_names(down: RemoteHostPowerDown) -> (&'static str, &'static str) {
    POWER_DOWNS
        .iter()
        .find(|(known, _, _)| *known == down)
        .map_or(("sleep", "unknown"), |(_, down, reason)| (*down, *reason))
}

fn power_down_from_names(down: &str, reason: &str) -> Option<RemoteHostPowerDown> {
    POWER_DOWNS
        .iter()
        .find(|(_, known_down, known_reason)| *known_down == down && *known_reason == reason)
        .map(|(known, _, _)| *known)
}

struct Fields<'a>(&'a Map<String, Value>);

impl Fields<'_> {
    fn text(&self, name: &str) -> Option<&str> {
        self.0.get(name)?.as_str()
    }

    fn event_text(&self, name: &str) -> Option<ClientEventText> {
        ClientEventText::try_new(self.text(name)?.to_owned()).ok()
    }

    fn duration(&self, name: &str) -> Option<Duration> {
        self.0.get(name)?.as_u64().map(Duration::from_millis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_reads_back_from_its_row() {
        let text = ClientEventText::cut("words \"quoted\"");
        for kind in [
            ClientEventKind::PageStarted(ClientStart {
                navigation: PageNavigation::BackForward,
                previous_page_end: PreviousPageEnd::Vanished,
                restart_reason: Some(PageRestartReason::ServerContractChanged),
            }),
            ClientEventKind::PageStarted(ClientStart {
                navigation: PageNavigation::Navigate,
                previous_page_end: PreviousPageEnd::None,
                restart_reason: None,
            }),
            ClientEventKind::PageHidden,
            ClientEventKind::PageShown {
                hidden_for: Duration::from_millis(1_500),
            },
            ClientEventKind::SessionOpened {
                bootstrap: Duration::from_millis(30),
                handshake: Duration::from_millis(40),
            },
            ClientEventKind::SessionOpenFailed {
                stage: SessionOpenStage::Bootstrap,
                timed_out: false,
                after: Duration::from_millis(900),
                message: text.clone(),
            },
            ClientEventKind::SessionClosed {
                lifetime: Duration::from_secs(9),
                close: SessionClose::Clean {
                    code: 263,
                    reason: text.clone(),
                },
            },
            ClientEventKind::SessionClosed {
                lifetime: Duration::from_secs(9),
                close: SessionClose::Lost {
                    message: text.clone(),
                },
            },
            ClientEventKind::SessionOpenInterrupted {
                stage: SessionOpenStage::Handshake,
                after: Duration::from_millis(1_200),
                interruption: SessionOpenInterruption::Abandoned,
            },
            ClientEventKind::SessionUnresponsive {
                lifetime: Duration::from_secs(3),
                cause: None,
            },
            ClientEventKind::SessionUnresponsive {
                lifetime: Duration::from_secs(3),
                cause: Some(SessionUnresponsiveCause::Heartbeat),
            },
            ClientEventKind::TerminalOpenFailed {
                stage: TerminalOpenStage::Session,
                after: Duration::from_millis(4),
            },
            ClientEventKind::TerminalFailed {
                cause: TerminalFailureCause::ConnectionLost,
            },
            ClientEventKind::GatewayMoved {
                from: None,
                cause: GatewayMoveCause::Chosen,
            },
            ClientEventKind::GatewayMoved {
                from: Some(MachineName::try_new("tower".to_owned()).unwrap()),
                cause: GatewayMoveCause::Unreachable,
            },
            ClientEventKind::BoxGoingDown {
                down: RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle),
            },
            ClientEventKind::BoxGoingDown {
                down: RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::PowerOff),
            },
            ClientEventKind::ServiceWorkerFallback {
                cause: ServiceWorkerFallbackCause::Refused,
            },
            ClientEventKind::Panic {
                message: text.clone(),
            },
            ClientEventKind::Logged {
                severity: LoggedSeverity::Error,
                message: text,
                repeats: 4,
            },
        ] {
            assert_eq!(
                decode_client_event_fields(kind.name(), &encode_client_event_fields(&kind)),
                Some(kind.clone()),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn unknown_kinds_and_unreadable_fields_read_as_nothing() {
        assert_eq!(
            decode_client_event_fields("stream_stalled", &json!({})),
            None
        );
        assert_eq!(decode_client_event_fields("page_shown", &json!({})), None);
        assert_eq!(decode_client_event_fields("page_shown", &json!([])), None);
        assert_eq!(
            decode_client_event_fields("page_shown", &json!({ "hidden_for_ms": "soon" })),
            None
        );
        assert_eq!(
            decode_client_event_fields("panic", &json!({ "message": "x".repeat(257) })),
            None
        );
        assert_eq!(
            decode_client_event_fields(
                "session_unresponsive",
                &json!({ "lifetime_ms": 1, "cause": "bored" })
            ),
            None
        );
    }

    #[test]
    fn rows_of_pages_that_predate_unresponsive_causes_read_without_one() {
        assert_eq!(
            decode_client_event_fields("session_unresponsive", &json!({ "lifetime_ms": 1_500 })),
            Some(ClientEventKind::SessionUnresponsive {
                lifetime: Duration::from_millis(1_500),
                cause: None,
            })
        );
    }
}
