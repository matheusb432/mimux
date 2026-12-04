//! Why a configured host refuses work while this server holds it as unavailable, and the signals
//! that tell why it does not answer.

use super::{
    RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostPowerDown, RemoteHostSessions,
    RemoteHostShutdownKind, RemoteHostSleepReason, RemoteHostTime,
};

/// What the serving box can tell about why a configured host does not answer.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum RemoteHostUnavailableCause {
    /// No signal says why; also what a server that does not classify reports.
    #[default]
    NotAnswering,
    /// The machine itself is gone from the network: asleep, off, or without power.
    AsleepOrOff,
    /// The `ssh` login ran on the machine, but its Mimux is missing, stopped, outdated, or silent.
    MimuxNotAnswering,
    /// The machine may be up, but the network between it and this box does not carry `ssh`.
    NetworkUnreachable,
    /// The host announced that it went to sleep, and has not answered since.
    WentToSleep { reason: RemoteHostSleepReason },
    /// The host announced that it was shutting down, and has not answered since.
    ShutDown { kind: RemoteHostShutdownKind },
}

/// How the latest attempt at a host failed, as `ssh` or the host's Mimux reported it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteHostFailureKind {
    /// `ssh` gave up connecting.
    ConnectTimedOut,
    NoRoute,
    /// Something at the host's address refused the connection: no `sshd` listens there, or
    /// another machine holds the address.
    ConnectionRefused,
    /// The login did not run: the `sshd` at the host's address rejected this box's key, or this
    /// box rejected a host key that may be another machine's.
    AuthenticationFailed,
    /// The host's name did not resolve.
    ResolveFailed,
    /// An established connection closed or broke.
    ConnectionLost,
    /// The host's login shell has no `mimux`.
    MimuxMissing,
    /// The host's `mimux` ran, but its server does not.
    MimuxServerStopped,
    /// The host's `mimux` does not know the command, so it predates this one.
    MimuxOutdated,
    /// `ssh` reached the host, but its Mimux sent nothing within the wait for its first answer.
    MimuxSilent,
    /// The attempt outlasted this server's own bound on it.
    DurationExceeded,
    Other,
}

/// What an attempt showed when nothing proved who answered at the host's address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NoAnswer {
    /// No attempt was made, as while Tailscale holds the machine as gone.
    Skipped,
    /// Connecting timed out or found no route.
    ConnectSilent,
    /// A connection broke, or the attempt outlasted its bound.
    LaterSilent,
    NameUnresolved,
    Unexplained,
}

impl RemoteHostFailureKind {
    /// The cause the failure names by itself, as when the login reached the host's Mimux, or what
    /// it showed otherwise.
    const fn reading(self) -> Result<NoAnswer, RemoteHostUnavailableCause> {
        match self {
            Self::MimuxMissing
            | Self::MimuxServerStopped
            | Self::MimuxOutdated
            | Self::MimuxSilent => Err(RemoteHostUnavailableCause::MimuxNotAnswering),
            // Something answered at the address, which proves neither that the machine is the
            // host's nor that its Mimux is at fault.
            Self::ConnectionRefused | Self::AuthenticationFailed => {
                Err(RemoteHostUnavailableCause::NotAnswering)
            }
            Self::ConnectTimedOut | Self::NoRoute => Ok(NoAnswer::ConnectSilent),
            Self::ConnectionLost | Self::DurationExceeded => Ok(NoAnswer::LaterSilent),
            Self::ResolveFailed => Ok(NoAnswer::NameUnresolved),
            Self::Other => Ok(NoAnswer::Unexplained),
        }
    }

    /// Whether the failure is the silence a machine that left the network leaves, which a local
    /// network probe can tell apart from network trouble.
    #[must_use]
    pub const fn silent(self) -> bool {
        matches!(
            self.reading(),
            Ok(NoAnswer::ConnectSilent | NoAnswer::LaterSilent)
        )
    }

    /// Whether something answered at the host's address: its `sshd`, even with a refusal, or its
    /// Mimux, which outdates what an earlier silence said of the machine.
    #[must_use]
    pub const fn something_answered(self) -> bool {
        self.reading().is_err()
    }

    /// Whether the attempt failed before `ssh` logged in, so the host ran nothing of it; a
    /// connection lost midway or an unexplained failure leaves what the host did unknown.
    #[must_use]
    pub const fn before_login(self) -> bool {
        matches!(
            self,
            Self::ConnectTimedOut
                | Self::NoRoute
                | Self::ConnectionRefused
                | Self::AuthenticationFailed
                | Self::ResolveFailed
        )
    }
}

/// What this box's Tailscale says about a host's machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostTailnetPeer {
    /// The coordination server holds the machine as connected, which can stay so for hours after
    /// the machine went silent; `last_handshake` is this box's last `WireGuard` handshake with it,
    /// the one time Tailscale keeps current for a machine it lists online.
    Online {
        last_handshake: Option<RemoteHostTime>,
    },
    /// The coordination server lost the machine; `last_seen` is when it last saw it, as Tailscale
    /// reports it.
    Offline { last_seen: Option<RemoteHostTime> },
}

