//! What the connection status says, decided from the pairing check, the boxes' reachability, and
//! whether the app still shows saved data.

use mimux_models::{RemoteHost, RemoteHostSessions, RemoteHostTime, connections::ConnectionOrigin};

use super::version_notice::VersionMismatch;

/// Whether the box the app calls recognizes it, as its last pairing check showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AuthenticationState {
    Checking,
    Paired,
    Unpaired,
    Disconnected,
}

impl AuthenticationState {
    /// Names the state for browser tests, independent of the displayed copy.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Paired => "paired",
            Self::Unpaired => "unpaired",
            Self::Disconnected => "disconnected",
        }
    }
}

/// What the app knows about the boxes besides the one it calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OtherBoxes {
    /// The app knows no other box.
    NoneKnown,
    /// None was checked since the app's box last answered.
    #[default]
    Unchecked,
    Checking,
    /// Another box answers while the app's box does not.
    Answering,
    /// No other box answers either.
    Silent,
}

/// How a status reads at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionStatusTone {
    /// Work in progress, such as a first check or a retry.
    Progress,
    /// News that costs the user nothing, such as the app using another box.
    Info,
    /// The app works, with something the user may want to know or act on.
    Warning,
    /// Nothing answers, so terminals and files are out of reach.
    Danger,
}

/// A configured host the box the app calls holds as not answering, as the status names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UnavailableHost {
    pub(crate) host: RemoteHost,
    pub(crate) last_reached: RemoteHostTime,
}

