//! What a browser page of the app reports about its pages, stream connections, and failures. The
//! box it calls keeps the events for a bounded time, so connection trouble on a phone can be read
//! afterwards on the box.

use std::{
    fmt::{self, Display, Formatter},
    time::Duration,
};

use thiserror::Error;

use super::{ConnectionLabel, PairedDeviceId, client_start::ClientStart};
use crate::{MachineName, RemoteHostPowerDown};

pub mod summary;
pub mod text;

/// Bounds the events one report carries; [`ClientEventText`] and machine names bound each event,
/// and a client also bounds a report's encoded size below the server's request limit.
pub const CLIENT_EVENTS_PER_REPORT_MAX: usize = 128;
/// How long the server keeps an event after it arrived.
pub const CLIENT_EVENT_RETENTION: Duration = Duration::from_hours(30 * 24);
/// Bounds the events the server keeps; the earliest to arrive go first.
pub const CLIENT_EVENTS_STORED_MAX: u32 = 50_000;
/// A session lost, or given up on, this soon before or after the page told its return was dropped
/// while the page was hidden: a page that runs again hears of its dead connections around then, in
/// either order. A second leaves a page busy returning time to hear, and is short against the time
/// a returned page stays in use.
pub const RETURN_LOSS_WINDOW: Duration = Duration::from_secs(1);
const CLIENT_EVENT_TEXT_BYTES_MAX: usize = 256;
const CLIENT_EVENTS_PAGE_SIZE_MAX: u32 = 500;
const CLIENT_EVENTS_PAGE_SIZE_DEFAULT: u32 = 100;

/// The browser's random identifier for one event, which makes a repeated report harmless.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ClientEventKey(u64);

impl ClientEventKey {
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// An instant in Unix milliseconds by the clock of the machine that saw it: the device's for when
/// an event happened, the server's for when it arrived.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ClientEventTime(i64);

impl ClientEventTime {
    #[must_use]
    pub const fn from_unix_millis(value: i64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn unix_millis(self) -> i64 {
        self.0
    }

    /// How long after `earlier` this is, or zero when it is not later.
    #[must_use]
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
        u64::try_from(self.0.saturating_sub(earlier.0))
            .map_or(Duration::ZERO, Duration::from_millis)
    }

    /// This instant moved back by `duration`, saturating at the earliest instant.
    #[must_use]
    pub fn saturating_sub(self, duration: Duration) -> Self {
        Self(
            self.0
                .saturating_sub(i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)),
        )
    }
}

/// Formats as an RFC 3339 UTC instant to the millisecond, such as `2026-11-08T10:00:00.250Z`.
impl Display for ClientEventTime {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match jiff::Timestamp::from_millisecond(self.0) {
            Ok(timestamp) => Display::fmt(&timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ"), formatter),
            Err(_) => write!(formatter, "{}ms", self.0),
        }
    }
}

/// Text an event carries, such as an error's message or a close reason, of at most 256 bytes.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct ClientEventText(String);

#[derive(Debug, Error, Eq, PartialEq)]
#[error("client event text holds at most {CLIENT_EVENT_TEXT_BYTES_MAX} bytes")]
pub struct ClientEventTextTooLong;

impl ClientEventText {
    /// Keeps `text` up to the bound, cut on a character boundary.
    #[must_use]
    pub fn cut(text: &str) -> Self {
        let mut end = text.len().min(CLIENT_EVENT_TEXT_BYTES_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Self(text[..end].to_owned())
    }

    pub fn try_new(text: String) -> Result<Self, ClientEventTextTooLong> {
        if text.len() > CLIENT_EVENT_TEXT_BYTES_MAX {
            return Err(ClientEventTextTooLong);
        }
        Ok(Self(text))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether the page was in the foreground when the event happened.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PageVisibility {
    Visible,
    Hidden,
}

/// Where opening a stream session failed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SessionOpenStage {
    /// The HTTPS request that asks the box for a session failed.
    Bootstrap,
    /// The WebTransport connection the box offered did not become ready.
    Handshake,
}

impl SessionOpenStage {
    /// The stage's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::Handshake => "handshake",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Bootstrap, Self::Handshake]
            .into_iter()
            .find(|stage| stage.as_str() == name)
    }
}

/// What stopped a stream session open before it opened or failed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SessionOpenInterruption {
    /// The page gave the open up, as when it left or replaced the session.
    Abandoned,
    /// The page went to the background with the open still pending; it may finish later.
    PageHidden,
}

