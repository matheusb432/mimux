//! How long each step of one attachment attempt took, which the window's log records once the
//! attempt brings its first output.

use std::time::Duration;

use mimux_models::HostSession;
use tokio::time::Instant;

/// An attempt that takes this long to bring output is logged as a warning, which the window's
/// default log keeps.
const FIRST_OUTPUT_DURATION_SLOW: Duration = Duration::from_secs(1);

/// The steps of opening an attachment, in order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AttachmentStep {
    /// The server granted a stream connection.
    Bootstrapped,
    /// The stream transport finished its handshake.
    Connected,
    /// The terminal stream carried the hello.
    Opened,
    /// The server answered the hello, which for a session on another host waits for its `ssh`.
    Answered,
}

/// When one attachment attempt started and finished each [`AttachmentStep`].
#[derive(Clone, Copy, Debug)]
pub(super) struct AttachmentTiming {
    started: Instant,
    bootstrapped: Option<Instant>,
    connected: Option<Instant>,
    opened: Option<Instant>,
    answered: Option<Instant>,
}

impl AttachmentTiming {
    pub(super) fn start() -> Self {
        Self {
            started: Instant::now(),
            bootstrapped: None,
            connected: None,
            opened: None,
            answered: None,
        }
    }

    pub(super) fn finish(&mut self, step: AttachmentStep) {
        let now = Some(Instant::now());
        match step {
            AttachmentStep::Bootstrapped => self.bootstrapped = now,
            AttachmentStep::Connected => self.connected = now,
            AttachmentStep::Opened => self.opened = now,
            AttachmentStep::Answered => self.answered = now,
        }
    }

    /// Logs each step's duration now that `session`'s attachment brought its first output.
    pub(super) fn report_first_output(&self, session: &HostSession) {
        let now = Instant::now();
        let bootstrap_ms = millis_between(Some(self.started), self.bootstrapped);
        let connect_ms = millis_between(self.bootstrapped, self.connected);
        let open_ms = millis_between(self.connected, self.opened);
        let answer_ms = millis_between(self.opened, self.answered);
        let first_output_ms = millis_between(self.answered, Some(now));
        let total = now.saturating_duration_since(self.started);
        let total_ms = total.as_millis();
        if total >= FIRST_OUTPUT_DURATION_SLOW {
            tracing::warn!(
                session = %session,
                bootstrap_ms,
                connect_ms,
                open_ms,
                answer_ms,
                first_output_ms,
                total_ms,
                "terminal attachment was slow to bring output"
            );
        } else {
            tracing::info!(
                session = %session,
                bootstrap_ms,
                connect_ms,
                open_ms,
                answer_ms,
                first_output_ms,
                total_ms,
                "terminal attachment brought its first output"
            );
        }
    }
}

/// Milliseconds from `from` to `to`, or `None` when either step did not finish.
fn millis_between(from: Option<Instant>, to: Option<Instant>) -> Option<u128> {
    Some(to?.saturating_duration_since(from?).as_millis())
}
