//! Hosts reached over SSH and the sessions identified by the host that runs them.

use std::fmt::{self, Display, Formatter};

pub use mimux_replica_models::{MachineName, RemoteHost, RemoteHostError};
use thiserror::Error;

use super::{SessionCompanion, SessionName};
use crate::sleep_hold::SleepHolds;

mod power;
mod unavailability;
mod wake;
mod wake_progress;

pub use power::{
    RemoteHostPowerChange, RemoteHostPowerChangeKind, RemoteHostPowerDown, RemoteHostShutdownKind,
    RemoteHostSleepReason, RemoteHostSleepRecord, RemoteHostSleepRecordError,
};
pub use unavailability::{
    RemoteHostFailureKind, RemoteHostLanProbe, RemoteHostSignOfLife, RemoteHostSignals,
    RemoteHostTailnet, RemoteHostTailnetPeer, RemoteHostTailnetPing, RemoteHostUnavailable,
    RemoteHostUnavailableCause,
};
pub use wake::{
    LocalNetwork, NetworkInterfaceName, NetworkInterfaceNameError, RemoteHostWake,
    RemoteHostWakeRefusal, RemoteHostWakeTarget, RemoteHostWakeTargets, RemoteHostWakeTargetsError,
};
pub use wake_progress::{
    REMOTE_HOST_WAKE_CHECK_INTERVAL, REMOTE_HOST_WAKE_DURATION_USUAL, REMOTE_HOST_WAKE_WAIT_MAX,
    RemoteHostWakeProgress, remote_host_waker,
};

/// A multiplexer session together with the host that runs it; no host means this machine.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct HostSession {
    host: Option<RemoteHost>,
    name: SessionName,
}

impl HostSession {
    #[must_use]
    pub const fn local(name: SessionName) -> Self {
        Self { host: None, name }
    }

    #[must_use]
    pub const fn remote(host: RemoteHost, name: SessionName) -> Self {
        Self {
            host: Some(host),
            name,
        }
    }

    #[must_use]
    pub const fn host(&self) -> Option<&RemoteHost> {
        self.host.as_ref()
    }

    #[must_use]
    pub const fn name(&self) -> &SessionName {
        &self.name
    }

    /// The machine that runs the session when `local` names this machine: its host, or `local`.
    #[must_use]
    pub fn machine<'a>(&'a self, local: &'a MachineName) -> &'a RemoteHost {
        self.host.as_ref().unwrap_or(local.as_remote_host())
    }

    /// The session `machine` runs, with no host when `machine` is `local`, this machine.
    #[must_use]
    pub fn on_machine(machine: RemoteHost, name: SessionName, local: &MachineName) -> Self {
        if &machine == local.as_remote_host() {
            Self::local(name)
        } else {
            Self::remote(machine, name)
        }
    }

    /// Encodes the session as `name`, or `host:name` for another host; neither contains `:`.
    #[must_use]
    pub fn key(&self) -> String {
        match &self.host {
            Some(host) => format!("{host}:{}", self.name),
            None => self.name.to_string(),
        }
    }

    /// The session's `companion` on the same host, or none when the session is itself in the
    /// companion namespace.
    #[must_use]
    pub fn companion(&self, companion: SessionCompanion) -> Option<Self> {
        Some(Self {
            host: self.host.clone(),
            name: companion.name_for(&self.name)?,
        })
    }

    /// The session on the same host that this companion accompanies, or none when it is no
    /// companion.
    #[must_use]
    pub fn companion_base(&self) -> Option<Self> {
        Some(Self {
            host: self.host.clone(),
            name: SessionCompanion::parse(&self.name)?.1,
        })
    }

    /// Decodes a [`Self::key`].
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key.split_once(':') {
            Some((host, name)) => Self::remote(
                RemoteHost::try_new(host.to_owned()).ok()?,
                SessionName::try_new(name.to_owned()).ok()?,
            ),
            None => Self::local(SessionName::try_new(key.to_owned()).ok()?),
        })
    }
}

