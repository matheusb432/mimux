//! Client event reports, their bounds, and listings of the events a server keeps.

use std::time::Duration;

use mimux_models::{
    MachineName, RemoteHostPowerDown,
    connections::{
        ConnectionLabel, PairedDeviceId,
        client_event::{
            CLIENT_EVENTS_PER_REPORT_MAX, ClientEvent, ClientEventCursor, ClientEventKey,
            ClientEventKind, ClientEventReport, ClientEventText, ClientEventTime, GatewayMoveCause,
            LoggedSeverity, PageVisibility, ReportingDevice, ServiceWorkerFallbackCause,
            SessionClose, SessionOpenInterruption, SessionOpenStage, SessionUnresponsiveCause,
            StoredClientEvent, StoredClientEventId, TerminalFailureCause, TerminalOpenStage,
        },
        client_start::ClientStart,
    },
};
use prost::Message as _;

use super::DecodeModelError;
use crate::pb;

/// Bounds a report's encoded size well below the server's request limit, which the server checks
/// against this.
pub const CLIENT_EVENTS_REPORT_BYTES_MAX: usize = 48 * 1024;

const PAGE_TOKEN_SEPARATOR: char = '.';

/// How many of `events`, from the first, one report carries within its count and size bounds.
#[must_use]
pub fn client_events_report_len(events: &[pb::ClientEvent]) -> usize {
    let mut bytes = 0_usize;
    let mut count = 0;
    for event in events.iter().take(CLIENT_EVENTS_PER_REPORT_MAX) {
        let length = event.encoded_len();
        let field_bytes = 1 + prost::encoding::encoded_len_varint(length as u64) + length;
        if bytes + field_bytes > CLIENT_EVENTS_REPORT_BYTES_MAX {
            break;
        }
        bytes += field_bytes;
        count += 1;
    }
    count
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

impl From<&ClientEvent> for pb::ClientEvent {
    fn from(event: &ClientEvent) -> Self {
        Self {
            key: event.key.get(),
            occurred_at_unix_ms: event.occurred_at.unix_millis(),
            page_visible: event.page == PageVisibility::Visible,
            gateway: event.gateway.as_ref().map(ToString::to_string),
            kind: Some(encode_kind(&event.kind)),
        }
    }
}

fn encode_kind(kind: &ClientEventKind) -> pb::client_event::Kind {
    use pb::client_event::Kind;
    match kind {
        ClientEventKind::PageStarted(start) => Kind::PageStarted((*start).into()),
        ClientEventKind::PageHidden => Kind::PageHidden(pb::ClientPageHidden {}),
        ClientEventKind::PageShown { hidden_for } => Kind::PageShown(pb::ClientPageShown {
            hidden_for_ms: millis(*hidden_for),
        }),
        ClientEventKind::SessionOpened {
            bootstrap,
            handshake,
        } => Kind::SessionOpened(pb::ClientSessionOpened {
            bootstrap_ms: millis(*bootstrap),
            handshake_ms: millis(*handshake),
        }),
        ClientEventKind::SessionOpenFailed {
            stage,
            timed_out,
            after,
            message,
        } => Kind::SessionOpenFailed(pb::ClientSessionOpenFailed {
            stage: encode_open_stage(*stage).into(),
            timed_out: *timed_out,
            after_ms: millis(*after),
            message: message.as_str().to_owned(),
        }),
        ClientEventKind::SessionOpenInterrupted {
            stage,
            after,
            interruption,
        } => Kind::SessionOpenInterrupted(pb::ClientSessionOpenInterrupted {
            stage: encode_open_stage(*stage).into(),
            after_ms: millis(*after),
            interruption: encode_open_interruption(*interruption).into(),
        }),
        ClientEventKind::SessionClosed { lifetime, close } => {
            Kind::SessionClosed(encode_session_closed(*lifetime, close))
        }
        ClientEventKind::SessionUnresponsive { lifetime, cause } => {
            Kind::SessionUnresponsive(pb::ClientSessionUnresponsive {
                lifetime_ms: millis(*lifetime),
                cause: cause
                    .map_or(
                        pb::ClientSessionUnresponsiveCause::Unspecified,
                        encode_unresponsive_cause,
                    )
                    .into(),
            })
        }
        ClientEventKind::TerminalOpenFailed { stage, after } => {
            Kind::TerminalOpenFailed(pb::ClientTerminalOpenFailed {
                stage: encode_terminal_open_stage(*stage).into(),
                after_ms: millis(*after),
            })
        }
        ClientEventKind::TerminalFailed { cause } => {
            Kind::TerminalFailed(pb::ClientTerminalFailed {
                cause: encode_terminal_failure_cause(*cause).into(),
            })
        }
        ClientEventKind::GatewayMoved { from, cause } => {
            Kind::GatewayMoved(pb::ClientGatewayMoved {
                from: from.as_ref().map(ToString::to_string),
                cause: match cause {
                    GatewayMoveCause::Unreachable => pb::ClientGatewayMoveCause::Unreachable,
                    GatewayMoveCause::Chosen => pb::ClientGatewayMoveCause::Chosen,
                }
                .into(),
            })
        }
        ClientEventKind::BoxGoingDown { down } => Kind::BoxGoingDown(encode_box_going_down(*down)),
        ClientEventKind::ServiceWorkerFallback { cause } => {
            Kind::ServiceWorkerFallback(pb::ClientServiceWorkerFallback {
                cause: encode_fallback_cause(*cause).into(),
            })
        }
        ClientEventKind::Panic { message } => Kind::Panic(pb::ClientPanic {
            message: message.as_str().to_owned(),
        }),
        ClientEventKind::Logged {
            severity,
            message,
            repeats,
        } => Kind::Logged(pb::ClientLogged {
            severity: match severity {
                LoggedSeverity::Error => pb::ClientLoggedSeverity::Error,
                LoggedSeverity::Warning => pb::ClientLoggedSeverity::Warning,
            }
            .into(),
            message: message.as_str().to_owned(),
            repeats: *repeats,
        }),
    }
}

const fn encode_open_stage(stage: SessionOpenStage) -> pb::ClientSessionOpenStage {
    match stage {
        SessionOpenStage::Bootstrap => pb::ClientSessionOpenStage::Bootstrap,
        SessionOpenStage::Handshake => pb::ClientSessionOpenStage::Handshake,
    }
}

const fn encode_open_interruption(
    interruption: SessionOpenInterruption,
) -> pb::ClientSessionOpenInterruption {
    match interruption {
        SessionOpenInterruption::Abandoned => pb::ClientSessionOpenInterruption::Abandoned,
        SessionOpenInterruption::PageHidden => pb::ClientSessionOpenInterruption::PageHidden,
    }
}

const fn encode_unresponsive_cause(
    cause: SessionUnresponsiveCause,
) -> pb::ClientSessionUnresponsiveCause {
    match cause {
        SessionUnresponsiveCause::Heartbeat => pb::ClientSessionUnresponsiveCause::Heartbeat,
        SessionUnresponsiveCause::ReturnProbe => pb::ClientSessionUnresponsiveCause::ReturnProbe,
        SessionUnresponsiveCause::NoResponse => pb::ClientSessionUnresponsiveCause::NoResponse,
        SessionUnresponsiveCause::StreamsUnanswered => {
            pb::ClientSessionUnresponsiveCause::StreamsUnanswered
        }
    }
}

const fn encode_terminal_open_stage(stage: TerminalOpenStage) -> pb::ClientTerminalOpenStage {
    match stage {
        TerminalOpenStage::Session => pb::ClientTerminalOpenStage::Session,
        TerminalOpenStage::Stream => pb::ClientTerminalOpenStage::Stream,
        TerminalOpenStage::Hello => pb::ClientTerminalOpenStage::Hello,
    }
}

const fn encode_terminal_failure_cause(
    cause: TerminalFailureCause,
) -> pb::ClientTerminalFailureCause {
    match cause {
        TerminalFailureCause::RetriesSpent => pb::ClientTerminalFailureCause::RetriesSpent,
        TerminalFailureCause::ConnectionLost => pb::ClientTerminalFailureCause::ConnectionLost,
        TerminalFailureCause::Rejected => pb::ClientTerminalFailureCause::Rejected,
    }
}

fn encode_session_closed(lifetime: Duration, close: &SessionClose) -> pb::ClientSessionClosed {
    use pb::client_session_closed::Close;
    pb::ClientSessionClosed {
        lifetime_ms: millis(lifetime),
        close: Some(match close {
            SessionClose::Clean { code, reason } => Close::Clean(pb::ClientSessionCleanClose {
                code: *code,
                reason: reason.as_str().to_owned(),
            }),
            SessionClose::Lost { message } => Close::Lost(message.as_str().to_owned()),
        }),
    }
}

fn encode_box_going_down(down: RemoteHostPowerDown) -> pb::ClientBoxGoingDown {
    use pb::client_box_going_down::Down;
    pb::ClientBoxGoingDown {
        down: Some(match down {
            RemoteHostPowerDown::Sleep(reason) => {
                Down::Sleep(pb::RemoteHostSleepReason::from(reason).into())
            }
            RemoteHostPowerDown::Shutdown(kind) => {
                Down::Shutdown(pb::RemoteHostShutdownKind::from(kind).into())
            }
        }),
    }
}

const fn encode_fallback_cause(
    cause: ServiceWorkerFallbackCause,
) -> pb::ClientServiceWorkerFallbackCause {
    match cause {
        ServiceWorkerFallbackCause::TimedOut => pb::ClientServiceWorkerFallbackCause::TimedOut,
        ServiceWorkerFallbackCause::Unreachable => {
            pb::ClientServiceWorkerFallbackCause::Unreachable
        }
        ServiceWorkerFallbackCause::Refused => pb::ClientServiceWorkerFallbackCause::Refused,
    }
}

fn text(value: String, field: &'static str) -> Result<ClientEventText, DecodeModelError> {
    ClientEventText::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

fn machine(value: String, field: &'static str) -> Result<MachineName, DecodeModelError> {
    MachineName::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

/// A known enum value.
fn known<T: TryFrom<i32>>(value: i32, field: &'static str) -> Result<T, DecodeModelError> {
    T::try_from(value).map_err(|_| DecodeModelError::UnknownEnum(field))
}

impl TryFrom<pb::ClientEvent> for ClientEvent {
    type Error = DecodeModelError;

    fn try_from(event: pb::ClientEvent) -> Result<Self, Self::Error> {
        Ok(Self {
            key: ClientEventKey::new(event.key),
            occurred_at: ClientEventTime::from_unix_millis(event.occurred_at_unix_ms),
            page: if event.page_visible {
                PageVisibility::Visible
            } else {
                PageVisibility::Hidden
            },
            gateway: event
                .gateway
                .map(|gateway| machine(gateway, "gateway"))
                .transpose()?,
            kind: decode_kind(event.kind.ok_or(DecodeModelError::MissingField("kind"))?)?,
        })
    }
}

fn decode_kind(kind: pb::client_event::Kind) -> Result<ClientEventKind, DecodeModelError> {
    use pb::client_event::Kind;
    Ok(match kind {
        Kind::PageStarted(started) => ClientEventKind::PageStarted(ClientStart::try_from(started)?),
        Kind::PageHidden(pb::ClientPageHidden {}) => ClientEventKind::PageHidden,
        Kind::PageShown(shown) => ClientEventKind::PageShown {
            hidden_for: Duration::from_millis(shown.hidden_for_ms),
        },
        Kind::SessionOpened(opened) => ClientEventKind::SessionOpened {
            bootstrap: Duration::from_millis(opened.bootstrap_ms),
            handshake: Duration::from_millis(opened.handshake_ms),
        },
        Kind::SessionOpenFailed(failed) => decode_open_failed(failed)?,
        Kind::SessionOpenInterrupted(interrupted) => decode_open_interrupted(&interrupted)?,
        Kind::SessionClosed(closed) => decode_session_closed(closed)?,
        Kind::SessionUnresponsive(unresponsive) => ClientEventKind::SessionUnresponsive {
            lifetime: Duration::from_millis(unresponsive.lifetime_ms),
            cause: decode_unresponsive_cause(unresponsive.cause)?,
        },
        Kind::TerminalOpenFailed(failed) => ClientEventKind::TerminalOpenFailed {
            stage: match known(failed.stage, "stage")? {
                pb::ClientTerminalOpenStage::Session => TerminalOpenStage::Session,
                pb::ClientTerminalOpenStage::Stream => TerminalOpenStage::Stream,
                pb::ClientTerminalOpenStage::Hello => TerminalOpenStage::Hello,
                pb::ClientTerminalOpenStage::Unspecified => {
                    return Err(DecodeModelError::InvalidField("stage"));
                }
            },
            after: Duration::from_millis(failed.after_ms),
        },
        Kind::TerminalFailed(failed) => ClientEventKind::TerminalFailed {
            cause: match known(failed.cause, "cause")? {
                pb::ClientTerminalFailureCause::RetriesSpent => TerminalFailureCause::RetriesSpent,
                pb::ClientTerminalFailureCause::ConnectionLost => {
                    TerminalFailureCause::ConnectionLost
                }
                pb::ClientTerminalFailureCause::Rejected => TerminalFailureCause::Rejected,
                pb::ClientTerminalFailureCause::Unspecified => {
                    return Err(DecodeModelError::InvalidField("cause"));
                }
            },
        },
        Kind::GatewayMoved(moved) => ClientEventKind::GatewayMoved {
            from: moved.from.map(|from| machine(from, "from")).transpose()?,
            cause: match known(moved.cause, "cause")? {
                pb::ClientGatewayMoveCause::Unreachable => GatewayMoveCause::Unreachable,
                pb::ClientGatewayMoveCause::Chosen => GatewayMoveCause::Chosen,
                pb::ClientGatewayMoveCause::Unspecified => {
                    return Err(DecodeModelError::InvalidField("cause"));
                }
            },
        },
        Kind::BoxGoingDown(going_down) => decode_box_going_down(going_down)?,
        Kind::ServiceWorkerFallback(fallback) => ClientEventKind::ServiceWorkerFallback {
            cause: decode_fallback_cause(fallback.cause)?,
        },
        Kind::Panic(panic) => ClientEventKind::Panic {
            message: text(panic.message, "message")?,
        },
        Kind::Logged(logged) => ClientEventKind::Logged {
            severity: match known(logged.severity, "severity")? {
                pb::ClientLoggedSeverity::Error => LoggedSeverity::Error,
                pb::ClientLoggedSeverity::Warning => LoggedSeverity::Warning,
                pb::ClientLoggedSeverity::Unspecified => {
                    return Err(DecodeModelError::InvalidField("severity"));
                }
            },
            message: text(logged.message, "message")?,
            repeats: logged.repeats,
        },
    })
}

fn decode_open_stage(stage: i32) -> Result<SessionOpenStage, DecodeModelError> {
    match known(stage, "stage")? {
        pb::ClientSessionOpenStage::Bootstrap => Ok(SessionOpenStage::Bootstrap),
        pb::ClientSessionOpenStage::Handshake => Ok(SessionOpenStage::Handshake),
        pb::ClientSessionOpenStage::Unspecified => Err(DecodeModelError::InvalidField("stage")),
    }
}

fn decode_open_failed(
    failed: pb::ClientSessionOpenFailed,
) -> Result<ClientEventKind, DecodeModelError> {
    Ok(ClientEventKind::SessionOpenFailed {
        stage: decode_open_stage(failed.stage)?,
        timed_out: failed.timed_out,
        after: Duration::from_millis(failed.after_ms),
        message: text(failed.message, "message")?,
    })
}

fn decode_open_interrupted(
    interrupted: &pb::ClientSessionOpenInterrupted,
) -> Result<ClientEventKind, DecodeModelError> {
    Ok(ClientEventKind::SessionOpenInterrupted {
        stage: decode_open_stage(interrupted.stage)?,
        after: Duration::from_millis(interrupted.after_ms),
        interruption: match known(interrupted.interruption, "interruption")? {
            pb::ClientSessionOpenInterruption::Abandoned => SessionOpenInterruption::Abandoned,
            pb::ClientSessionOpenInterruption::PageHidden => SessionOpenInterruption::PageHidden,
            pb::ClientSessionOpenInterruption::Unspecified => {
                return Err(DecodeModelError::InvalidField("interruption"));
            }
        },
    })
}

/// A cause, or none from a page that predates causes.
fn decode_unresponsive_cause(
    cause: i32,
) -> Result<Option<SessionUnresponsiveCause>, DecodeModelError> {
    Ok(match known(cause, "cause")? {
        pb::ClientSessionUnresponsiveCause::Unspecified => None,
        pb::ClientSessionUnresponsiveCause::Heartbeat => Some(SessionUnresponsiveCause::Heartbeat),
        pb::ClientSessionUnresponsiveCause::ReturnProbe => {
            Some(SessionUnresponsiveCause::ReturnProbe)
        }
        pb::ClientSessionUnresponsiveCause::NoResponse => {
            Some(SessionUnresponsiveCause::NoResponse)
        }
        pb::ClientSessionUnresponsiveCause::StreamsUnanswered => {
            Some(SessionUnresponsiveCause::StreamsUnanswered)
        }
    })
}

fn decode_session_closed(
    closed: pb::ClientSessionClosed,
) -> Result<ClientEventKind, DecodeModelError> {
    use pb::client_session_closed::Close;
    Ok(ClientEventKind::SessionClosed {
        lifetime: Duration::from_millis(closed.lifetime_ms),
        close: match closed
            .close
            .ok_or(DecodeModelError::MissingField("close"))?
        {
            Close::Clean(clean) => SessionClose::Clean {
                code: clean.code,
                reason: text(clean.reason, "reason")?,
            },
            Close::Lost(message) => SessionClose::Lost {
                message: text(message, "lost")?,
            },
        },
    })
}

fn decode_box_going_down(
    going_down: pb::ClientBoxGoingDown,
) -> Result<ClientEventKind, DecodeModelError> {
    use pb::client_box_going_down::Down;
    Ok(ClientEventKind::BoxGoingDown {
        down: match going_down
            .down
            .ok_or(DecodeModelError::MissingField("down"))?
        {
            Down::Sleep(reason) => RemoteHostPowerDown::Sleep(
                known::<pb::RemoteHostSleepReason>(reason, "sleep")?.into(),
            ),
            Down::Shutdown(kind) => RemoteHostPowerDown::Shutdown(
                known::<pb::RemoteHostShutdownKind>(kind, "shutdown")?.into(),
            ),
        },
    })
}

fn decode_fallback_cause(cause: i32) -> Result<ServiceWorkerFallbackCause, DecodeModelError> {
    match known(cause, "cause")? {
        pb::ClientServiceWorkerFallbackCause::TimedOut => Ok(ServiceWorkerFallbackCause::TimedOut),
        pb::ClientServiceWorkerFallbackCause::Unreachable => {
            Ok(ServiceWorkerFallbackCause::Unreachable)
        }
        pb::ClientServiceWorkerFallbackCause::Refused => Ok(ServiceWorkerFallbackCause::Refused),
        pb::ClientServiceWorkerFallbackCause::Unspecified => {
            Err(DecodeModelError::InvalidField("cause"))
        }
    }
}

impl TryFrom<pb::ReportClientEventsRequest> for ClientEventReport {
    type Error = DecodeModelError;

    fn try_from(request: pb::ReportClientEventsRequest) -> Result<Self, Self::Error> {
        let events = request
            .events
            .into_iter()
            .map(ClientEvent::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(events).map_err(|_| DecodeModelError::InvalidField("events"))
    }
}

impl From<&StoredClientEvent> for pb::StoredClientEvent {
    fn from(stored: &StoredClientEvent) -> Self {
        Self {
            id: stored.id.get(),
            device_id: stored
                .device
                .as_ref()
                .map(|device| device.id.as_str().to_owned()),
            device_label: stored
                .device
                .as_ref()
                .and_then(|device| device.label.as_ref())
                .map(|label| label.as_str().to_owned()),
            received_at_unix_ms: stored.received_at.unix_millis(),
            event: Some(pb::ClientEvent::from(&stored.event)),
        }
    }
}

impl TryFrom<pb::StoredClientEvent> for StoredClientEvent {
    type Error = DecodeModelError;

    fn try_from(stored: pb::StoredClientEvent) -> Result<Self, Self::Error> {
        let device = stored
            .device_id
            .map(|id| {
                Ok::<_, DecodeModelError>(ReportingDevice {
                    id: PairedDeviceId::parse(id)
                        .map_err(|_| DecodeModelError::InvalidField("device_id"))?,
                    label: stored
                        .device_label
                        .map(ConnectionLabel::parse)
                        .transpose()
                        .map_err(|_| DecodeModelError::InvalidField("device_label"))?,
                })
            })
            .transpose()?;
        Ok(Self {
            id: StoredClientEventId::new(stored.id),
            device,
            received_at: ClientEventTime::from_unix_millis(stored.received_at_unix_ms),
            event: stored
                .event
                .ok_or(DecodeModelError::MissingField("event"))?
                .try_into()?,
        })
    }
}

/// The token that continues a listing after `cursor`.
#[must_use]
pub fn encode_client_events_page_token(cursor: &ClientEventCursor) -> String {
    format!(
        "{}{PAGE_TOKEN_SEPARATOR}{}",
        cursor.occurred_at.unix_millis(),
        cursor.id.get()
    )
}

pub fn decode_client_events_page_token(token: &str) -> Result<ClientEventCursor, DecodeModelError> {
    let invalid = DecodeModelError::InvalidField("page_token");
    let (occurred_at, id) = token.split_once(PAGE_TOKEN_SEPARATOR).ok_or(invalid)?;
    Ok(ClientEventCursor {
        occurred_at: ClientEventTime::from_unix_millis(occurred_at.parse().map_err(|_| invalid)?),
        id: StoredClientEventId::new(id.parse().map_err(|_| invalid)?),
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        RemoteHostShutdownKind, RemoteHostSleepReason,
        connections::client_start::{PageNavigation, PageRestartReason, PreviousPageEnd},
    };

    use super::*;

    fn event(kind: ClientEventKind) -> ClientEvent {
        ClientEvent {
            key: ClientEventKey::new(u64::MAX),
            occurred_at: ClientEventTime::from_unix_millis(1_764_420_000_250),
            page: PageVisibility::Hidden,
            gateway: Some(MachineName::try_new("tower".to_owned()).unwrap()),
            kind,
        }
    }

    fn every_kind() -> Vec<ClientEventKind> {
        let text = ClientEventText::cut("some words");
        vec![
            ClientEventKind::PageStarted(ClientStart {
                navigation: PageNavigation::Reload,
                previous_page_end: PreviousPageEnd::Vanished,
                restart_reason: Some(PageRestartReason::ConnectionRestored),
            }),
            ClientEventKind::PageHidden,
            ClientEventKind::PageShown {
                hidden_for: Duration::from_millis(1_250),
            },
            ClientEventKind::SessionOpened {
                bootstrap: Duration::from_millis(120),
                handshake: Duration::from_millis(80),
            },
            ClientEventKind::SessionOpenFailed {
                stage: SessionOpenStage::Handshake,
                timed_out: true,
                after: Duration::from_secs(5),
                message: text.clone(),
            },
            ClientEventKind::SessionClosed {
                lifetime: Duration::from_secs(60),
                close: SessionClose::Clean {
                    code: 7,
                    reason: text.clone(),
                },
            },
            ClientEventKind::SessionClosed {
                lifetime: Duration::from_secs(61),
                close: SessionClose::Lost {
                    message: text.clone(),
                },
            },
            ClientEventKind::SessionOpenInterrupted {
                stage: SessionOpenStage::Bootstrap,
                after: Duration::from_millis(700),
                interruption: SessionOpenInterruption::PageHidden,
            },
            ClientEventKind::SessionUnresponsive {
                lifetime: Duration::from_secs(2),
                cause: None,
            },
            ClientEventKind::SessionUnresponsive {
                lifetime: Duration::from_secs(2),
                cause: Some(SessionUnresponsiveCause::StreamsUnanswered),
            },
            ClientEventKind::TerminalOpenFailed {
                stage: TerminalOpenStage::Stream,
                after: Duration::from_secs(5),
            },
            ClientEventKind::TerminalFailed {
                cause: TerminalFailureCause::RetriesSpent,
            },
            ClientEventKind::GatewayMoved {
                from: Some(MachineName::try_new("gus".to_owned()).unwrap()),
                cause: GatewayMoveCause::Unreachable,
            },
            ClientEventKind::BoxGoingDown {
                down: RemoteHostPowerDown::Sleep(RemoteHostSleepReason::LidClosed),
            },
            ClientEventKind::BoxGoingDown {
                down: RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Reboot),
            },
            ClientEventKind::ServiceWorkerFallback {
                cause: ServiceWorkerFallbackCause::TimedOut,
            },
            ClientEventKind::Panic {
                message: text.clone(),
            },
            ClientEventKind::Logged {
                severity: LoggedSeverity::Warning,
                message: text,
                repeats: 3,
            },
        ]
    }

    #[test]
    fn every_event_kind_survives_the_wire() {
        for kind in every_kind() {
            let event = event(kind);
            assert_eq!(
                ClientEvent::try_from(pb::ClientEvent::from(&event)),
                Ok(event)
            );
        }
    }

    #[test]
    fn events_need_a_kind_known_values_and_bounded_texts() {
        let valid = pb::ClientEvent::from(&event(ClientEventKind::PageHidden));
        let failed = |stage, message: String| pb::ClientEvent {
            kind: Some(pb::client_event::Kind::SessionOpenFailed(
                pb::ClientSessionOpenFailed {
                    stage,
                    timed_out: false,
                    after_ms: 1,
                    message,
                },
            )),
            ..valid.clone()
        };
        for (request, error) in [
            (
                pb::ClientEvent {
                    kind: None,
                    ..valid.clone()
                },
                DecodeModelError::MissingField("kind"),
            ),
            (
                pb::ClientEvent {
                    gateway: Some("-not a machine".to_owned()),
                    ..valid.clone()
                },
                DecodeModelError::InvalidField("gateway"),
            ),
            (
                failed(0, String::new()),
                DecodeModelError::InvalidField("stage"),
            ),
            (
                failed(9, String::new()),
                DecodeModelError::UnknownEnum("stage"),
            ),
            (
                failed(1, "x".repeat(257)),
                DecodeModelError::InvalidField("message"),
            ),
        ] {
            assert_eq!(ClientEvent::try_from(request), Err(error));
        }
    }

    #[test]
    fn a_report_needs_one_to_its_bound_of_events() {
        let one = pb::ClientEvent::from(&event(ClientEventKind::PageHidden));
        assert!(
            ClientEventReport::try_from(pb::ReportClientEventsRequest {
                events: vec![one.clone(); CLIENT_EVENTS_PER_REPORT_MAX],
            })
            .is_ok()
        );
        for events in [Vec::new(), vec![one; CLIENT_EVENTS_PER_REPORT_MAX + 1]] {
            assert_eq!(
                ClientEventReport::try_from(pb::ReportClientEventsRequest { events }),
                Err(DecodeModelError::InvalidField("events"))
            );
        }
    }

    #[test]
    fn a_report_takes_events_until_its_count_or_size_bound() {
        let small = pb::ClientEvent::from(&event(ClientEventKind::PageHidden));
        let small_events = vec![small; CLIENT_EVENTS_PER_REPORT_MAX + 10];
        assert_eq!(
            client_events_report_len(&small_events),
            CLIENT_EVENTS_PER_REPORT_MAX
        );

        let long_name = MachineName::try_new("m".repeat(253)).unwrap();
        let largest = pb::ClientEvent::from(&ClientEvent {
            gateway: Some(long_name.clone()),
            ..event(ClientEventKind::GatewayMoved {
                from: Some(long_name),
                cause: GatewayMoveCause::Chosen,
            })
        });
        let largest_events = vec![largest; CLIENT_EVENTS_PER_REPORT_MAX];
        let taken = client_events_report_len(&largest_events);
        assert!(taken < CLIENT_EVENTS_PER_REPORT_MAX, "{taken}");
        let report = pb::ReportClientEventsRequest {
            events: largest_events[..taken].to_vec(),
        };
        assert!(report.encoded_len() <= CLIENT_EVENTS_REPORT_BYTES_MAX);
        let one_more = pb::ReportClientEventsRequest {
            events: largest_events[..=taken].to_vec(),
        };
        assert!(one_more.encoded_len() > CLIENT_EVENTS_REPORT_BYTES_MAX);
    }

    #[test]
    fn page_tokens_continue_after_their_cursor_and_others_are_refused() {
        let cursor = ClientEventCursor {
            occurred_at: ClientEventTime::from_unix_millis(-5),
            id: StoredClientEventId::new(42),
        };
        assert_eq!(
            decode_client_events_page_token(&encode_client_events_page_token(&cursor)),
            Ok(cursor)
        );
        for token in ["", "12", "a.b", "1.2.3"] {
            assert_eq!(
                decode_client_events_page_token(token),
                Err(DecodeModelError::InvalidField("page_token"))
            );
        }
    }
}