/// What this box's Tailscale can tell about a host.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RemoteHostTailnet {
    /// Tailscale could not be read, or the host's `ssh` name is no tailnet machine.
    #[default]
    Unknown,
    /// This box is off the tailnet, which the host is on.
    ThisBoxOffline,
    Peer(RemoteHostTailnetPeer),
}

impl RemoteHostTailnet {
    /// Whether Tailscale holds the host's machine as gone, so an `ssh` attempt would only time out.
    #[must_use]
    pub const fn peer_offline(self) -> bool {
        matches!(self, Self::Peer(RemoteHostTailnetPeer::Offline { .. }))
    }

    /// Whether Tailscale lists the host's machine as online, so a ping can tell whether it still
    /// answers on the tailnet.
    #[must_use]
    pub const fn peer_online(self) -> bool {
        matches!(self, Self::Peer(RemoteHostTailnetPeer::Online { .. }))
    }

    /// Whether Tailscale's evidence holds the host's machine as gone: its coordination server lost
    /// it, or it lists it online but pings got no reply while this box's own link worked.
    #[must_use]
    pub const fn peer_gone(self, ping: Option<RemoteHostTailnetPing>) -> bool {
        match self {
            Self::Peer(RemoteHostTailnetPeer::Offline { .. }) => true,
            Self::Peer(RemoteHostTailnetPeer::Online { .. }) => {
                matches!(ping, Some(RemoteHostTailnetPing::NoReply))
            }
            Self::Unknown | Self::ThisBoxOffline => false,
        }
    }

    /// When Tailscale last saw the host's machine, while its evidence holds the machine as gone,
    /// as [`Self::peer_gone`] decides with `ping`.
    #[must_use]
    pub const fn gone_since(self, ping: Option<RemoteHostTailnetPing>) -> Option<RemoteHostTime> {
        match self {
            Self::Peer(
                RemoteHostTailnetPeer::Offline { last_seen: since }
                | RemoteHostTailnetPeer::Online {
                    last_handshake: since,
                },
            ) if self.peer_gone(ping) => since,
            Self::Peer(_) | Self::Unknown | Self::ThisBoxOffline => None,
        }
    }
}

/// Whether the host's machine answered a ping this box's Tailscale sent it over the tailnet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostTailnetPing {
    Answered,
    /// Neither this ping nor the one a spacing before it got a reply, and Tailscale's status, read
    /// after each, showed this box online with no warning about its own connectivity.
    NoReply,
    /// No reply came, without that evidence that the silence is the machine's rather than this
    /// box's own network's, so it tells nothing.
    NoReplyUnconfirmed,
}

/// Whether the host's machine answered a direct connection on the local network.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostLanProbe {
    /// It accepted or refused the connection, so it is up.
    Answered,
    /// Nothing came back within the probe's wait.
    Silent,
}

/// What the serving box observed of a host that did not answer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RemoteHostSignals {
    /// How the latest attempt failed, or `None` when none was made, as while Tailscale holds the
    /// machine as gone.
    pub failure: Option<RemoteHostFailureKind>,
    pub tailnet: RemoteHostTailnet,
    /// `None` without a known local address for the host, or a probe within its spacing. The
    /// address is the one Tailscale reports for the machine, so a probe counts only while
    /// Tailscale reports the machine.
    pub lan: Option<RemoteHostLanProbe>,
    /// What the host announced last, while it has not answered since.
    pub announced: Option<RemoteHostPowerDown>,
    /// `None` when no ping ran, as while Tailscale does not list the machine online, or it
    /// failed to run.
    pub tailnet_ping: Option<RemoteHostTailnetPing>,
}

impl RemoteHostSignals {
    /// When Tailscale last saw the host's machine, while its evidence holds the machine as gone.
    #[must_use]
    pub const fn tailnet_gone_since(self) -> Option<RemoteHostTime> {
        self.tailnet.gone_since(self.tailnet_ping)
    }
}

impl RemoteHostUnavailableCause {
    /// Whether the host itself announced this cause, rather than this box inferring it.
    #[must_use]
    pub const fn is_announced(self) -> bool {
        matches!(self, Self::WentToSleep { .. } | Self::ShutDown { .. })
    }

    /// Whether the host is away: asleep or off by this box's evidence, or by its own announcement
    /// that it went to sleep or shut down. Every other cause may be network or Mimux trouble.
    #[must_use]
    pub const fn is_away(self) -> bool {
        matches!(
            self,
            Self::AsleepOrOff | Self::WentToSleep { .. } | Self::ShutDown { .. }
        )
    }