impl SessionOpenInterruption {
    /// The interruption's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Abandoned => "abandoned",
            Self::PageHidden => "page_hidden",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Abandoned, Self::PageHidden]
            .into_iter()
            .find(|interruption| interruption.as_str() == name)
    }
}

/// Why the page gave up on a stream session.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SessionUnresponsiveCause {
    /// An echo of the session's heartbeat was overdue.
    Heartbeat,
    /// A terminal's probe went unanswered after the page returned, and nothing on the session
    /// answered since the return.
    ReturnProbe,
    /// A stream did not open or answer in time, and nothing on the session answered since it began
    /// opening.
    NoResponse,
    /// New streams kept failing to open or answer in time, while older ones still answered.
    StreamsUnanswered,
}

impl SessionUnresponsiveCause {
    /// The cause's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Heartbeat => "heartbeat",
            Self::ReturnProbe => "return_probe",
            Self::NoResponse => "no_response",
            Self::StreamsUnanswered => "streams_unanswered",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Heartbeat,
            Self::ReturnProbe,
            Self::NoResponse,
            Self::StreamsUnanswered,
        ]
        .into_iter()
        .find(|cause| cause.as_str() == name)
    }
}

/// Where a terminal's attempt to open its stream failed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalOpenStage {
    /// No stream session opened for the stream to ride on.
    Session,
    /// The open session did not create the stream in time.
    Stream,
    /// The stream asked for the terminal, but closed or ran out of time before the box's answer.
    Hello,
}

impl TerminalOpenStage {
    /// The stage's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Stream => "stream",
            Self::Hello => "hello",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Session, Self::Stream, Self::Hello]
            .into_iter()
            .find(|stage| stage.as_str() == name)
    }
}

/// Why a terminal stopped connecting until something reopens it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalFailureCause {
    /// Every try of a reconnect cycle failed; showing the terminal, a return to the page, or a new
    /// connection tries again.
    RetriesSpent,
    /// The connection was lost under a reconnect policy that leaves reopening to the user.
    ConnectionLost,
    /// The box refused the terminal.
    Rejected,
}

impl TerminalFailureCause {
    /// The cause's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RetriesSpent => "retries_spent",
            Self::ConnectionLost => "connection_lost",
            Self::Rejected => "rejected",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::RetriesSpent, Self::ConnectionLost, Self::Rejected]
            .into_iter()
            .find(|cause| cause.as_str() == name)
    }
}

/// How a stream session that had opened ended.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum SessionClose {
    /// Either side closed it, with this code and reason.
    Clean { code: u32, reason: ClientEventText },
    /// The connection was lost without a close, as when it timed out, in the browser's words.
    Lost { message: ClientEventText },
}

/// Why the app moved to another box.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GatewayMoveCause {
    /// The box it called stopped answering or said it goes down.
    Unreachable,
    /// The box it called had not failed: the user chose another box, or another one answered first
    /// as the app started.
    Chosen,
}

impl GatewayMoveCause {
    /// The cause's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Chosen => "chosen",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Unreachable, Self::Chosen]
            .into_iter()
            .find(|cause| cause.as_str() == name)
    }
}

/// Why the service worker started the page from its cached copy of the app.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ServiceWorkerFallbackCause {
    /// The box did not answer within the worker's bound.
    TimedOut,
    /// The request did not reach the box.
    Unreachable,
    /// The box answered with an error.
    Refused,
}

impl ServiceWorkerFallbackCause {
    /// The cause's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TimedOut => "timed_out",
            Self::Unreachable => "unreachable",
            Self::Refused => "refused",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::TimedOut, Self::Unreachable, Self::Refused]
            .into_iter()
            .find(|cause| cause.as_str() == name)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum LoggedSeverity {
    Error,
    Warning,
}

impl LoggedSeverity {
    /// The severity's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Error, Self::Warning]
            .into_iter()
            .find(|severity| severity.as_str() == name)
    }
}

