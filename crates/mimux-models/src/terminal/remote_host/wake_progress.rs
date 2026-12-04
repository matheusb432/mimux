//! What a client offers for waking an unavailable host, and how a wake it asked for goes, from
//! the request to the host answering or the wait ending. The phone, mimux-gui, and
//! `mimux wake --wait` follow this one decision, each in its own words.

use std::time::Duration;

use super::{
    RemoteHost, RemoteHostListing, RemoteHostSessions, RemoteHostTime, RemoteHostUnavailableCause,
    RemoteHostWake, RemoteHostWakeRefusal,
};

/// How often a client waiting for a host it woke asks the server to try the hosts again, so the
/// host is listed within seconds of answering rather than at the end of the server's backoff.
pub const REMOTE_HOST_WAKE_CHECK_INTERVAL: Duration = Duration::from_millis(2_500);
/// How long a client waits for a host it woke: a box resuming from sleep answers within about
/// half a minute, and one starting from power-off within about a minute.
pub const REMOTE_HOST_WAKE_WAIT_MAX: Duration = Duration::from_mins(3);
/// About how long a box takes to answer once its wake packet left, as clients say while they
/// wait.
pub const REMOTE_HOST_WAKE_DURATION_USUAL: Duration = Duration::from_secs(30);

/// Another host of `hosts` that answers and says it can wake `host` now, which a client names
/// when the serving box cannot wake `host` itself.
#[must_use]
pub fn remote_host_waker<'a>(
    hosts: &'a [RemoteHostSessions],
    host: &RemoteHost,
) -> Option<&'a RemoteHost> {
    hosts
        .iter()
        .find(|listed| {
            &listed.host != host
                && matches!(listed.listing, RemoteHostListing::Running(_))
                && listed.wakeable_hosts.contains(host)
        })
        .map(|listed| &listed.host)
}

impl RemoteHostSessions {
    /// Whether a client offers to wake the host, as whether the serving box can wake it now:
    /// `None` while the host answers or is not yet listed as unavailable, and while it is on with
    /// its Mimux not answering, which waking cannot fix.
    #[must_use]
    pub fn wake_offer(&self) -> Option<RemoteHostWake> {
        match &self.listing {
            RemoteHostListing::Unreachable { cause, .. }
                if *cause != RemoteHostUnavailableCause::MimuxNotAnswering =>
            {
                Some(self.wake)
            }
            RemoteHostListing::Unreachable { .. }
            | RemoteHostListing::Pending
            | RemoteHostListing::Running(_) => None,
        }
    }
}

/// How a wake a client asked for goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostWakeProgress {
    /// The client asked the server to send the host's wake packet and awaits its answer.
    Sending,
    /// The packet left at `sent_at`, on the client's clock; the client asks the server to try
    /// the hosts every [`REMOTE_HOST_WAKE_CHECK_INTERVAL`] until the host answers.
    Waiting { sent_at: RemoteHostTime },
    /// The server listed the host answering after its wake, so its tabs attach again.
    Answered,
    /// The server did not send the packet.
    Refused(RemoteHostWakeRefusal),
    /// The request failed, such as when the server did not answer it; asking again is safe.
    Failed,
    /// The host did not answer within [`REMOTE_HOST_WAKE_WAIT_MAX`] of its wake packet.
    TimedOut,
}

impl RemoteHostWakeProgress {
    /// The progress once the server answered that the packet left at `at`.
    #[must_use]
    pub const fn sent(self, at: RemoteHostTime) -> Self {
        match self {
            Self::Sending => Self::Waiting { sent_at: at },
            settled => settled,
        }
    }

    /// The progress once the server refused to send the packet.
    #[must_use]
    pub const fn refused(self, refusal: RemoteHostWakeRefusal) -> Self {
        match self {
            Self::Sending => Self::Refused(refusal),
            settled => settled,
        }
    }

