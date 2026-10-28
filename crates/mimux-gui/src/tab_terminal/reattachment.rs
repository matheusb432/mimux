//! Which attachment ends keep a tab terminal reattaching, and how long it waits between attempts.

use std::{process::ExitStatus, time::Duration};

use mimux_models::HostSession;
use mimux_wire::terminal::TerminalRejection;

/// An attachment that stayed attached this long was healthy, so its loss retries promptly again.
const ATTACHED_DURATION_HEALTHY: Duration = Duration::from_secs(10);
const LOCAL_DELAY_MIN: Duration = Duration::from_millis(500);
const LOCAL_DELAY_MAX: Duration = Duration::from_secs(5);
/// Each attempt on another host waits for the server's `ssh` to connect, so retries space out more.
const REMOTE_DELAY_MIN: Duration = Duration::from_secs(1);
const REMOTE_DELAY_MAX: Duration = Duration::from_secs(15);

/// How one attachment attempt ended.
#[derive(Debug)]
pub(super) enum AttachmentEnd<Cause> {
    /// The server announced that the session exited or its client detached.
    SessionEnded,
    Rejected(TerminalRejection),
    /// The transport failed before the server announced an end; `attached_for` is absent when the
    /// attempt never completed its handshake.
    Lost {
        attached_for: Option<Duration>,
        cause: Cause,
    },
    CloseRequested,
    /// The terminal thread stopped consuming output.
    TerminalStopped,
}

/// Why a tab terminal stops reattaching, or a local program's terminal stops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Finish {
    SessionEnded,
    Rejected(TerminalRejection),
    Closed,
    TerminalStopped,
    /// The local program exited with a failure status or a signal ended it.
    ProgramFailed(ExitStatus),
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum NextStep<Cause> {
    Reattach { delay: Duration, cause: Cause },
    Finish(Finish),
}

/// Retries lost attachments without an attempt limit: only a close request, a session end, a
/// rejection, or a stopped terminal ends the tab terminal, and each delay doubles up to a cap.
#[derive(Debug)]
pub(super) struct Reattachment {
    delay_min: Duration,
    delay_max: Duration,
    delay_next: Duration,
}

impl Reattachment {
    pub(super) fn for_target(target: &HostSession) -> Self {
        let (delay_min, delay_max) = match target.host() {
            None => (LOCAL_DELAY_MIN, LOCAL_DELAY_MAX),
            Some(_) => (REMOTE_DELAY_MIN, REMOTE_DELAY_MAX),
        };
        Self {
            delay_min,
            delay_max,
            delay_next: delay_min,
        }
    }

    pub(super) fn after<Cause>(&mut self, end: AttachmentEnd<Cause>) -> NextStep<Cause> {
        match end {
            AttachmentEnd::SessionEnded => NextStep::Finish(Finish::SessionEnded),
            AttachmentEnd::Rejected(rejection) => NextStep::Finish(Finish::Rejected(rejection)),
            AttachmentEnd::CloseRequested => NextStep::Finish(Finish::Closed),
            AttachmentEnd::TerminalStopped => NextStep::Finish(Finish::TerminalStopped),
            AttachmentEnd::Lost {
                attached_for,
                cause,
            } => {
                if attached_for
                    .is_some_and(|attached_for| attached_for >= ATTACHED_DURATION_HEALTHY)
                {
                    self.delay_next = self.delay_min;
                }
                let delay = self.delay_next;
                self.delay_next = delay.saturating_mul(2).min(self.delay_max);
                NextStep::Reattach { delay, cause }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    fn session() -> SessionName {
        SessionName::try_new("alpha".to_owned()).unwrap()
    }

    fn lost(attached_for: Option<Duration>) -> AttachmentEnd<()> {
        AttachmentEnd::Lost {
            attached_for,
            cause: (),
        }
    }

    fn next_steps(
        reattachment: &mut Reattachment,
        ends: Vec<AttachmentEnd<()>>,
    ) -> Vec<NextStep<()>> {
        ends.into_iter()
            .map(|end| reattachment.after(end))
            .collect()
    }

    fn reattach_after(delays: impl IntoIterator<Item = Duration>) -> Vec<NextStep<()>> {
        delays
            .into_iter()
            .map(|delay| NextStep::Reattach { delay, cause: () })
            .collect()
    }

    #[test]
    fn announced_ends_rejections_and_close_requests_finish_without_retrying() {
        let mut reattachment = Reattachment::for_target(&HostSession::local(session()));
        let rejection = TerminalRejection::SessionNotFound {
            session_name: session(),
        };
        for (end, finish) in [
            (AttachmentEnd::<()>::SessionEnded, Finish::SessionEnded),
            (
                AttachmentEnd::Rejected(rejection.clone()),
                Finish::Rejected(rejection),
            ),
            (AttachmentEnd::CloseRequested, Finish::Closed),
            (AttachmentEnd::TerminalStopped, Finish::TerminalStopped),
        ] {
            assert_eq!(reattachment.after(end), NextStep::Finish(finish));
        }
    }

    #[test]
    fn lost_local_attachments_back_off_up_to_their_cap() {
        let mut reattachment = Reattachment::for_target(&HostSession::local(session()));
        let ends = (0..6).map(|_| lost(None)).collect::<Vec<_>>();
        assert_eq!(
            next_steps(&mut reattachment, ends),
            reattach_after([500, 1_000, 2_000, 4_000, 5_000, 5_000].map(Duration::from_millis))
        );
    }

    #[test]
    fn lost_remote_attachments_wait_longer_between_ssh_attempts() {
        let target = HostSession::remote(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            session(),
        );
        let mut reattachment = Reattachment::for_target(&target);
        let ends = (0..6).map(|_| lost(None)).collect::<Vec<_>>();
        assert_eq!(
            next_steps(&mut reattachment, ends),
            reattach_after([1, 2, 4, 8, 15, 15].map(Duration::from_secs))
        );
    }

    #[test]
    fn only_a_healthy_attachment_resets_the_backoff() {
        let mut reattachment = Reattachment::for_target(&HostSession::local(session()));
        let brief = ATTACHED_DURATION_HEALTHY.checked_sub(Duration::from_millis(1));
        let ends = vec![
            lost(None),
            lost(brief),
            lost(Some(ATTACHED_DURATION_HEALTHY)),
            lost(None),
        ];
        assert_eq!(
            next_steps(&mut reattachment, ends),
            reattach_after([500, 1_000, 500, 1_000].map(Duration::from_millis))
        );
    }
}