/// What happened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClientEventKind {
    PageStarted(ClientStart),
    PageHidden,
    /// The page returned to the foreground after `hidden_for`.
    PageShown {
        hidden_for: Duration,
    },
    /// A stream session became ready: the bootstrap request took `bootstrap`, then the
    /// WebTransport handshake `handshake`.
    SessionOpened {
        bootstrap: Duration,
        handshake: Duration,
    },
    SessionOpenFailed {
        stage: SessionOpenStage,
        /// Whether the open ran out of its time rather than failing.
        timed_out: bool,
        after: Duration,
        message: ClientEventText,
    },
    /// A stream session open stopped, or was left pending, at `stage`, `after` it began.
    SessionOpenInterrupted {
        stage: SessionOpenStage,
        after: Duration,
        interruption: SessionOpenInterruption,
    },
    SessionClosed {
        lifetime: Duration,
        close: SessionClose,
    },
    /// The page gave up on a session that stopped answering, `lifetime` after it opened; pages
    /// that predate causes send none.
    SessionUnresponsive {
        lifetime: Duration,
        cause: Option<SessionUnresponsiveCause>,
    },
    /// A terminal's attempt to open its stream failed at `stage`, `after` it began.
    TerminalOpenFailed {
        stage: TerminalOpenStage,
        after: Duration,
    },
    /// A terminal stopped connecting.
    TerminalFailed {
        cause: TerminalFailureCause,
    },
    /// The app moved to the event's gateway from `from`.
    GatewayMoved {
        from: Option<MachineName>,
        cause: GatewayMoveCause,
    },
    /// The event's gateway said it goes down.
    BoxGoingDown {
        down: RemoteHostPowerDown,
    },
    ServiceWorkerFallback {
        cause: ServiceWorkerFallbackCause,
    },
    /// The app panicked, which ends it until the page reloads.
    Panic {
        message: ClientEventText,
    },
    /// The app logged an error or warning, `repeats` more times within a minute of the last.
    Logged {
        severity: LoggedSeverity,
        message: ClientEventText,
        repeats: u32,
    },
}

impl ClientEventKind {
    /// The kind's stable name, which storage, the CLI, and agents read.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::PageStarted(_) => "page_started",
            Self::PageHidden => "page_hidden",
            Self::PageShown { .. } => "page_shown",
            Self::SessionOpened { .. } => "session_opened",
            Self::SessionOpenFailed { .. } => "session_open_failed",
            Self::SessionOpenInterrupted { .. } => "session_open_interrupted",
            Self::SessionClosed { .. } => "session_closed",
            Self::SessionUnresponsive { .. } => "session_unresponsive",
            Self::TerminalOpenFailed { .. } => "terminal_open_failed",
            Self::TerminalFailed { .. } => "terminal_failed",
            Self::GatewayMoved { .. } => "gateway_moved",
            Self::BoxGoingDown { .. } => "box_going_down",
            Self::ServiceWorkerFallback { .. } => "service_worker_fallback",
            Self::Panic { .. } => "panic",
            Self::Logged { .. } => "logged",
        }
    }

    /// How long the session lived that this tells was lost or given up on, which a page that
    /// returns hears after it happened.
    #[must_use]
    pub const fn dropped_session_lifetime(&self) -> Option<Duration> {
        match self {
            Self::SessionClosed {
                lifetime,
                close: SessionClose::Lost { .. },
            }
            | Self::SessionUnresponsive { lifetime, .. } => Some(*lifetime),
            _ => None,
        }
    }
}

/// One thing that happened in a browser page of the app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientEvent {
    pub key: ClientEventKey,
    pub occurred_at: ClientEventTime,
    /// For a session lost or given up on, where the page was when it was dropped, which a page
    /// that returns hears later. Pages that did not tell the two apart recorded such a drop as
    /// visible, so count drops through [`summary::ClientEventTally`].
    pub page: PageVisibility,
    /// The box the event concerns, by its machine name, when the page knew it: the box a session
    /// reached, or the one the app called.
    pub gateway: Option<MachineName>,
    pub kind: ClientEventKind,
}

/// The events of one report: at least one, at most [`CLIENT_EVENTS_PER_REPORT_MAX`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientEventReport(Vec<ClientEvent>);

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ClientEventReportError {
    #[error("a client event report carries at least one event")]
    Empty,
    #[error("a client event report carries at most {CLIENT_EVENTS_PER_REPORT_MAX} events")]
    TooMany,
}

impl ClientEventReport {
    pub fn try_new(events: Vec<ClientEvent>) -> Result<Self, ClientEventReportError> {
        if events.is_empty() {
            return Err(ClientEventReportError::Empty);
        }
        if events.len() > CLIENT_EVENTS_PER_REPORT_MAX {
            return Err(ClientEventReportError::TooMany);
        }
        Ok(Self(events))
    }

    #[must_use]
    pub fn events(&self) -> &[ClientEvent] {
        &self.0
    }
}

