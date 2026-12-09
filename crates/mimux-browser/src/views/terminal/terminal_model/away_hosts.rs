//! The configured hosts that are away, whose tabs the rail tucks into one shelf each.

use std::time::Duration;

use mimux_models::{
    HostSession, RemoteHost, RemoteHostSessions, RemoteHostTime, RemoteHostUnavailable,
};

/// A configured host the serving box holds as away, as
/// [`mimux_models::RemoteHostUnavailableCause::is_away`] decides, with why and since when.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AwayHost(RemoteHostUnavailable);

impl AwayHost {
    /// The host `unavailable` refuses, when its cause holds it as away.
    pub(crate) fn from_unavailable(unavailable: RemoteHostUnavailable) -> Option<Self> {
        unavailable.cause().is_away().then_some(Self(unavailable))
    }

    pub(crate) fn host(&self) -> &RemoteHost {
        self.0.host()
    }

    /// Why the host is away and since when, as the serving box holds it.
    pub(crate) const fn unavailable(&self) -> &RemoteHostUnavailable {
        &self.0
    }

    pub(crate) fn runs(&self, session: &HostSession) -> bool {
        session.host() == Some(self.host())
    }
}

/// How long a host has been away at `now` since `since`, zero while the clock reads earlier.
pub(crate) fn host_away_elapsed(since: RemoteHostTime, now: RemoteHostTime) -> Duration {
    Duration::from_millis(
        u64::try_from(now.unix_millis().saturating_sub(since.unix_millis())).unwrap_or_default(),
    )
}

/// The away hosts among the configured hosts, in configuration order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct AwayHosts(Vec<AwayHost>);

impl AwayHosts {
    pub(crate) fn from_remote_hosts(remote_hosts: &[RemoteHostSessions]) -> Self {
        Self(
            remote_hosts
                .iter()
                .filter_map(RemoteHostSessions::unavailable)
                .filter_map(AwayHost::from_unavailable)
                .collect(),
        )
    }