/// The machine a client's calls reach, which a host left out of its answers and requests names,
/// or unknown until that machine names itself. A client that calls whichever of several machines
/// answers names sessions absolutely and converts at its boundary with this.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct GatewayMachine(Option<MachineName>);

impl GatewayMachine {
    #[must_use]
    pub const fn new(machine: Option<MachineName>) -> Self {
        Self(machine)
    }

    #[must_use]
    pub const fn name(&self) -> Option<&MachineName> {
        self.0.as_ref()
    }

    /// The machine as the host a session on it names, or no host while it is unknown.
    #[must_use]
    pub fn host(&self) -> Option<&RemoteHost> {
        self.0.as_ref().map(MachineName::as_remote_host)
    }

    /// Whether a session on `host`, as an answer or a model names it, runs on this machine.
    #[must_use]
    pub fn runs(&self, host: Option<&RemoteHost>) -> bool {
        host.is_none() || host == self.host()
    }

    /// The host an answer's `host` names: this machine where it names none.
    #[must_use]
    pub fn absolute_host(&self, host: Option<RemoteHost>) -> Option<RemoteHost> {
        host.or_else(|| self.host().cloned())
    }

    /// The host a request names for a session on `host`: none for this machine's sessions.
    #[must_use]
    pub fn relative_host(&self, host: Option<&RemoteHost>) -> Option<RemoteHost> {
        host.filter(|host| !self.runs(Some(host))).cloned()
    }

    /// The session an answer names, with this machine's name where it names no host.
    #[must_use]
    pub fn absolute_session(&self, session: HostSession) -> HostSession {
        HostSession {
            host: self.absolute_host(session.host),
            name: session.name,
        }
    }

    /// The session as a request to this machine names it: with no host for its own sessions.
    #[must_use]
    pub fn relative_session(&self, session: &HostSession) -> HostSession {
        HostSession {
            host: self.relative_host(session.host.as_ref()),
            name: session.name.clone(),
        }
    }

    /// The session named `name` on this machine.
    #[must_use]
    pub fn session(&self, name: SessionName) -> HostSession {
        HostSession {
            host: self.host().cloned(),
            name,
        }
    }
}

/// What the latest listing of a configured host's tmux sessions found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteHostListing {
    /// No listing has finished yet.
    Pending,
    Running(Vec<SessionName>),
    Unreachable {
        reason: String,
        cause: RemoteHostUnavailableCause,
        last_known_sessions: Vec<SessionName>,
    },
}

impl RemoteHostListing {
    /// Retains the last successful listing for display without asserting current availability.
    #[must_use]
    pub fn sessions_last_known(&self) -> &[SessionName] {
        match self {
            Self::Pending => &[],
            Self::Running(sessions)
            | Self::Unreachable {
                last_known_sessions: sessions,
                ..
            } => sessions,
        }
    }

    /// The sessions [`Self::sessions_last_known`] holds, to count changes made since the latest
    /// listing; `None` before any listing finished.
    #[must_use]
    pub fn sessions_last_known_mut(&mut self) -> Option<&mut Vec<SessionName>> {
        match self {
            Self::Pending => None,
            Self::Running(sessions)
            | Self::Unreachable {
                last_known_sessions: sessions,
                ..
            } => Some(sessions),
        }
    }

    #[must_use]
    pub fn runs(&self, session: &SessionName) -> bool {
        matches!(self, Self::Running(sessions) if sessions.contains(session))
    }

    /// Only a current listing proves that a session is not running.
    #[must_use]
    pub fn lists_as_ended(&self, session: &SessionName) -> bool {
        matches!(self, Self::Running(sessions) if !sessions.contains(session))
    }
}

/// An observation timestamp on the observing server's clock, in Unix milliseconds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RemoteHostTime(i64);