/// The server's identifier for an event it keeps.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct StoredClientEventId(i64);

impl StoredClientEventId {
    #[must_use]
    pub const fn new(value: i64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// The paired device that reported an event, with its label while it stays paired.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReportingDevice {
    pub id: PairedDeviceId,
    pub label: Option<ConnectionLabel>,
}

/// An event as the server keeps it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredClientEvent {
    pub id: StoredClientEventId,
    /// Absent for a report no paired device made, such as one over the local socket.
    pub device: Option<ReportingDevice>,
    pub received_at: ClientEventTime,
    pub event: ClientEvent,
}

/// Where a listing, newest first by when events happened, continues: after this event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientEventCursor {
    pub occurred_at: ClientEventTime,
    pub id: StoredClientEventId,
}

impl ClientEventCursor {
    #[must_use]
    pub const fn after(event: &StoredClientEvent) -> Self {
        Self {
            occurred_at: event.event.occurred_at,
            id: event.id,
        }
    }
}

/// How many events one page of a listing holds: 1 to 500.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientEventPageSize(u32);

#[derive(Debug, Error, Eq, PartialEq)]
#[error("a page holds 1 to {CLIENT_EVENTS_PAGE_SIZE_MAX} client events")]
pub struct ClientEventPageSizeError;

impl ClientEventPageSize {
    pub const DEFAULT: Self = Self(CLIENT_EVENTS_PAGE_SIZE_DEFAULT);
    pub const MAX: Self = Self(CLIENT_EVENTS_PAGE_SIZE_MAX);

    pub const fn try_new(value: u32) -> Result<Self, ClientEventPageSizeError> {
        if value == 0 || value > CLIENT_EVENTS_PAGE_SIZE_MAX {
            return Err(ClientEventPageSizeError);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(key: u64) -> ClientEvent {
        ClientEvent {
            key: ClientEventKey::new(key),
            occurred_at: ClientEventTime::from_unix_millis(1),
            page: PageVisibility::Visible,
            gateway: None,
            kind: ClientEventKind::PageHidden,
        }
    }

    #[test]
    fn text_is_cut_on_a_character_boundary_and_longer_text_is_refused() {
        let long = "é".repeat(200);
        let cut = ClientEventText::cut(&long);
        assert_eq!(cut.as_str().len(), 256);
        assert!(cut.as_str().chars().all(|character| character == 'é'));
        let odd = format!("a{long}");
        assert_eq!(ClientEventText::cut(&odd).as_str().len(), 255);
        assert_eq!(ClientEventText::cut("short").as_str(), "short");
        assert_eq!(
            ClientEventText::try_new("x".repeat(257)),
            Err(ClientEventTextTooLong)
        );
        assert!(ClientEventText::try_new("x".repeat(256)).is_ok());
    }

    #[test]
    fn a_report_carries_one_to_its_bound_of_events() {
        assert_eq!(
            ClientEventReport::try_new(Vec::new()),
            Err(ClientEventReportError::Empty)
        );
        let full = (0..CLIENT_EVENTS_PER_REPORT_MAX as u64)
            .map(event)
            .collect();
        assert!(ClientEventReport::try_new(full).is_ok());
        let over = (0..=CLIENT_EVENTS_PER_REPORT_MAX as u64)
            .map(event)
            .collect();
        assert_eq!(
            ClientEventReport::try_new(over),
            Err(ClientEventReportError::TooMany)
        );
    }

    #[test]
    fn page_sizes_stay_within_their_bound() {
        assert_eq!(
            ClientEventPageSize::try_new(0),
            Err(ClientEventPageSizeError)
        );
        assert_eq!(
            ClientEventPageSize::try_new(500).map(ClientEventPageSize::get),
            Ok(500)
        );
        assert_eq!(
            ClientEventPageSize::try_new(501),
            Err(ClientEventPageSizeError)
        );
    }

    #[test]
    fn times_read_as_utc_instants_to_the_millisecond() {
        assert_eq!(
            ClientEventTime::from_unix_millis(1_764_420_000_250).to_string(),
            "2025-11-29T12:40:00.250Z"
        );
        let later = ClientEventTime::from_unix_millis(5_000);
        let earlier = ClientEventTime::from_unix_millis(2_000);
        assert_eq!(
            later.saturating_duration_since(earlier),
            Duration::from_secs(3)
        );
        assert_eq!(earlier.saturating_duration_since(later), Duration::ZERO);
    }
}