    /// The progress once the request failed.
    #[must_use]
    pub const fn failed(self) -> Self {
        match self {
            Self::Sending => Self::Failed,
            settled => settled,
        }
    }

    /// Whether the request or the wait for the host is under way, so the client does not ask
    /// again.
    #[must_use]
    pub const fn is_pending(self) -> bool {
        matches!(self, Self::Sending | Self::Waiting { .. })
    }

    /// How long ago the packet left, while the client waits for the host.
    #[must_use]
    pub fn waited(self, now: RemoteHostTime) -> Option<Duration> {
        match self {
            Self::Waiting { sent_at } => Some(Duration::from_millis(
                u64::try_from(now.unix_millis().saturating_sub(sent_at.unix_millis()))
                    .unwrap_or_default(),
            )),
            _ => None,
        }
    }

    /// The progress once the server lists the host as `host` says at `now`, or as unlisted when
    /// `None`: a wait ends once the listing answers, or times out at the limit. `None` once the
    /// outcome no longer describes the host: an answer after the host is unavailable again, and
    /// the other outcomes after it answers.
    #[must_use]
    pub fn follow(self, host: Option<&RemoteHostSessions>, now: RemoteHostTime) -> Option<Self> {
        let answers =
            host.is_some_and(|host| matches!(host.listing, RemoteHostListing::Running(_)));
        match self {
            Self::Sending => Some(self),
            Self::Waiting { .. } if answers => Some(Self::Answered),
            Self::Waiting { .. } => Some(
                if self
                    .waited(now)
                    .is_some_and(|waited| waited >= REMOTE_HOST_WAKE_WAIT_MAX)
                {
                    Self::TimedOut
                } else {
                    self
                },
            ),
            Self::Answered => answers.then_some(self),
            Self::Refused(_) | Self::Failed | Self::TimedOut => (!answers).then_some(self),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::{RemoteHost, RemoteHostConnection};

    fn host(listing: RemoteHostListing, wake: RemoteHostWake) -> RemoteHostSessions {
        RemoteHostSessions {
            host: RemoteHost::try_new("tower".to_owned()).unwrap(),
            listing,
            connection: RemoteHostConnection::default(),
            wake,
            wakeable_hosts: Vec::new(),
        }
    }

    fn unreachable(cause: RemoteHostUnavailableCause) -> RemoteHostListing {
        RemoteHostListing::Unreachable {
            reason: "ssh: connect to host tower port 22: Connection timed out".to_owned(),
            cause,
            last_known_sessions: Vec::new(),
        }
    }

    fn running() -> RemoteHostListing {
        RemoteHostListing::Running(Vec::new())
    }

    fn at(seconds: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(seconds * 1_000)
    }

    #[test]
    fn a_wake_is_offered_for_a_host_that_does_not_answer_unless_it_is_on_with_mimux_stopped() {
        let other_network = RemoteHostWake::Refused(RemoteHostWakeRefusal::OtherNetwork);
        for cause in [
            RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostUnavailableCause::NotAnswering,
            RemoteHostUnavailableCause::NetworkUnreachable,
        ] {
            for wake in [RemoteHostWake::Ready, other_network] {
                assert_eq!(
                    host(unreachable(cause), wake).wake_offer(),
                    Some(wake),
                    "{cause:?}"
                );
            }
        }
        for listing in [
            unreachable(RemoteHostUnavailableCause::MimuxNotAnswering),
            running(),
            RemoteHostListing::Pending,
        ] {
            assert_eq!(
                host(listing.clone(), RemoteHostWake::Ready).wake_offer(),
                None,
                "{listing:?}"
            );
        }
    }

    #[test]
    fn the_waker_is_another_answering_host_that_says_it_can_wake_the_host() {
        let tower = RemoteHost::try_new("tower".to_owned()).unwrap();
        let listed = |name: &str, listing, wakeable: &[&RemoteHost]| RemoteHostSessions {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            wakeable_hosts: wakeable.iter().map(|host| (*host).clone()).collect(),
            ..host(listing, RemoteHostWake::Ready)
        };
        let asleep = || unreachable(RemoteHostUnavailableCause::AsleepOrOff);
        let hosts = [
            listed("tower", asleep(), &[]),
            listed("rig", asleep(), &[&tower]),
            listed("laptop", running(), &[]),
            listed("nas", running(), &[&tower]),
        ];
        assert_eq!(
            remote_host_waker(&hosts, &tower).map(ToString::to_string),
            Some("nas".to_owned()),
            "rig can wake tower but does not answer"
        );
        let nas = RemoteHost::try_new("nas".to_owned()).unwrap();
        assert_eq!(
            remote_host_waker(&[listed("nas", running(), &[&nas])], &nas),
            None,
            "a host does not wake itself"
        );
        assert_eq!(remote_host_waker(&hosts[..3], &tower), None);
    }

    #[test]
    fn a_wait_ends_once_the_listing_answers_or_times_out_at_the_limit() {
        let asleep = host(
            unreachable(RemoteHostUnavailableCause::AsleepOrOff),
            RemoteHostWake::Ready,
        );
        let waiting = RemoteHostWakeProgress::Sending.sent(at(100));
        assert_eq!(
            waiting,
            RemoteHostWakeProgress::Waiting { sent_at: at(100) }
        );
        assert!(waiting.is_pending());
        assert_eq!(waiting.waited(at(112)), Some(Duration::from_secs(12)));
        assert_eq!(waiting.follow(Some(&asleep), at(279)), Some(waiting));
        assert_eq!(
            waiting.follow(Some(&host(running(), RemoteHostWake::Ready)), at(140)),
            Some(RemoteHostWakeProgress::Answered)
        );
        for listed in [Some(&asleep), None] {
            assert_eq!(
                waiting.follow(listed, at(280)),
                Some(RemoteHostWakeProgress::TimedOut),
                "{listed:?}"
            );
        }
        assert_eq!(
            waiting.waited(at(90)),
            Some(Duration::ZERO),
            "a clock that went back counts no wait"
        );
    }

    #[test]
    fn a_request_settles_once_and_its_outcome_lasts_until_the_host_changes() {
        let refusal = RemoteHostWakeRefusal::OtherNetwork;
        let refused = RemoteHostWakeProgress::Sending.refused(refusal);
        assert_eq!(refused, RemoteHostWakeProgress::Refused(refusal));
        assert_eq!(
            refused.sent(at(1)),
            refused,
            "a settled request stays settled"
        );
        assert_eq!(
            RemoteHostWakeProgress::Sending.failed(),
            RemoteHostWakeProgress::Failed
        );
        assert!(!refused.is_pending());
        assert_eq!(
            RemoteHostWakeProgress::Sending.follow(None, at(500)),
            Some(RemoteHostWakeProgress::Sending),
            "the request's own deadline bounds it"
        );

        let asleep = host(
            unreachable(RemoteHostUnavailableCause::AsleepOrOff),
            RemoteHostWake::Ready,
        );
        let answering = host(running(), RemoteHostWake::Ready);
        for settled in [
            refused,
            RemoteHostWakeProgress::Failed,
            RemoteHostWakeProgress::TimedOut,
        ] {
            assert_eq!(settled.follow(Some(&asleep), at(9)), Some(settled));
            assert_eq!(settled.follow(Some(&answering), at(9)), None, "{settled:?}");
        }
        let answered = RemoteHostWakeProgress::Answered;
        assert_eq!(answered.follow(Some(&answering), at(9)), Some(answered));
        assert_eq!(
            answered.follow(Some(&asleep), at(9)),
            None,
            "a new outage starts without the last wake's outcome"
        );
        assert_eq!(answered.follow(None, at(9)), None);
    }
}