/// The hosts the status reports as not answering: every host the box the app calls holds as
/// unreachable after reaching it before. Hosts it never reached are left to Connections.
pub(crate) fn reported_unavailable_hosts(
    remote_hosts: &[RemoteHostSessions],
) -> Vec<UnavailableHost> {
    remote_hosts
        .iter()
        .filter_map(RemoteHostSessions::unavailable)
        .filter_map(|unavailable| {
            Some(UnavailableHost {
                last_reached: unavailable.last_reached()?,
                host: unavailable.host().clone(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionStatus {
    Hidden,
    /// The app checks `gateway` for the first time, showing saved data meanwhile if it has any.
    Connecting {
        gateway: String,
    },
    /// `gateway` stopped answering and the app checks it and the other boxes.
    Reconnecting {
        gateway: String,
    },
    /// The app moved to `using` because `off` stopped answering; sessions on `off` are
    /// unavailable until it answers again, and nothing else is lost.
    MovedFrom {
        off: String,
        using: String,
    },
    /// No box answers, which points at the phone's network or Tailscale.
    NothingAnswers,
    Unpaired,
    /// The box the app calls answers, but `first` and `others`, hosts it reaches for their
    /// sessions, do not; nothing else is lost.
    HostUnavailable {
        first: UnavailableHost,
        others: Vec<UnavailableHost>,
    },
    /// `computer`, the box the app calls, was built from other protobuf definitions than the
    /// app.
    DifferentVersion {
        computer: String,
        mismatch: VersionMismatch,
    },
}

/// What the app knows about its connection at one moment.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConnectionFacts<'a> {
    pub(crate) authentication: AuthenticationState,
    /// A pairing check is running.
    pub(crate) checking: bool,
    pub(crate) version_mismatch: Option<&'a VersionMismatch>,
    pub(crate) showing_saved_data: bool,
    /// The box the app calls.
    pub(crate) gateway: &'a str,
    pub(crate) others: OtherBoxes,
    /// The box the app left because it stopped answering, while it still does not.
    pub(crate) left: Option<&'a str>,
    /// The hosts the box the app calls holds as not answering, as [`reported_unavailable_hosts`]
    /// chooses them.
    pub(crate) unavailable_hosts: &'a [UnavailableHost],
}

impl ConnectionStatus {
    pub(crate) fn classify(facts: ConnectionFacts<'_>) -> Self {
        let gateway = facts.gateway.to_owned();
        match facts.authentication {
            AuthenticationState::Unpaired => Self::Unpaired,
            AuthenticationState::Checking => Self::Connecting { gateway },
            AuthenticationState::Disconnected => match facts.others {
                OtherBoxes::NoneKnown | OtherBoxes::Silent if !facts.checking => {
                    Self::NothingAnswers
                }
                OtherBoxes::NoneKnown
                | OtherBoxes::Silent
                | OtherBoxes::Unchecked
                | OtherBoxes::Checking
                | OtherBoxes::Answering => Self::Reconnecting { gateway },
            },
            AuthenticationState::Paired => match (facts.version_mismatch, facts.left) {
                (Some(mismatch), _) => Self::DifferentVersion {
                    computer: gateway,
                    mismatch: mismatch.clone(),
                },
                (None, Some(off)) => Self::MovedFrom {
                    off: off.to_owned(),
                    using: gateway,
                },
                (None, None) if facts.showing_saved_data => Self::Connecting { gateway },
                (None, None) => match facts.unavailable_hosts {
                    [] => Self::Hidden,
                    [first, others @ ..] => Self::HostUnavailable {
                        first: first.clone(),
                        others: others.to_vec(),
                    },
                },
            },
        }
    }

    pub(crate) const fn tone(&self) -> Option<ConnectionStatusTone> {
        match self {
            Self::Hidden => None,
            Self::Connecting { .. } | Self::Reconnecting { .. } => {
                Some(ConnectionStatusTone::Progress)
            }
            Self::MovedFrom { .. } | Self::HostUnavailable { .. } => {
                Some(ConnectionStatusTone::Info)
            }
            Self::Unpaired | Self::DifferentVersion { .. } => Some(ConnectionStatusTone::Warning),
            Self::NothingAnswers => Some(ConnectionStatusTone::Danger),
        }
    }

    /// Whether the status reports a problem the user can retry, rather than progress or news.
    pub(crate) const fn offers_retry(&self) -> bool {
        matches!(self, Self::Reconnecting { .. } | Self::NothingAnswers)
    }

    /// Whether the user may put the status away until it changes, as news that asks nothing.
    pub(crate) const fn dismissible(&self) -> bool {
        matches!(
            self,
            Self::MovedFrom { .. } | Self::HostUnavailable { .. } | Self::DifferentVersion { .. }
        )
    }

    /// The box whose newer client Update app downloads, while the status offers it.
    pub(crate) fn app_update_source(&self) -> Option<&ConnectionOrigin> {
        match self {
            Self::DifferentVersion { mismatch, .. } => mismatch.update_source(),
            _ => None,
        }
    }

    /// Names the state for browser tests, independent of the displayed copy.
    pub(crate) const fn as_str(&self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Connecting { .. } => "connecting",
            Self::Reconnecting { .. } => "reconnecting",
            Self::MovedFrom { .. } => "moved-from",
            Self::NothingAnswers => "nothing-answers",
            Self::Unpaired => "unpaired",
            Self::HostUnavailable { .. } => "host-unavailable",
            Self::DifferentVersion { .. } => "different-version",
        }
    }
}

/// What the last retry the user asked for showed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RetryOutcome {
    #[default]
    Idle,
    /// A retry runs after `failed_before` failed ones in a row.
    Pending {
        failed_before: u32,
    },
    /// The box still does not answer, after `attempts` retries in a row.
    Failed {
        attempts: u32,
    },
    Connected,
}

impl RetryOutcome {
    /// Starts a retry, keeping the count of the failed ones before it.
    #[must_use]
    pub(crate) const fn start(self) -> Self {
        match self {
            Self::Pending { .. } => self,
            Self::Failed { attempts } => Self::Pending {
                failed_before: attempts,
            },
            Self::Idle | Self::Connected => Self::Pending { failed_before: 0 },
        }
    }

    /// Settles a pending retry once the checks it started are no longer `busy`.
    #[must_use]
    pub(crate) const fn observe(self, busy: bool, connected: bool) -> Self {
        match self {
            Self::Pending { .. } if busy => self,
            Self::Pending { .. } if connected => Self::Connected,
            Self::Pending { failed_before } => Self::Failed {
                attempts: failed_before.saturating_add(1),
            },
            Self::Idle | Self::Failed { .. } | Self::Connected => self,
        }
    }

    pub(crate) const fn is_pending(self) -> bool {
        matches!(self, Self::Pending { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(authentication: AuthenticationState, others: OtherBoxes) -> ConnectionFacts<'static> {
        ConnectionFacts {
            authentication,
            checking: false,
            version_mismatch: None,
            showing_saved_data: false,
            gateway: "tower",
            others,
            left: None,
            unavailable_hosts: &[],
        }
    }

    fn unavailable(host: &str) -> UnavailableHost {
        UnavailableHost {
            host: RemoteHost::try_new(host.to_owned()).unwrap(),
            last_reached: RemoteHostTime::from_unix_millis(1_000),
        }
    }

    #[test]
    fn only_hosts_reached_before_are_reported_as_not_answering() {
        let mut reached = mimux_models::RemoteHostConnection::default();
        reached.observe_success(RemoteHostTime::from_unix_millis(1_000));
        reached.observe_failure(RemoteHostTime::from_unix_millis(2_000));
        let host = |name: &str, listing, connection| RemoteHostSessions {
            host: mimux_models::RemoteHost::try_new(name.to_owned()).unwrap(),
            listing,
            connection,
        };
        let unreachable = || mimux_models::RemoteHostListing::Unreachable {
            reason: "ssh: connect to host port 22: Connection timed out".to_owned(),
            last_known_sessions: Vec::new(),
        };
        assert_eq!(
            reported_unavailable_hosts(&[
                host("notebook", unreachable(), reached),
                host(
                    "never-reached",
                    unreachable(),
                    mimux_models::RemoteHostConnection::default()
                ),
                host(
                    "answering",
                    mimux_models::RemoteHostListing::Running(Vec::new()),
                    reached
                ),
                host(
                    "unlisted",
                    mimux_models::RemoteHostListing::Pending,
                    reached
                ),
            ]),
            [unavailable("notebook")]
        );
    }

    #[test]
    fn a_host_not_answering_is_dismissible_news_that_other_states_outrank() {
        let hosts = [unavailable("notebook"), unavailable("build")];
        let paired = ConnectionFacts {
            gateway: "desk",
            unavailable_hosts: &hosts,
            ..facts(AuthenticationState::Paired, OtherBoxes::Unchecked)
        };
        let status = ConnectionStatus::classify(paired);
        assert_eq!(
            status,
            ConnectionStatus::HostUnavailable {
                first: unavailable("notebook"),
                others: vec![unavailable("build")],
            }
        );
        assert_eq!(status.as_str(), "host-unavailable");
        assert_eq!(status.tone(), Some(ConnectionStatusTone::Info));
        assert!(status.dismissible() && !status.offers_retry());

        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                left: Some("laptop"),
                ..paired
            })
            .as_str(),
            "moved-from"
        );
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                authentication: AuthenticationState::Checking,
                ..paired
            })
            .as_str(),
            "connecting"
        );
        let mismatch = VersionMismatch::detect(
            "old",
            Some("new"),
            None,
            None,
            mimux_models::connections::ConnectionOrigin::parse("https://desk.example.ts.net")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                version_mismatch: Some(&mismatch),
                ..paired
            })
            .as_str(),
            "different-version"
        );
    }

    #[test]
    fn danger_is_kept_for_no_box_answering() {
        for others in [OtherBoxes::Silent, OtherBoxes::NoneKnown] {
            let silent =
                ConnectionStatus::classify(facts(AuthenticationState::Disconnected, others));
            assert_eq!(silent, ConnectionStatus::NothingAnswers);
            assert_eq!(silent.tone(), Some(ConnectionStatusTone::Danger));
            assert!(silent.offers_retry());
        }
    }

    #[test]
    fn a_silent_box_reads_as_progress_while_the_app_checks_or_moves() {
        for others in [
            OtherBoxes::Unchecked,
            OtherBoxes::Checking,
            OtherBoxes::Answering,
        ] {
            let status =
                ConnectionStatus::classify(facts(AuthenticationState::Disconnected, others));
            assert_eq!(
                status,
                ConnectionStatus::Reconnecting {
                    gateway: "tower".to_owned()
                }
            );
            assert_eq!(status.tone(), Some(ConnectionStatusTone::Progress));
        }
        let retrying = ConnectionStatus::classify(ConnectionFacts {
            checking: true,
            ..facts(AuthenticationState::Disconnected, OtherBoxes::Silent)
        });
        assert_eq!(retrying.as_str(), "reconnecting");
        assert_eq!(
            ConnectionStatus::classify(facts(AuthenticationState::Checking, OtherBoxes::Unchecked))
                .as_str(),
            "connecting"
        );
    }

    #[test]
    fn using_another_box_is_news_that_asks_nothing() {
        let moved = ConnectionStatus::classify(ConnectionFacts {
            gateway: "gus",
            left: Some("tower"),
            ..facts(AuthenticationState::Paired, OtherBoxes::Unchecked)
        });
        assert_eq!(
            moved,
            ConnectionStatus::MovedFrom {
                off: "tower".to_owned(),
                using: "gus".to_owned()
            }
        );
        assert_eq!(moved.tone(), Some(ConnectionStatusTone::Info));
        assert!(moved.dismissible() && !moved.offers_retry());
    }

    #[test]
    fn a_paired_app_shows_saved_data_and_versions_before_hiding() {
        let paired = facts(AuthenticationState::Paired, OtherBoxes::Unchecked);
        assert_eq!(ConnectionStatus::classify(paired), ConnectionStatus::Hidden);
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                showing_saved_data: true,
                ..paired
            })
            .as_str(),
            "connecting"
        );
        let mismatch = VersionMismatch::detect(
            "old",
            Some("new"),
            None,
            None,
            mimux_models::connections::ConnectionOrigin::parse("https://tower.example.ts.net")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                version_mismatch: Some(&mismatch),
                left: Some("gus"),
                ..paired
            }),
            ConnectionStatus::DifferentVersion {
                computer: "tower".to_owned(),
                mismatch: mismatch.clone(),
            }
        );
        assert_eq!(
            ConnectionStatus::classify(facts(AuthenticationState::Unpaired, OtherBoxes::Silent)),
            ConnectionStatus::Unpaired
        );
    }

    #[test]
    fn a_retry_settles_once_its_checks_finish_and_counts_failures() {
        let pending = RetryOutcome::Idle.start();
        assert_eq!(pending, RetryOutcome::Pending { failed_before: 0 });
        assert_eq!(pending.observe(true, false), pending);
        let failed = pending.observe(false, false);
        assert_eq!(failed, RetryOutcome::Failed { attempts: 1 });
        let failed_again = failed.start().observe(false, false);
        assert_eq!(failed_again, RetryOutcome::Failed { attempts: 2 });
        assert_eq!(
            failed_again.start().observe(false, true),
            RetryOutcome::Connected
        );
        assert_eq!(
            RetryOutcome::Idle.observe(false, false),
            RetryOutcome::Idle,
            "checks the user did not ask for leave the outcome alone"
        );
    }
}