impl RemoteHostTime {
    #[must_use]
    pub const fn from_unix_millis(value: i64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn unix_millis(self) -> i64 {
        self.0
    }
}

/// The last answer, the first failure of the current outage, the best estimate of when that
/// outage began, the last sleep the host announced, and what it says holds its sleep off,
/// independently of capability.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RemoteHostConnection {
    last_answered: Option<RemoteHostTime>,
    disconnected_since: Option<RemoteHostTime>,
    unavailable_since: Option<RemoteHostTime>,
    last_sleep: Option<RemoteHostSleepRecord>,
    sleep_holds: SleepHolds,
}

impl RemoteHostConnection {
    /// Checks that a disconnect follows an answer, and that an outage's start lies between the
    /// last answer and the first failure; a host never reached may carry a start on its own.
    pub fn try_new(
        last_answered: Option<RemoteHostTime>,
        disconnected_since: Option<RemoteHostTime>,
        unavailable_since: Option<RemoteHostTime>,
    ) -> Result<Self, RemoteHostConnectionError> {
        if let Some(disconnected_since) = disconnected_since {
            let last_answered = last_answered.ok_or(RemoteHostConnectionError::NeverSeen)?;
            if disconnected_since < last_answered {
                return Err(RemoteHostConnectionError::DisconnectedBeforeLastSeen);
            }
        }
        if let (Some(unavailable_since), Some(last_answered)) = (unavailable_since, last_answered) {
            let disconnected_since =
                disconnected_since.ok_or(RemoteHostConnectionError::UnavailableWhileAnswering)?;
            if unavailable_since < last_answered || disconnected_since < unavailable_since {
                return Err(RemoteHostConnectionError::UnavailableOutsideOutage);
            }
        }
        Ok(Self {
            last_answered,
            disconnected_since,
            unavailable_since,
            last_sleep: None,
            sleep_holds: SleepHolds::default(),
        })
    }

    /// The same history with `last_sleep` as the last sleep the host announced.
    #[must_use]
    pub const fn with_last_sleep(mut self, last_sleep: Option<RemoteHostSleepRecord>) -> Self {
        self.last_sleep = last_sleep;
        self
    }

    /// The last sleep the host announced, kept after it answers again.
    #[must_use]
    pub const fn last_sleep(self) -> Option<RemoteHostSleepRecord> {
        self.last_sleep
    }

    /// The same history with `sleep_holds` as what the host says holds its sleep off.
    #[must_use]
    pub const fn with_sleep_holds(mut self, sleep_holds: SleepHolds) -> Self {
        self.sleep_holds = sleep_holds;
        self
    }

    /// What the host says holds its sleep off, while its replication stream lasts.
    #[must_use]
    pub const fn sleep_holds(self) -> SleepHolds {
        self.sleep_holds
    }

    /// When this server last had an answer from the host, whether or not a client watched it.
    #[must_use]
    pub const fn last_answered(self) -> Option<RemoteHostTime> {
        self.last_answered
    }

    #[must_use]
    pub const fn disconnected_since(self) -> Option<RemoteHostTime> {
        self.disconnected_since
    }

    /// The best estimate of when the current outage began.
    #[must_use]
    pub const fn unavailable_since(self) -> Option<RemoteHostTime> {
        self.unavailable_since
    }

    pub fn observe_success(&mut self, now: RemoteHostTime) {
        self.last_answered = Some(self.observation_time(now));
        self.disconnected_since = None;
        self.unavailable_since = None;
    }

    pub fn observe_failure(&mut self, now: RemoteHostTime) {
        if self.last_answered.is_some() && self.disconnected_since.is_none() {
            self.disconnected_since = Some(self.observation_time(now));
        }
    }

    /// Dates the current outage from the last answer and `gone_since`, when another signal saw
    /// the host go, as Tailscale does: the later of the two, kept between the last answer and the
    /// first failure. Without either, the outage keeps no start.
    pub fn observe_unavailable_since(&mut self, gone_since: Option<RemoteHostTime>) {
        if self.last_answered.is_some() && self.disconnected_since.is_none() {
            self.unavailable_since = None;
            return;
        }
        let estimate = self.last_answered.into_iter().chain(gone_since).max();
        self.unavailable_since = match (estimate, self.disconnected_since) {
            (Some(estimate), Some(disconnected_since)) => Some(estimate.min(disconnected_since)),
            (estimate, _) => estimate,
        };
    }