    /// These hosts and `refused`'s host when its cause holds it as away, as a terminal's refusal
    /// can say before the host listing does.
    #[must_use]
    pub(crate) fn with_refusal(mut self, refused: &RemoteHostUnavailable) -> Self {
        if !self.0.iter().any(|away| away.host() == refused.host())
            && let Some(away) = AwayHost::from_unavailable(refused.clone())
        {
            self.0.push(away);
        }
        self
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, AwayHost> {
        self.0.iter()
    }

    /// The away host that runs `session`, if one does.
    pub(crate) fn running(&self, session: &HostSession) -> Option<&AwayHost> {
        self.0.iter().find(|away| away.runs(session))
    }

    pub(crate) fn runs(&self, session: &HostSession) -> bool {
        self.running(session).is_some()
    }

    /// Each away host that runs some of `sessions`, in configuration order, with how many.
    pub(crate) fn session_counts(&self, sessions: &[HostSession]) -> Vec<(&AwayHost, usize)> {
        self.0
            .iter()
            .map(|away| (away, sessions.iter().filter(|name| away.runs(name)).count()))
            .filter(|(_, count)| *count > 0)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        RemoteHostConnection, RemoteHostListing, RemoteHostSleepReason, RemoteHostUnavailableCause,
        SessionName,
    };

    use super::*;

    fn remote_host(host: &str, cause: Option<RemoteHostUnavailableCause>) -> RemoteHostSessions {
        let mut connection = RemoteHostConnection::default();
        connection.observe_failure(RemoteHostTime::from_unix_millis(2_000));
        RemoteHostSessions {
            host: RemoteHost::try_new(host.to_owned()).unwrap(),
            listing: cause.map_or(RemoteHostListing::Running(Vec::new()), |cause| {
                RemoteHostListing::Unreachable {
                    reason: "timed out".to_owned(),
                    cause,
                    last_known_sessions: Vec::new(),
                }
            }),
            connection,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    #[test]
    fn only_hosts_asleep_off_or_announced_down_are_away_in_configuration_order() {
        let away = AwayHosts::from_remote_hosts(&[
            remote_host("tower", Some(RemoteHostUnavailableCause::AsleepOrOff)),
            remote_host("gus", None),
            remote_host("lab", Some(RemoteHostUnavailableCause::NetworkUnreachable)),
            remote_host(
                "notebook",
                Some(RemoteHostUnavailableCause::WentToSleep {
                    reason: RemoteHostSleepReason::Idle,
                }),
            ),
        ]);
        assert_eq!(
            away.iter()
                .map(|away| away.host().as_ref())
                .collect::<Vec<_>>(),
            ["tower", "notebook"]
        );
        let session = |host: &str| {
            HostSession::remote(
                RemoteHost::try_new(host.to_owned()).unwrap(),
                SessionName::try_new("work".to_owned()).unwrap(),
            )
        };
        assert!(away.runs(&session("tower")));
        assert!(!away.runs(&session("lab")));
        assert!(!away.runs(&session("gus")));
        assert!(!away.runs(&HostSession::local(
            SessionName::try_new("work".to_owned()).unwrap()
        )));
    }

    #[test]
    fn session_counts_name_each_away_host_running_some_of_the_sessions_in_configuration_order() {
        let away = AwayHosts::from_remote_hosts(&[
            remote_host("tower", Some(RemoteHostUnavailableCause::AsleepOrOff)),
            remote_host("gus", None),
            remote_host("notebook", Some(RemoteHostUnavailableCause::AsleepOrOff)),
            remote_host("lab", Some(RemoteHostUnavailableCause::AsleepOrOff)),
        ]);
        let session = |host: &str, name: &str| {
            HostSession::remote(
                RemoteHost::try_new(host.to_owned()).unwrap(),
                SessionName::try_new(name.to_owned()).unwrap(),
            )
        };
        assert_eq!(
            away.session_counts(&[
                session("notebook", "a"),
                session("gus", "a"),
                session("tower", "a"),
                session("notebook", "b"),
            ])
            .into_iter()
            .map(|(away, count)| (away.host().as_ref(), count))
            .collect::<Vec<_>>(),
            [("tower", 1), ("notebook", 2)]
        );
    }

    #[test]
    fn a_refusal_adds_its_host_only_when_it_holds_it_away_and_the_listing_does_not() {
        let refusal = |host: &str, cause| remote_host(host, Some(cause)).unavailable().unwrap();
        let listed = AwayHosts::from_remote_hosts(&[remote_host(
            "tower",
            Some(RemoteHostUnavailableCause::AsleepOrOff),
        )]);
        let hosts = |away: &AwayHosts| {
            away.iter()
                .map(|away| (away.host().to_string(), away.unavailable().cause()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            hosts(&listed.clone().with_refusal(&refusal(
                "tower",
                RemoteHostUnavailableCause::WentToSleep {
                    reason: RemoteHostSleepReason::Idle
                }
            ))),
            [("tower".to_owned(), RemoteHostUnavailableCause::AsleepOrOff)],
            "the listing's word on a host it holds away stands"
        );
        assert_eq!(
            hosts(&listed.clone().with_refusal(&refusal(
                "notebook",
                RemoteHostUnavailableCause::AsleepOrOff
            ))),
            [
                ("tower".to_owned(), RemoteHostUnavailableCause::AsleepOrOff),
                (
                    "notebook".to_owned(),
                    RemoteHostUnavailableCause::AsleepOrOff
                )
            ]
        );
        assert_eq!(
            listed.clone().with_refusal(&refusal(
                "notebook",
                RemoteHostUnavailableCause::NetworkUnreachable
            )),
            listed
        );
    }

    #[test]
    fn elapsed_time_counts_from_the_outage_and_never_runs_backwards() {
        let at = RemoteHostTime::from_unix_millis;
        assert_eq!(
            host_away_elapsed(at(60_000), at(180_000)),
            Duration::from_mins(2)
        );
        assert_eq!(host_away_elapsed(at(60_000), at(0)), Duration::ZERO);
    }
}
