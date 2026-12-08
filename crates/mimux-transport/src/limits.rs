//! Client reconnect limits.

pub const BACKOFF_BASE_MS: u64 = 500;
pub const BACKOFF_MAX_MS: u64 = 8_000;
pub const CONNECTION_READY_TIMEOUT_MS: u64 = 10_000;
pub const FOREGROUND_RECOVERY_TIMEOUT_MS: u64 = 2_000;
pub const STREAM_CONNECTION_OPEN_TIMEOUT_MS: u64 = 5_000;
/// Bounds the wait before the shared stream session tries to open again after failing, and so the
/// wait of a stream the session refused meanwhile; as long as a stream's longest reconnect delay,
/// so a connection that comes back is found as soon as a stream would retry.
pub const SESSION_OPEN_RETRY_DELAY_MAX_MS: u64 = BACKOFF_MAX_MS;
/// Bounds the extra wait before replacing a socket that silently died while backgrounded.
///
/// The wait follows measured probe round trips, so a slow cellular link keeps its healthy stream,
/// and stays well inside [`FOREGROUND_RECOVERY_TIMEOUT_MS`] so a replacement can still finish.
pub const RESUME_PROBE_TIMEOUT_MIN_MS: u64 = 250;
pub const RESUME_PROBE_TIMEOUT_MAX_MS: u64 = 1_000;
/// Used before any probe has been acknowledged.
pub const RESUME_PROBE_TIMEOUT_UNMEASURED_MS: u64 = 750;
/// Round trips a probe may take before its stream is presumed dead.
pub const RESUME_PROBE_ROUND_TRIPS: u64 = 3;
/// Bounds the input a terminal holds while its stream cannot take it: a terminal input frame.
pub const HELD_INPUT_BYTES_MAX: usize = 64 * 1024;
/// How long held input may wait for its stream, on the wall clock from the first key held, before
/// it is dropped rather than sent to what may by then be another prompt.
pub const HELD_INPUT_AGE_MAX_MS: u64 = 10_000;
/// How often a visible page asks the server to echo a heartbeat on the shared connection.
pub const CONNECTION_HEARTBEAT_INTERVAL_MS: u64 = 5_000;
/// How long an echo may take while the page stays visible before the connection counts as lost.
///
/// Well below the 30 s QUIC idle timeout phones and Chromium negotiate, and long enough for an echo
/// queued behind heavy terminal output on a slow link.
pub const CONNECTION_HEARTBEAT_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconnectAttempt {
    First,
    Second,
    Third,
    Fourth,
    Fifth,
}

impl ReconnectAttempt {
    #[must_use]
    pub const fn number(self) -> u32 {
        match self {
            Self::First => 1,
            Self::Second => 2,
            Self::Third => 3,
            Self::Fourth => 4,
            Self::Fifth => 5,
        }
    }

    pub(crate) const fn backoff_index(self) -> u32 {
        self.number() - 1
    }

    pub(crate) const fn next(self) -> Option<Self> {
        match self {
            Self::First => Some(Self::Second),
            Self::Second => Some(Self::Third),
            Self::Third => Some(Self::Fourth),
            Self::Fourth => Some(Self::Fifth),
            Self::Fifth => None,
        }
    }
}

pub const RECONNECT_ATTEMPTS_MAX: u32 = ReconnectAttempt::Fifth.number();