    /// Records a power change the host announced: going down starts an outage dated by the
    /// announcement, and a sleep record; waking ends the open sleep record, while the outage lasts
    /// until the host answers.
    pub fn observe_power_change(&mut self, change: RemoteHostPowerChange) {
        match change.kind {
            RemoteHostPowerChangeKind::Down(down) => {
                self.observe_failure(change.at);
                self.observe_unavailable_since(Some(change.at));
                if matches!(down, RemoteHostPowerDown::Sleep(_)) {
                    self.last_sleep = Some(RemoteHostSleepRecord::asleep(change.at));
                }
            }
            RemoteHostPowerChangeKind::Woke => {
                self.last_sleep = self.last_sleep.map(|sleep| sleep.woke(change.at));
            }
        }
    }

    /// Whether clients learn something from this connection that `previous` did not tell them:
    /// the first contact, an outage starting or ending, a new estimate of its start, or a sleep
    /// the host announced starting or ending. A later
    /// `last_answered` alone tells them nothing, since they show it only for hosts that are not
    /// answering, whose `last_answered` stays.
    #[must_use]
    pub fn differs_visibly_from(self, previous: Self) -> bool {
        self.disconnected_since != previous.disconnected_since
            || self.unavailable_since != previous.unavailable_since
            || self.last_sleep != previous.last_sleep
            || self.last_answered.is_some() != previous.last_answered.is_some()
    }

    /// Keeps a previously reachable host visible briefly; retries do not extend this period.
    #[must_use]
    pub fn disconnected_recently(self, now: RemoteHostTime) -> bool {
        const DISCONNECTED_VISIBLE_MILLIS: i64 = 8_000;
        self.disconnected_since.is_some_and(|disconnected| {
            now.0.saturating_sub(disconnected.0).max(0) < DISCONNECTED_VISIBLE_MILLIS
        })
    }

    fn observation_time(self, now: RemoteHostTime) -> RemoteHostTime {
        self.last_answered
            .into_iter()
            .chain(self.disconnected_since)
            .fold(now, RemoteHostTime::max)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RemoteHostConnectionError {
    #[error("a remote host cannot disconnect before successful contact")]
    NeverSeen,
    #[error("a remote host cannot disconnect before its last successful contact")]
    DisconnectedBeforeLastSeen,
    #[error("a remote host that answers has no outage to date")]
    UnavailableWhileAnswering,
    #[error("a remote host's outage starts between its last answer and its first failure")]
    UnavailableOutsideOutage,
}

/// A configured host with its latest listing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostSessions {
    pub host: RemoteHost,
    pub listing: RemoteHostListing,
    pub connection: RemoteHostConnection,
    /// Whether the serving box can wake the host now.
    pub wake: RemoteHostWake,
    /// The hosts this host says it can wake now, by its own names for them, while its workspace
    /// replication stream to the serving box lasts.
    pub wakeable_hosts: Vec<RemoteHost>,
}

/// Labels a remote session with its host, as `host: name`.
impl Display for HostSession {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match &self.host {
            Some(host) => write!(formatter, "{host}: {}", self.name),
            None => write!(formatter, "{}", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(millis: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(millis)
    }

    #[test]
    fn initial_failures_have_no_disconnect_history() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_failure(time(1_000));
        connection.observe_failure(time(2_000));
        assert_eq!(connection.last_answered(), None);
        assert_eq!(connection.disconnected_since(), None);
        assert!(!connection.disconnected_recently(time(2_000)));
    }

    #[test]
    fn retries_do_not_extend_an_outage_and_recovery_starts_a_new_one() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(time(1_000));
        connection.observe_failure(time(2_000));
        connection.observe_failure(time(9_000));
        assert_eq!(connection.last_answered(), Some(time(1_000)));
        assert_eq!(connection.disconnected_since(), Some(time(2_000)));
        assert!(connection.disconnected_recently(time(9_999)));
        assert!(!connection.disconnected_recently(time(10_000)));