    /// Decides why a host does not answer from what the serving box observed, giving each cause
    /// only when a signal points at it. What the host announced decides, unless something
    /// answered since: its address refused or answered `ssh`, its Mimux ran, or it answered on the
    /// local network or a Tailscale ping. A machine Tailscale lists online that does not answer
    /// pings while this box's own link works counts as one it holds as gone; a ping without that
    /// evidence counts as none.
    #[must_use]
    pub const fn classify(signals: RemoteHostSignals) -> Self {
        let RemoteHostSignals {
            failure,
            tailnet,
            lan,
            announced,
            tailnet_ping,
        } = signals;
        if let Some(announced) = announced {
            let machine_answered = matches!(lan, Some(RemoteHostLanProbe::Answered))
                || matches!(tailnet_ping, Some(RemoteHostTailnetPing::Answered))
                || matches!(failure, Some(failure) if failure.reading().is_err());
            if !machine_answered {
                return announced.cause();
            }
        }
        let no_answer = match failure {
            Some(failure) => match failure.reading() {
                Ok(no_answer) => no_answer,
                Err(cause) => return cause,
            },
            None => NoAnswer::Skipped,
        };
        match tailnet {
            RemoteHostTailnet::ThisBoxOffline => Self::NetworkUnreachable,
            RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Offline { .. }) => Self::gone(lan),
            RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Online { .. })
                if matches!(tailnet_ping, Some(RemoteHostTailnetPing::NoReply)) =>
            {
                Self::gone(lan)
            }
            RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Online { .. }) => match (no_answer, lan)
            {
                // A machine that answered the ping is up, wherever it is.
                (
                    NoAnswer::Skipped | NoAnswer::ConnectSilent | NoAnswer::LaterSilent,
                    Some(RemoteHostLanProbe::Silent),
                ) if !matches!(tailnet_ping, Some(RemoteHostTailnetPing::Answered)) => {
                    Self::AsleepOrOff
                }
                (NoAnswer::ConnectSilent | NoAnswer::NameUnresolved, _) => Self::NetworkUnreachable,
                (NoAnswer::Skipped | NoAnswer::LaterSilent | NoAnswer::Unexplained, _) => {
                    Self::NotAnswering
                }
            },
            RemoteHostTailnet::Unknown => match no_answer {
                NoAnswer::NameUnresolved => Self::NetworkUnreachable,
                NoAnswer::Skipped
                | NoAnswer::ConnectSilent
                | NoAnswer::LaterSilent
                | NoAnswer::Unexplained => Self::NotAnswering,
            },
        }
    }
}

impl RemoteHostUnavailableCause {
    /// The cause for a machine Tailscale's evidence holds as gone: asleep or off, unless it
    /// answers on the local network, which leaves the tailnet at fault.
    const fn gone(lan: Option<RemoteHostLanProbe>) -> Self {
        match lan {
            Some(RemoteHostLanProbe::Answered) => Self::NetworkUnreachable,
            Some(RemoteHostLanProbe::Silent) | None => Self::AsleepOrOff,
        }
    }
}

/// A configured host this server holds as unavailable: work there, such as attaching, creating or
/// deleting sessions, forwarded requests, and uploads, is refused with this value instead of
/// waiting out a connection attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostUnavailable {
    host: RemoteHost,
    reason: String,
    cause: RemoteHostUnavailableCause,
    connection: RemoteHostConnection,
}

impl RemoteHostUnavailable {
    /// The host with the diagnostic its latest attempt gave, why it does not answer, and its
    /// contact history.
    #[must_use]
    pub const fn new(
        host: RemoteHost,
        reason: String,
        cause: RemoteHostUnavailableCause,
        connection: RemoteHostConnection,
    ) -> Self {
        Self {
            host,
            reason,
            cause,
            connection,
        }
    }

    #[must_use]
    pub const fn host(&self) -> &RemoteHost {
        &self.host
    }

    /// The diagnostic text of the attempt that failed, for logs and details rather than headlines.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    #[must_use]
    pub const fn cause(&self) -> RemoteHostUnavailableCause {
        self.cause
    }

    #[must_use]
    pub const fn connection(&self) -> RemoteHostConnection {
        self.connection
    }

    /// When this server last reached the host, or `None` when it never has.
    #[must_use]
    pub const fn last_reached(&self) -> Option<RemoteHostTime> {
        self.connection.last_answered()
    }

    /// The best estimate of when the host stopped answering, or `None` without one.
    #[must_use]
    pub const fn since(&self) -> Option<RemoteHostTime> {
        self.connection.unavailable_since()
    }
}

impl RemoteHostUnavailable {
    /// Whether `current` shows this refusal's host answering after it refused: listed as running
    /// with an answer later than the outage's first failure, or, for a host never reached before,
    /// with any answer. A listing published before the refusal never shows that, so a client may
    /// try again on it without repeating a refusal.
    #[must_use]
    pub fn answered_in(&self, current: &RemoteHostSessions) -> bool {
        current.host == self.host
            && matches!(current.listing, RemoteHostListing::Running(_))
            && current.connection.last_answered().is_some_and(|answered| {
                self.connection
                    .disconnected_since()
                    .is_none_or(|failed| answered > failed)
            })
    }
}

/// Evidence that a configured host this server holds as unavailable may answer again, which has
/// its watcher try it now and start its backoff again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostSignOfLife {
    /// A terminal on the host opened through its own Mimux.
    TerminalOpened,
    /// Another operation on the host, such as creating a session or forwarding a request, went
    /// through its own Mimux.
    RemoteOperationSucceeded,
    /// Tailscale turned from holding the host's machine as gone to reporting it online.
    TailnetOnline,
    /// The host's Mimux announced its store to this box's replication after a failed or ended
    /// stream.
    ReplicationReconnected,
    /// The host's Mimux announced that the host woke.
    PowerAnnouncedAwake,
    /// This box resumed from sleep, so what it held about every host may be stale.
    ThisBoxWoke,
}

