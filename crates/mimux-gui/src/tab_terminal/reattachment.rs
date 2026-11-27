//! Which attachment ends keep a tab terminal reattaching, how long it waits between attempts, and
//! when a tab on another host lets its attachment go or holds a new one back.

use std::{
    process::ExitStatus,
    time::{Duration, Instant},
};

use mimux_models::{
    HostSession, RemoteHost, RemoteHostListing, RemoteHostSessions, RemoteHostUnavailable,
};
use mimux_transport::{Millis, pause::StreamVisibility};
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
    /// The tab stayed hidden past its grace period, so the attachment let its session go.
    Released,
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
    Reattach {
        delay: Duration,
        cause: Cause,
    },
    /// Attach again once the tab shows, without counting a failure.
    Resume,
    Finish(Finish),
}

/// Retries lost attachments without an attempt limit: only a close request, a session end, a
/// rejection, or a stopped terminal ends the tab terminal, and each delay doubles up to a cap. A
/// rejection that the session's host is not answering waits for the host like a lost attachment.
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

    pub(super) fn after<Cause: From<RemoteHostUnavailable>>(
        &mut self,
        end: AttachmentEnd<Cause>,
    ) -> NextStep<Cause> {
        match end {
            AttachmentEnd::SessionEnded => NextStep::Finish(Finish::SessionEnded),
            AttachmentEnd::Rejected(TerminalRejection::HostUnavailable(unavailable)) => {
                NextStep::Reattach {
                    delay: self.next_delay(),
                    cause: Cause::from(unavailable),
                }
            }
            AttachmentEnd::Rejected(rejection) => NextStep::Finish(Finish::Rejected(rejection)),
            AttachmentEnd::CloseRequested => NextStep::Finish(Finish::Closed),
            AttachmentEnd::TerminalStopped => NextStep::Finish(Finish::TerminalStopped),
            AttachmentEnd::Released => NextStep::Resume,
            AttachmentEnd::Lost {
                attached_for,
                cause,
            } => {
                if attached_for
                    .is_some_and(|attached_for| attached_for >= ATTACHED_DURATION_HEALTHY)
                {
                    self.delay_next = self.delay_min;
                }
                NextStep::Reattach {
                    delay: self.next_delay(),
                    cause,
                }
            }
        }
    }

    fn next_delay(&mut self) -> Duration {
        let delay = self.delay_next;
        self.delay_next = delay.saturating_mul(2).min(self.delay_max);
        delay
    }
}

/// Whether a hidden tab's attachment to a session on another host lets its session go.
///
/// Such a session relays every byte of its output over this machine's `ssh` to that host, and
/// attaching it again opens a new `ssh` connection, so each window role picks between the
/// network and the moment showing the tab takes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HiddenRemoteStream {
    /// After the shared grace period, as the browser's tabs do; the tab attaches afresh when
    /// shown.
    #[default]
    DetachesAfterGrace,
    /// For as long as the tab terminal runs, so showing the tab again is immediate.
    StaysAttached,
}

/// When a tab terminal's attachment should let its session go while the tab is hidden: a session
/// on another host after the grace period unless its window keeps it attached, as
/// [`HiddenRemoteStream`] decides. This machine's sessions cost no network and keep their streams.
#[derive(Debug)]
pub(super) struct HiddenGrace {
    /// The attachment lets its session go after the grace period.
    releases: bool,
    epoch: Instant,
    visibility: StreamVisibility,
}

impl HiddenGrace {
    pub(super) fn new(
        target: &HostSession,
        hidden_remote: HiddenRemoteStream,
        shown: bool,
        now: Instant,
    ) -> Self {
        Self {
            releases: target.host().is_some()
                && hidden_remote == HiddenRemoteStream::DetachesAfterGrace,
            epoch: now,
            visibility: StreamVisibility::new(shown, true, 0),
        }
    }

    pub(super) fn set_shown(&mut self, shown: bool, now: Instant) {
        let now = self.millis(now);
        self.visibility.set_tab_shown(shown, now);
    }

    /// When the attachment lets its session go unless the tab shows first; never for a shown
    /// tab or an attachment that does not release its session.
    pub(super) fn release_at(&self) -> Option<Instant> {
        if !self.releases {
            return None;
        }
        let at = self.visibility.release_at()?;
        Some(self.epoch + Duration::from_millis(at))
    }