        connection.observe_success(time(11_000));
        assert_eq!(connection.last_answered(), Some(time(11_000)));
        assert_eq!(connection.disconnected_since(), None);
        assert!(!connection.disconnected_recently(time(11_000)));
        connection.observe_failure(time(12_000));
        assert_eq!(connection.disconnected_since(), Some(time(12_000)));
        assert!(connection.disconnected_recently(time(12_000)));
    }

    #[test]
    fn only_first_contact_and_outages_change_what_clients_show() {
        let never_seen = RemoteHostConnection::default();
        let mut connection = never_seen;
        connection.observe_success(time(1_000));
        assert!(connection.differs_visibly_from(never_seen));
        let seen = connection;
        connection.observe_success(time(16_000));
        assert!(!connection.differs_visibly_from(seen));
        let still_seen = connection;
        connection.observe_failure(time(31_000));
        assert!(connection.differs_visibly_from(still_seen));
        let failing = connection;
        connection.observe_failure(time(61_000));
        assert!(!connection.differs_visibly_from(failing));
        connection.observe_success(time(91_000));
        assert!(connection.differs_visibly_from(failing));
    }

    #[test]
    fn backward_clocks_preserve_order_and_extreme_timestamps_do_not_overflow() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(time(1_000));
        connection.observe_failure(time(500));
        assert_eq!(connection.disconnected_since(), Some(time(1_000)));
        assert!(connection.disconnected_recently(time(0)));
        connection.observe_success(time(250));
        assert_eq!(connection.last_answered(), Some(time(1_000)));
        assert_eq!(connection.disconnected_since(), None);

        let connection =
            RemoteHostConnection::try_new(Some(time(i64::MIN)), Some(time(i64::MIN)), None)
                .unwrap();
        assert!(!connection.disconnected_recently(time(i64::MAX)));
    }

    #[test]
    fn connection_construction_rejects_impossible_outages() {
        assert_eq!(
            RemoteHostConnection::try_new(None, Some(time(10)), None),
            Err(RemoteHostConnectionError::NeverSeen)
        );
        assert_eq!(
            RemoteHostConnection::try_new(Some(time(10)), Some(time(9)), None),
            Err(RemoteHostConnectionError::DisconnectedBeforeLastSeen)
        );
        assert!(RemoteHostConnection::try_new(Some(time(10)), Some(time(10)), None).is_ok());
        assert_eq!(
            RemoteHostConnection::try_new(Some(time(10)), None, Some(time(10))),
            Err(RemoteHostConnectionError::UnavailableWhileAnswering)
        );
        for since in [9, 21] {
            assert_eq!(
                RemoteHostConnection::try_new(Some(time(10)), Some(time(20)), Some(time(since))),
                Err(RemoteHostConnectionError::UnavailableOutsideOutage),
                "{since}"
            );
        }
        assert!(
            RemoteHostConnection::try_new(Some(time(10)), Some(time(20)), Some(time(15))).is_ok()
        );
        assert!(
            RemoteHostConnection::try_new(None, None, Some(time(5))).is_ok(),
            "Tailscale dates the outage of a host this server never reached"
        );
    }

    #[test]
    fn an_outage_starts_at_the_later_of_the_last_answer_and_the_host_going_away_seen_elsewhere() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_failure(time(500));
        connection.observe_unavailable_since(None);
        assert_eq!(connection.unavailable_since(), None);
        connection.observe_unavailable_since(Some(time(400)));
        assert_eq!(
            connection.unavailable_since(),
            Some(time(400)),
            "Tailscale dates a host this server never reached"
        );