impl RemoteHostSignOfLife {
    /// Whether the host's own Mimux answered, which dates its last answer; Tailscale vouches only
    /// for the machine.
    #[must_use]
    pub const fn proves_answer(self) -> bool {
        match self {
            Self::TerminalOpened
            | Self::RemoteOperationSucceeded
            | Self::ReplicationReconnected
            | Self::PowerAnnouncedAwake => true,
            Self::TailnetOnline | Self::ThisBoxWoke => false,
        }
    }

    /// Whether the sign has the host tried at once, without waiting out the spacing that signs
    /// which brought no answer stretched: the host's own Mimux announced it is back.
    #[must_use]
    pub const fn acts_at_once(self) -> bool {
        match self {
            Self::PowerAnnouncedAwake => true,
            Self::TerminalOpened
            | Self::RemoteOperationSucceeded
            | Self::ReplicationReconnected
            | Self::TailnetOnline
            | Self::ThisBoxWoke => false,
        }
    }
}

impl RemoteHostListing {
    /// Whether this listing shows the host answering again after `previous` held it as not
    /// answering.
    #[must_use]
    pub const fn answers_again_after(&self, previous: &Self) -> bool {
        matches!(previous, Self::Unreachable { .. }) && matches!(self, Self::Running(_))
    }
}