    /// Whether another attachment may start: a hidden tab whose attachment releases its session
    /// waits until it shows.
    pub(super) fn admits_reattachment(&self) -> bool {
        !self.releases || self.visibility.release_at().is_none()
    }

    fn millis(&self, now: Instant) -> Millis {
        u64::try_from(now.saturating_duration_since(self.epoch).as_millis()).unwrap_or(u64::MAX)
    }
}

/// Whether the server's latest report lets an attachment to `host` start: a host its listing
/// last found unreachable cannot answer, so reattaching waits until the server reaches it again.
/// A host the server has not listed yet, or does not report, is tried.
pub(super) fn host_may_answer(hosts: &[RemoteHostSessions], host: &RemoteHost) -> bool {
    !hosts.iter().any(|state| {
        &state.host == host && matches!(state.listing, RemoteHostListing::Unreachable { .. })
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::RemoteHostConnection;
    use mimux_transport::pause::TAB_HIDDEN_GRACE_MS;

    use super::*;
    use crate::test_fixtures::{host, local, remote, session_name};

    #[derive(Debug, Eq, PartialEq)]
    enum Cause {
        Lost,
        HostUnavailable(RemoteHostUnavailable),
    }

    impl From<RemoteHostUnavailable> for Cause {
        fn from(unavailable: RemoteHostUnavailable) -> Self {
            Self::HostUnavailable(unavailable)
        }
    }

    fn lost(attached_for: Option<Duration>) -> AttachmentEnd<Cause> {
        AttachmentEnd::Lost {
            attached_for,
            cause: Cause::Lost,
        }
    }

    fn next_steps(
        reattachment: &mut Reattachment,
        ends: Vec<AttachmentEnd<Cause>>,
    ) -> Vec<NextStep<Cause>> {
        ends.into_iter()
            .map(|end| reattachment.after(end))
            .collect()
    }

    fn reattach_after(delays: impl IntoIterator<Item = Duration>) -> Vec<NextStep<Cause>> {
        delays
            .into_iter()
            .map(|delay| NextStep::Reattach {
                delay,
                cause: Cause::Lost,
            })
            .collect()
    }

    #[test]
    fn announced_ends_rejections_and_close_requests_finish_without_retrying() {
        let mut reattachment = Reattachment::for_target(&local("alpha"));
        let rejection = TerminalRejection::SessionNotFound {
            session_name: session_name("alpha"),
        };
        for (end, finish) in [
            (AttachmentEnd::<Cause>::SessionEnded, Finish::SessionEnded),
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
    fn a_host_that_is_not_answering_keeps_its_tab_reattaching_on_the_shared_backoff() {
        let mut reattachment = Reattachment::for_target(&remote("notebook", "alpha"));
        let unavailable = RemoteHostUnavailable::new(
            host("notebook"),
            "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            mimux_models::RemoteHostUnavailableCause::NotAnswering,
            RemoteHostConnection::default(),
        );
        assert_eq!(
            reattachment.after(AttachmentEnd::Rejected(TerminalRejection::HostUnavailable(
                unavailable.clone()
            ))),
            NextStep::Reattach {
                delay: Duration::from_secs(1),
                cause: Cause::HostUnavailable(unavailable),
            }
        );
        assert_eq!(
            reattachment.after(lost(None)),
            reattach_after([Duration::from_secs(2)]).remove(0)
        );
        assert_eq!(
            reattachment.after(AttachmentEnd::<Cause>::Rejected(
                TerminalRejection::OpenFailed
            )),
            NextStep::Finish(Finish::Rejected(TerminalRejection::OpenFailed)),
            "other rejections still end the tab"
        );
    }

    #[test]
    fn lost_local_attachments_back_off_up_to_their_cap() {
        let mut reattachment = Reattachment::for_target(&local("alpha"));
        let ends = (0..6).map(|_| lost(None)).collect::<Vec<_>>();
        assert_eq!(
            next_steps(&mut reattachment, ends),
            reattach_after([500, 1_000, 2_000, 4_000, 5_000, 5_000].map(Duration::from_millis))
        );
    }

    #[test]
    fn lost_remote_attachments_wait_longer_between_ssh_attempts() {
        let target = remote("notebook", "alpha");
        let mut reattachment = Reattachment::for_target(&target);
        let ends = (0..6).map(|_| lost(None)).collect::<Vec<_>>();
        assert_eq!(
            next_steps(&mut reattachment, ends),
            reattach_after([1, 2, 4, 8, 15, 15].map(Duration::from_secs))
        );
    }

    #[test]
    fn only_a_healthy_attachment_resets_the_backoff() {
        let mut reattachment = Reattachment::for_target(&local("alpha"));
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

    #[test]
    fn a_hidden_tab_on_another_host_lets_its_session_go_after_the_grace_period() {
        let start = Instant::now();
        let grace_period = Duration::from_millis(TAB_HIDDEN_GRACE_MS);
        let mut grace = HiddenGrace::new(
            &remote("notebook", "alpha"),
            HiddenRemoteStream::DetachesAfterGrace,
            true,
            start,
        );
        assert_eq!(grace.release_at(), None);
        assert!(grace.admits_reattachment());

        grace.set_shown(false, start + Duration::from_secs(5));
        grace.set_shown(false, start + Duration::from_secs(20));
        assert_eq!(
            grace.release_at(),
            Some(start + Duration::from_secs(5) + grace_period)
        );
        assert!(!grace.admits_reattachment());

        grace.set_shown(true, start + Duration::from_secs(60));
        assert_eq!(grace.release_at(), None);
        assert!(grace.admits_reattachment());
    }

    #[test]
    fn a_tab_on_another_host_mounted_hidden_counts_its_grace_from_the_mount() {
        let start = Instant::now();
        let grace = HiddenGrace::new(
            &remote("notebook", "alpha"),
            HiddenRemoteStream::DetachesAfterGrace,
            false,
            start,
        );
        assert_eq!(
            grace.release_at(),
            Some(start + Duration::from_millis(TAB_HIDDEN_GRACE_MS))
        );
    }

    #[test]
    fn a_hidden_tab_on_another_host_that_stays_attached_never_lets_its_session_go() {
        let start = Instant::now();
        let grace_period = Duration::from_millis(TAB_HIDDEN_GRACE_MS);
        let mut grace = HiddenGrace::new(
            &remote("notebook", "alpha"),
            HiddenRemoteStream::StaysAttached,
            false,
            start,
        );
        grace.set_shown(false, start + grace_period);
        grace.set_shown(false, start + Duration::from_hours(8));
        assert_eq!(grace.release_at(), None);
        assert!(
            grace.admits_reattachment(),
            "a lost attachment comes back while hidden"
        );
    }

    #[test]
    fn a_hidden_tab_on_this_machine_keeps_its_attachment() {
        let start = Instant::now();
        let mut grace = HiddenGrace::new(
            &local("alpha"),
            HiddenRemoteStream::DetachesAfterGrace,
            false,
            start,
        );
        grace.set_shown(false, start + Duration::from_mins(10));
        assert_eq!(grace.release_at(), None);
        assert!(grace.admits_reattachment());
    }

    #[test]
    fn a_released_attachment_resumes_without_counting_as_a_failure() {
        let target = remote("notebook", "alpha");
        let mut reattachment = Reattachment::for_target(&target);
        assert_eq!(
            reattachment.after(lost(None)),
            reattach_after([Duration::from_secs(1)]).remove(0)
        );
        assert_eq!(
            reattachment.after(AttachmentEnd::<Cause>::Released),
            NextStep::Resume
        );
        assert_eq!(
            reattachment.after(lost(None)),
            reattach_after([Duration::from_secs(2)]).remove(0)
        );
    }

    #[test]
    fn only_a_host_the_server_last_found_unreachable_holds_reattachment_back() {
        let state = |name: &str, listing| RemoteHostSessions {
            host: host(name),
            listing,
            connection: RemoteHostConnection::default(),
        };
        let unreachable = || RemoteHostListing::Unreachable {
            cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
            reason: "cannot reach".to_owned(),
            last_known_sessions: Vec::new(),
        };
        let hosts = [
            state("notebook", unreachable()),
            state("studio", RemoteHostListing::Running(Vec::new())),
            state("lab", RemoteHostListing::Pending),
        ];
        let answers = |name: &str| host_may_answer(&hosts, &host(name));
        assert!(!answers("notebook"));
        assert!(answers("studio"));
        assert!(answers("lab"));
        assert!(
            answers("elsewhere"),
            "a host the server does not report is tried"
        );
        assert!(
            host_may_answer(&[], &host("notebook")),
            "no report holds nothing back"
        );
    }
}