        connection.observe_success(time(1_000));
        assert_eq!(connection.unavailable_since(), None);
        connection.observe_unavailable_since(Some(time(1_100)));
        assert_eq!(
            connection.unavailable_since(),
            None,
            "a host that answers has no outage"
        );
        connection.observe_failure(time(2_000));
        let disconnected = connection;
        connection.observe_unavailable_since(None);
        assert_eq!(connection.unavailable_since(), Some(time(1_000)));
        assert!(connection.differs_visibly_from(disconnected));
        connection.observe_unavailable_since(Some(time(900)));
        assert_eq!(connection.unavailable_since(), Some(time(1_000)));
        connection.observe_unavailable_since(Some(time(1_500)));
        assert_eq!(connection.unavailable_since(), Some(time(1_500)));
        connection.observe_unavailable_since(Some(time(9_000)));
        assert_eq!(
            connection.unavailable_since(),
            Some(time(2_000)),
            "an outage starts no later than its first failure"
        );
        connection.observe_success(time(3_000));
        assert_eq!(connection.unavailable_since(), None);
    }

    #[test]
    fn an_announced_sleep_dates_the_outage_on_arrival_and_its_record_outlasts_the_answer() {
        let sleep = RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(
            RemoteHostSleepReason::Idle,
        ));
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(time(1_000));
        let answering = connection;
        connection.observe_power_change(RemoteHostPowerChange {
            kind: sleep,
            at: time(5_000),
        });
        assert_eq!(connection.disconnected_since(), Some(time(5_000)));
        assert_eq!(connection.unavailable_since(), Some(time(5_000)));
        assert_eq!(
            connection.last_sleep(),
            Some(RemoteHostSleepRecord::asleep(time(5_000)))
        );
        assert!(connection.differs_visibly_from(answering));

        let asleep = connection;
        connection.observe_power_change(RemoteHostPowerChange {
            kind: RemoteHostPowerChangeKind::Woke,
            at: time(845_000),
        });
        assert!(connection.differs_visibly_from(asleep));
        assert_eq!(
            connection.unavailable_since(),
            Some(time(5_000)),
            "a host that woke is unavailable until it answers"
        );
        connection.observe_success(time(846_000));
        assert_eq!(connection.unavailable_since(), None);
        assert_eq!(
            connection
                .last_sleep()
                .and_then(RemoteHostSleepRecord::asleep_for),
            Some(std::time::Duration::from_mins(14)),
            "the sleep record outlasts the answer that ends the outage"
        );

        connection.observe_power_change(RemoteHostPowerChange {
            kind: RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(
                RemoteHostShutdownKind::Reboot,
            )),
            at: time(900_000),
        });
        assert_eq!(connection.unavailable_since(), Some(time(900_000)));
        assert_eq!(
            connection.last_sleep().map(RemoteHostSleepRecord::slept_at),
            Some(time(5_000)),
            "a shutdown is no sleep"
        );

        let mut never_reached = RemoteHostConnection::default();
        never_reached.observe_power_change(RemoteHostPowerChange {
            kind: sleep,
            at: time(7_000),
        });
        assert_eq!(never_reached.unavailable_since(), Some(time(7_000)));
        assert_eq!(never_reached.disconnected_since(), None);
    }

    #[test]
    fn hosts_accept_ssh_aliases_and_reject_option_like_or_separator_text() {
        for alias in ["notebook", "build-box.lan", "dev_2", "ops@relay", "a"] {
            assert_eq!(
                RemoteHost::try_new(alias.to_owned()).unwrap().as_ref(),
                alias
            );
        }
        for alias in [
            String::new(),
            "-oProxyCommand=evil".to_owned(),
            "host:22".to_owned(),
            "two words".to_owned(),
            "host\n".to_owned(),
            "hôte".to_owned(),
            "x".repeat(254),
        ] {
            assert!(RemoteHost::try_new(alias.clone()).is_err(), "{alias:?}");
        }
        assert!(RemoteHost::try_new("x".repeat(253)).is_ok());
    }

    #[test]
    fn remote_sessions_are_labelled_with_their_host() {
        let name = SessionName::try_new("alpha-2".to_owned()).unwrap();
        let host = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert_eq!(HostSession::local(name.clone()).to_string(), "alpha-2");
        let remote = HostSession::remote(host, name.clone());
        assert_eq!(remote.to_string(), "notebook: alpha-2");
        assert_ne!(remote, HostSession::local(name.clone()));
        for session in [remote, HostSession::local(name)] {
            assert_eq!(HostSession::from_key(&session.key()), Some(session));
        }
        assert_eq!(HostSession::from_key("notebook:bad.name"), None);
    }

    #[test]
    fn a_gateway_names_its_own_sessions_absolutely_and_drops_its_name_from_requests() {
        let name = SessionName::try_new("alpha-2".to_owned()).unwrap();
        let tower = RemoteHost::try_new("tower".to_owned()).unwrap();
        let gus = RemoteHost::try_new("gus".to_owned()).unwrap();
        let gateway = GatewayMachine::new(Some(MachineName::try_new("tower".to_owned()).unwrap()));
        let own = HostSession::local(name.clone());
        let other = HostSession::remote(gus.clone(), name.clone());

        let absolute = gateway.absolute_session(own.clone());
        assert_eq!(absolute, HostSession::remote(tower.clone(), name.clone()));
        assert_eq!(gateway.absolute_session(other.clone()), other);
        assert_eq!(gateway.relative_session(&absolute), own);
        assert_eq!(gateway.relative_session(&other), other);
        assert_eq!(gateway.session(name.clone()), absolute);
        assert!(gateway.runs(None) && gateway.runs(Some(&tower)) && !gateway.runs(Some(&gus)));

        let after_failover =
            GatewayMachine::new(Some(MachineName::try_new("gus".to_owned()).unwrap()));
        assert_eq!(
            after_failover.relative_session(&absolute),
            absolute,
            "a session on the box that went away keeps naming that box"
        );
        assert_eq!(after_failover.relative_session(&other), own);

        let unknown = GatewayMachine::default();
        assert_eq!(unknown.absolute_session(own.clone()), own);
        assert_eq!(unknown.relative_session(&other), other);
        assert_eq!(unknown.session(name.clone()), own);
    }

    #[test]
    fn sessions_name_their_machine_absolutely_and_this_machine_by_no_host() {
        let tower = MachineName::try_new("tower".to_owned()).unwrap();
        let gus = RemoteHost::try_new("gus".to_owned()).unwrap();
        let name = SessionName::try_new("alpha-2".to_owned()).unwrap();
        let local = HostSession::local(name.clone());
        let remote = HostSession::remote(gus.clone(), name.clone());

        assert_eq!(local.machine(&tower), tower.as_remote_host());
        assert_eq!(remote.machine(&tower), &gus);
        for session in [local, remote] {
            let machine = session.machine(&tower).clone();
            assert_eq!(
                HostSession::on_machine(machine, name.clone(), &tower),
                session
            );
        }
        assert!(MachineName::try_new("host:22".to_owned()).is_err());
    }

    #[test]
    fn a_companion_stays_on_its_sessions_host() {
        let gus = RemoteHost::try_new("gus".to_owned()).unwrap();
        let name = |text: &str| SessionName::try_new(text.to_owned()).unwrap();
        let pwf = SessionCompanion::Tool(crate::terminal_activity::TerminalTool::Pwf);
        assert_eq!(
            HostSession::local(name("work")).companion(SessionCompanion::Scratch),
            Some(HostSession::local(name("scratch-work")))
        );
        assert_eq!(
            HostSession::remote(gus.clone(), name("work")).companion(pwf),
            Some(HostSession::remote(gus.clone(), name("pwf-work")))
        );
        assert_eq!(
            HostSession::local(name("scratch-work")).companion(pwf),
            None
        );
        assert_eq!(
            HostSession::remote(gus.clone(), name("gtl-work")).companion_base(),
            Some(HostSession::remote(gus, name("work")))
        );
        assert_eq!(HostSession::local(name("work")).companion_base(), None);
    }
}