impl RemoteHostSessions {
    /// The refusal an attachment or a session creation on this host receives, which only an
    /// unreachable listing gives: a pending host has not been tried, and a running one answers.
    #[must_use]
    pub fn unavailable(&self) -> Option<RemoteHostUnavailable> {
        match &self.listing {
            RemoteHostListing::Unreachable { reason, cause, .. } => {
                Some(RemoteHostUnavailable::new(
                    self.host.clone(),
                    reason.clone(),
                    *cause,
                    self.connection,
                ))
            }
            RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionName;

    fn sessions(listing: RemoteHostListing) -> RemoteHostSessions {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(RemoteHostTime::from_unix_millis(1_000));
        connection.observe_failure(RemoteHostTime::from_unix_millis(2_000));
        RemoteHostSessions {
            host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
            listing,
            connection,
            wake: crate::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    #[test]
    fn only_a_host_asleep_or_off_or_announced_down_is_away() {
        use RemoteHostUnavailableCause::{
            AsleepOrOff, MimuxNotAnswering, NetworkUnreachable, NotAnswering, ShutDown, WentToSleep,
        };
        for away in [
            AsleepOrOff,
            WentToSleep {
                reason: RemoteHostSleepReason::LidClosed,
            },
            ShutDown {
                kind: RemoteHostShutdownKind::Reboot,
            },
        ] {
            assert!(away.is_away(), "{away:?}");
        }
        for answering_soon in [NotAnswering, MimuxNotAnswering, NetworkUnreachable] {
            assert!(!answering_soon.is_away(), "{answering_soon:?}");
        }
    }

    #[test]
    fn only_an_unreachable_host_refuses_with_its_name_reason_cause_and_last_contact() {
        let unreachable = sessions(RemoteHostListing::Unreachable {
            reason: "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            cause: RemoteHostUnavailableCause::AsleepOrOff,
            last_known_sessions: vec![SessionName::try_new("alpha".to_owned()).unwrap()],
        });
        let refusal = unreachable.unavailable().unwrap();
        assert_eq!(refusal.host().as_ref(), "notebook");
        assert_eq!(
            refusal.reason(),
            "ssh: connect to host notebook port 22: Connection timed out"
        );
        assert_eq!(refusal.cause(), RemoteHostUnavailableCause::AsleepOrOff);
        assert_eq!(refusal.connection(), unreachable.connection);
        assert_eq!(
            refusal.last_reached(),
            Some(RemoteHostTime::from_unix_millis(1_000))
        );

        assert_eq!(sessions(RemoteHostListing::Pending).unavailable(), None);
        assert_eq!(
            sessions(RemoteHostListing::Running(Vec::new())).unavailable(),
            None
        );
    }

    #[test]
    fn a_refused_host_answers_only_in_a_listing_newer_than_its_outage() {
        let host = RemoteHost::try_new("notebook".to_owned()).unwrap();
        let refusal = sessions(RemoteHostListing::Unreachable {
            reason: "timed out".to_owned(),
            cause: RemoteHostUnavailableCause::NotAnswering,
            last_known_sessions: Vec::new(),
        })
        .unavailable()
        .unwrap();
        let listed = |listing, answered_at: Option<i64>| {
            let mut connection = RemoteHostConnection::default();
            if let Some(answered_at) = answered_at {
                connection.observe_success(RemoteHostTime::from_unix_millis(answered_at));
            }
            RemoteHostSessions {
                host: host.clone(),
                listing,
                connection,
                wake: crate::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            }
        };
        let running = || RemoteHostListing::Running(Vec::new());
        assert!(refusal.answered_in(&listed(running(), Some(2_001))));
        assert!(
            !refusal.answered_in(&listed(running(), Some(2_000))),
            "an answer no later than the first failure may predate the refusal"
        );
        assert!(
            !refusal.answered_in(&listed(running(), Some(1_000))),
            "a listing from before the outage says nothing of the host since"
        );
        assert!(!refusal.answered_in(&listed(RemoteHostListing::Pending, Some(3_000))));
        let elsewhere = RemoteHostSessions {
            host: RemoteHost::try_new("tower".to_owned()).unwrap(),
            ..listed(running(), Some(3_000))
        };
        assert!(!refusal.answered_in(&elsewhere));

        let never_reached = RemoteHostUnavailable::new(
            host.clone(),
            "timed out".to_owned(),
            RemoteHostUnavailableCause::NotAnswering,
            RemoteHostConnection::default(),
        );
        assert!(never_reached.answered_in(&listed(running(), Some(5))));
        assert!(!never_reached.answered_in(&listed(running(), None)));
    }

    #[test]
    fn a_host_answers_again_only_when_a_listing_follows_one_that_held_it_unreachable() {
        let running = RemoteHostListing::Running(Vec::new());
        let unreachable = RemoteHostListing::Unreachable {
            reason: "timed out".to_owned(),
            cause: RemoteHostUnavailableCause::AsleepOrOff,
            last_known_sessions: Vec::new(),
        };
        assert!(running.answers_again_after(&unreachable));
        assert!(!running.answers_again_after(&RemoteHostListing::Pending));
        assert!(!running.answers_again_after(&running));
        assert!(!unreachable.answers_again_after(&running));
        assert!(!unreachable.answers_again_after(&unreachable));
    }

    #[test]
    fn only_the_hosts_own_mimux_answering_dates_its_last_answer() {
        assert!(RemoteHostSignOfLife::TerminalOpened.proves_answer());
        assert!(RemoteHostSignOfLife::RemoteOperationSucceeded.proves_answer());
        assert!(RemoteHostSignOfLife::ReplicationReconnected.proves_answer());
        assert!(RemoteHostSignOfLife::PowerAnnouncedAwake.proves_answer());
        assert!(!RemoteHostSignOfLife::TailnetOnline.proves_answer());
        assert!(!RemoteHostSignOfLife::ThisBoxWoke.proves_answer());
    }

    #[test]
    fn only_a_wake_the_host_announced_is_tried_at_once() {
        assert!(RemoteHostSignOfLife::PowerAnnouncedAwake.acts_at_once());
        for sign in [
            RemoteHostSignOfLife::TerminalOpened,
            RemoteHostSignOfLife::RemoteOperationSucceeded,
            RemoteHostSignOfLife::ReplicationReconnected,
            RemoteHostSignOfLife::TailnetOnline,
            RemoteHostSignOfLife::ThisBoxWoke,
        ] {
            assert!(!sign.acts_at_once(), "{sign:?}");
        }
    }

    #[test]
    fn only_a_failure_to_connect_or_log_in_shows_the_host_ran_nothing() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionLost, ConnectionRefused,
            DurationExceeded, MimuxMissing, MimuxOutdated, MimuxServerStopped, MimuxSilent,
            NoRoute, Other, ResolveFailed,
        };
        for failure in [
            ConnectTimedOut,
            NoRoute,
            ConnectionRefused,
            AuthenticationFailed,
            ResolveFailed,
        ] {
            assert!(failure.before_login(), "{failure:?}");
        }
        for failure in [
            ConnectionLost,
            MimuxMissing,
            MimuxServerStopped,
            MimuxOutdated,
            MimuxSilent,
            DurationExceeded,
            Other,
        ] {
            assert!(!failure.before_login(), "{failure:?}");
        }
    }

    #[test]
    fn an_announcement_outranks_inference_until_the_machine_answers() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionRefused, MimuxServerStopped,
            ResolveFailed,
        };
        use RemoteHostLanProbe::{Answered, Silent};
        use RemoteHostUnavailableCause::{MimuxNotAnswering, NetworkUnreachable, NotAnswering};

        let idle = RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle);
        let went_to_sleep = RemoteHostUnavailableCause::WentToSleep {
            reason: RemoteHostSleepReason::Idle,
        };
        let announced = |failure, tailnet, lan| {
            RemoteHostUnavailableCause::classify(RemoteHostSignals {
                failure,
                tailnet,
                lan,
                announced: Some(idle),
                tailnet_ping: None,
            })
        };
        for (failure, tailnet, lan) in [
            (None, OFFLINE, None),
            (Some(ConnectTimedOut), ONLINE, Some(Silent)),
            (Some(ConnectTimedOut), ONLINE, None),
            (Some(ResolveFailed), UNKNOWN, None),
            (None, THIS_BOX_OFFLINE, None),
        ] {
            assert_eq!(
                announced(failure, tailnet, lan),
                went_to_sleep,
                "{failure:?} {tailnet:?} {lan:?}"
            );
        }
        assert_eq!(
            announced(Some(MimuxServerStopped), ONLINE, None),
            MimuxNotAnswering,
            "a login that ran shows the machine is up"
        );
        for refusal in [ConnectionRefused, AuthenticationFailed] {
            assert_eq!(
                announced(Some(refusal), UNKNOWN, None),
                NotAnswering,
                "{refusal:?} is an answer from the host's address"
            );
        }
        assert_eq!(
            announced(Some(ConnectTimedOut), OFFLINE, Some(Answered)),
            NetworkUnreachable,
            "a machine that answers at home is up"
        );
        assert_eq!(
            announced(None, UNKNOWN, Some(Answered)),
            NotAnswering,
            "without the announcement, a probe alone names nothing"
        );
        assert_eq!(
            RemoteHostUnavailableCause::classify(RemoteHostSignals {
                failure: None,
                tailnet: UNKNOWN,
                lan: None,
                announced: Some(RemoteHostPowerDown::Shutdown(
                    RemoteHostShutdownKind::Reboot
                )),
                tailnet_ping: None,
            }),
            RemoteHostUnavailableCause::ShutDown {
                kind: RemoteHostShutdownKind::Reboot
            }
        );
    }

    fn classified(
        cases: impl IntoIterator<
            Item = (
                Option<RemoteHostFailureKind>,
                RemoteHostTailnet,
                Option<RemoteHostLanProbe>,
                RemoteHostUnavailableCause,
            ),
        >,
    ) {
        pinged(
            cases
                .into_iter()
                .map(|(failure, tailnet, lan, expected)| (failure, tailnet, lan, None, expected)),
        );
    }

    fn pinged(
        cases: impl IntoIterator<
            Item = (
                Option<RemoteHostFailureKind>,
                RemoteHostTailnet,
                Option<RemoteHostLanProbe>,
                Option<RemoteHostTailnetPing>,
                RemoteHostUnavailableCause,
            ),
        >,
    ) {
        for (failure, tailnet, lan, tailnet_ping, expected) in cases {
            let signals = RemoteHostSignals {
                failure,
                tailnet,
                lan,
                announced: None,
                tailnet_ping,
            };
            assert_eq!(
                RemoteHostUnavailableCause::classify(signals),
                expected,
                "{signals:?}"
            );
        }
    }

    const ONLINE: RemoteHostTailnet = RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Online {
        last_handshake: None,
    });
    const OFFLINE: RemoteHostTailnet =
        RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Offline { last_seen: None });
    const UNKNOWN: RemoteHostTailnet = RemoteHostTailnet::Unknown;
    const THIS_BOX_OFFLINE: RemoteHostTailnet = RemoteHostTailnet::ThisBoxOffline;

    #[test]
    fn tailscale_names_the_cause_it_points_at_unless_the_host_proved_otherwise() {
        use RemoteHostFailureKind::{ConnectTimedOut, MimuxServerStopped, ResolveFailed};
        use RemoteHostLanProbe::{Answered, Silent};
        use RemoteHostUnavailableCause::{AsleepOrOff, MimuxNotAnswering, NetworkUnreachable};

        classified([
            (
                Some(ConnectTimedOut),
                THIS_BOX_OFFLINE,
                None,
                NetworkUnreachable,
            ),
            (None, THIS_BOX_OFFLINE, None, NetworkUnreachable),
            (
                Some(MimuxServerStopped),
                THIS_BOX_OFFLINE,
                None,
                MimuxNotAnswering,
            ),
            (None, OFFLINE, None, AsleepOrOff),
            (Some(ConnectTimedOut), OFFLINE, Some(Silent), AsleepOrOff),
            (Some(ResolveFailed), OFFLINE, None, AsleepOrOff),
            (None, OFFLINE, Some(Answered), NetworkUnreachable),
            (Some(MimuxServerStopped), OFFLINE, None, MimuxNotAnswering),
        ]);
    }

    #[test]
    fn a_silent_local_network_names_the_machine_asleep_only_while_tailscale_reports_it() {
        use RemoteHostFailureKind::{
            ConnectTimedOut, ConnectionLost, DurationExceeded, NoRoute, Other,
        };
        use RemoteHostLanProbe::{Answered, Silent};
        use RemoteHostUnavailableCause::{AsleepOrOff, NotAnswering};

        classified([
            (Some(ConnectTimedOut), ONLINE, Some(Silent), AsleepOrOff),
            (Some(NoRoute), ONLINE, Some(Silent), AsleepOrOff),
            (Some(DurationExceeded), ONLINE, Some(Silent), AsleepOrOff),
            (Some(ConnectionLost), ONLINE, Some(Silent), AsleepOrOff),
            (Some(Other), ONLINE, Some(Silent), NotAnswering),
            // Without Tailscale's word, the probed address may be one the machine has left.
            (Some(NoRoute), UNKNOWN, Some(Silent), NotAnswering),
            (Some(DurationExceeded), UNKNOWN, Some(Silent), NotAnswering),
            (Some(ConnectTimedOut), UNKNOWN, Some(Answered), NotAnswering),
        ]);
    }

    #[test]
    fn how_ssh_failed_names_the_cause_it_points_at() {
        use RemoteHostFailureKind::{
            ConnectTimedOut, ConnectionLost, DurationExceeded, MimuxMissing, MimuxOutdated,
            MimuxServerStopped, MimuxSilent, NoRoute, ResolveFailed,
        };
        use RemoteHostLanProbe::{Answered, Silent};
        use RemoteHostUnavailableCause::{MimuxNotAnswering, NetworkUnreachable, NotAnswering};

        classified([
            (Some(MimuxMissing), UNKNOWN, None, MimuxNotAnswering),
            (Some(MimuxServerStopped), UNKNOWN, None, MimuxNotAnswering),
            (Some(MimuxOutdated), UNKNOWN, None, MimuxNotAnswering),
            (Some(MimuxSilent), ONLINE, Some(Silent), MimuxNotAnswering),
            (Some(ConnectTimedOut), ONLINE, None, NetworkUnreachable),
            (Some(NoRoute), ONLINE, None, NetworkUnreachable),
            (
                Some(ConnectTimedOut),
                ONLINE,
                Some(Answered),
                NetworkUnreachable,
            ),
            (Some(ResolveFailed), UNKNOWN, None, NetworkUnreachable),
            (
                Some(ResolveFailed),
                ONLINE,
                Some(Silent),
                NetworkUnreachable,
            ),
            (Some(ConnectTimedOut), UNKNOWN, None, NotAnswering),
            (Some(DurationExceeded), ONLINE, None, NotAnswering),
            (Some(ConnectionLost), ONLINE, None, NotAnswering),
            (None, UNKNOWN, None, NotAnswering),
        ]);
    }

    #[test]
    fn a_refused_connection_or_login_proves_nothing_about_the_hosts_mimux() {
        use RemoteHostFailureKind::{AuthenticationFailed, ConnectionRefused};
        use RemoteHostLanProbe::Answered;
        use RemoteHostUnavailableCause::NotAnswering;

        for tailnet in [ONLINE, OFFLINE, UNKNOWN, THIS_BOX_OFFLINE] {
            classified([
                (Some(ConnectionRefused), tailnet, None, NotAnswering),
                (
                    Some(AuthenticationFailed),
                    tailnet,
                    Some(Answered),
                    NotAnswering,
                ),
            ]);
        }
    }
    #[test]
    fn a_machine_tailscale_lists_online_that_does_not_answer_a_ping_is_gone_as_if_offline() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionLost, ConnectionRefused,
            DurationExceeded, MimuxServerStopped, NoRoute,
        };
        use RemoteHostLanProbe::{Answered, Silent};
        use RemoteHostTailnetPing::NoReply;
        use RemoteHostUnavailableCause::{
            AsleepOrOff, MimuxNotAnswering, NetworkUnreachable, NotAnswering,
        };

        pinged([
            (
                Some(ConnectTimedOut),
                ONLINE,
                None,
                Some(NoReply),
                AsleepOrOff,
            ),
            (Some(NoRoute), ONLINE, None, Some(NoReply), AsleepOrOff),
            (
                Some(ConnectionLost),
                ONLINE,
                None,
                Some(NoReply),
                AsleepOrOff,
            ),
            (
                Some(DurationExceeded),
                ONLINE,
                None,
                Some(NoReply),
                AsleepOrOff,
            ),
            (
                Some(ConnectTimedOut),
                ONLINE,
                Some(Silent),
                Some(NoReply),
                AsleepOrOff,
            ),
            // Held without `ssh` on the ping's word.
            (None, ONLINE, None, Some(NoReply), AsleepOrOff),
            (
                Some(ConnectTimedOut),
                ONLINE,
                Some(Answered),
                Some(NoReply),
                NetworkUnreachable,
            ),
            (
                Some(MimuxServerStopped),
                ONLINE,
                None,
                Some(NoReply),
                MimuxNotAnswering,
            ),
            (
                Some(ConnectionRefused),
                ONLINE,
                None,
                Some(NoReply),
                NotAnswering,
            ),
            (
                Some(AuthenticationFailed),
                ONLINE,
                None,
                Some(NoReply),
                NotAnswering,
            ),
            // A ping counts only while Tailscale lists the machine online.
            (
                Some(ConnectTimedOut),
                UNKNOWN,
                None,
                Some(NoReply),
                NotAnswering,
            ),
            (
                Some(ConnectTimedOut),
                THIS_BOX_OFFLINE,
                None,
                Some(NoReply),
                NetworkUnreachable,
            ),
        ]);
    }

    #[test]
    fn a_ping_unanswered_without_proof_of_this_boxs_own_link_reads_as_no_ping_at_all() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionLost, ConnectionRefused,
            DurationExceeded, MimuxServerStopped, NoRoute, Other, ResolveFailed,
        };
        let failures = [
            None,
            Some(ConnectTimedOut),
            Some(NoRoute),
            Some(ConnectionLost),
            Some(DurationExceeded),
            Some(ConnectionRefused),
            Some(AuthenticationFailed),
            Some(MimuxServerStopped),
            Some(ResolveFailed),
            Some(Other),
        ];
        let lans = [
            None,
            Some(RemoteHostLanProbe::Silent),
            Some(RemoteHostLanProbe::Answered),
        ];
        let announcements = [
            None,
            Some(RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle)),
        ];
        let mut cases = vec![RemoteHostSignals::default()];
        cases = cases
            .into_iter()
            .flat_map(|case| failures.map(|failure| RemoteHostSignals { failure, ..case }))
            .collect();
        cases = cases
            .into_iter()
            .flat_map(|case| {
                [ONLINE, OFFLINE, UNKNOWN, THIS_BOX_OFFLINE]
                    .map(|tailnet| RemoteHostSignals { tailnet, ..case })
            })
            .collect();
        cases = cases
            .into_iter()
            .flat_map(|case| lans.map(|lan| RemoteHostSignals { lan, ..case }))
            .collect();
        cases = cases
            .into_iter()
            .flat_map(|case| announcements.map(|announced| RemoteHostSignals { announced, ..case }))
            .collect();
        for without_ping in cases {
            let unconfirmed = RemoteHostSignals {
                tailnet_ping: Some(RemoteHostTailnetPing::NoReplyUnconfirmed),
                ..without_ping
            };
            assert_eq!(
                RemoteHostUnavailableCause::classify(unconfirmed),
                RemoteHostUnavailableCause::classify(without_ping),
                "{unconfirmed:?}"
            );
            assert_eq!(unconfirmed.tailnet_gone_since(), None, "{unconfirmed:?}");
        }
    }

    #[test]
    fn only_a_failure_in_which_something_answered_at_the_address_says_so() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionLost, ConnectionRefused,
            DurationExceeded, MimuxMissing, MimuxOutdated, MimuxServerStopped, MimuxSilent,
            NoRoute, Other, ResolveFailed,
        };
        for failure in [
            ConnectionRefused,
            AuthenticationFailed,
            MimuxMissing,
            MimuxServerStopped,
            MimuxOutdated,
            MimuxSilent,
        ] {
            assert!(failure.something_answered(), "{failure:?}");
        }
        for failure in [
            ConnectTimedOut,
            NoRoute,
            ConnectionLost,
            DurationExceeded,
            ResolveFailed,
            Other,
        ] {
            assert!(!failure.something_answered(), "{failure:?}");
        }
    }

    #[test]
    fn a_machine_that_answers_a_ping_is_up_so_only_the_online_rules_apply() {
        use RemoteHostFailureKind::{ConnectTimedOut, ConnectionLost, NoRoute};
        use RemoteHostLanProbe::Silent;
        use RemoteHostTailnetPing::Answered;
        use RemoteHostUnavailableCause::{NetworkUnreachable, NotAnswering};

        pinged([
            (
                Some(ConnectTimedOut),
                ONLINE,
                None,
                Some(Answered),
                NetworkUnreachable,
            ),
            (
                Some(NoRoute),
                ONLINE,
                None,
                Some(Answered),
                NetworkUnreachable,
            ),
            (
                Some(ConnectionLost),
                ONLINE,
                None,
                Some(Answered),
                NotAnswering,
            ),
            (
                Some(ConnectTimedOut),
                ONLINE,
                Some(Silent),
                Some(Answered),
                NetworkUnreachable,
            ),
            (
                Some(ConnectionLost),
                ONLINE,
                Some(Silent),
                Some(Answered),
                NotAnswering,
            ),
        ]);
    }

    #[test]
    fn an_announcement_holds_against_a_silent_ping_and_ends_on_a_reply() {
        let idle = RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle);
        let announced = |tailnet_ping| {
            RemoteHostUnavailableCause::classify(RemoteHostSignals {
                failure: Some(RemoteHostFailureKind::ConnectTimedOut),
                tailnet: ONLINE,
                lan: None,
                announced: Some(idle),
                tailnet_ping,
            })
        };
        assert_eq!(
            announced(Some(RemoteHostTailnetPing::NoReply)),
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::Idle
            }
        );
        assert_eq!(
            announced(Some(RemoteHostTailnetPing::Answered)),
            RemoteHostUnavailableCause::NetworkUnreachable,
            "a machine that answers on the tailnet is awake"
        );
    }

    #[test]
    fn tailscale_dates_a_machine_gone_by_its_flag_or_by_a_silent_ping() {
        use RemoteHostTailnetPing::{Answered, NoReply};

        let seen = Some(RemoteHostTime::from_unix_millis(5_000));
        let offline = RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Offline { last_seen: seen });
        let online = RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Online {
            last_handshake: seen,
        });
        let gone_since = |tailnet, tailnet_ping| {
            RemoteHostSignals {
                tailnet,
                tailnet_ping,
                ..RemoteHostSignals::default()
            }
            .tailnet_gone_since()
        };
        assert_eq!(gone_since(offline, None), seen);
        assert_eq!(gone_since(online, Some(NoReply)), seen);
        assert_eq!(
            gone_since(online, Some(Answered)),
            None,
            "a machine that answers is not gone"
        );
        assert_eq!(gone_since(online, None), None);
        assert_eq!(gone_since(UNKNOWN, Some(NoReply)), None);
    }
}
