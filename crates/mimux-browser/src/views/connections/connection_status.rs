//! What the connection status says, decided from the pairing check, the boxes' reachability, and
//! whether the app still shows saved data.

use mimux_models::{
    RemoteHostListing, RemoteHostPowerDown, RemoteHostSessions, RemoteHostTime,
    RemoteHostUnavailable, RemoteHostUnavailableCause, connections::ConnectionOrigin,
    sleep_hold::SleepHolds,
};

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

/// The hosts the status reports as not answering: every host the box the app calls holds as
/// unreachable after reaching it before, or that Tailscale saw go to sleep or off. Other hosts it
/// never reached are left to Connections.
pub(crate) fn reported_unavailable_hosts(
    remote_hosts: &[RemoteHostSessions],
) -> Vec<RemoteHostUnavailable> {
    remote_hosts
        .iter()
        .filter_map(RemoteHostSessions::unavailable)
        .filter(|unavailable| {
            unavailable.last_reached().is_some()
                || (unavailable.cause() == RemoteHostUnavailableCause::AsleepOrOff
                    && unavailable.since().is_some())
        })
        .collect()
}

/// A box that holds keep awake, as the app last heard, and what holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KeptAwakeBox {
    pub(crate) name: String,
    pub(crate) holds: SleepHolds,
}

/// The boxes that holds keep awake: `gateway`, the box the app calls, as its pairing check said
/// with `gateway_holds`, then each host it reaches, as it last listed them, leaving out a host it
/// holds as not answering.
pub(crate) fn kept_awake_boxes(
    gateway: &str,
    gateway_holds: SleepHolds,
    remote_hosts: &[RemoteHostSessions],
) -> Vec<KeptAwakeBox> {
    let gateway = KeptAwakeBox {
        name: gateway.to_owned(),
        holds: gateway_holds,
    };
    let hosts = remote_hosts
        .iter()
        .filter(|host| !matches!(host.listing, RemoteHostListing::Unreachable { .. }))
        .map(|host| KeptAwakeBox {
            name: host.host.to_string(),
            holds: host.connection.sleep_holds(),
        });
    std::iter::once(gateway)
        .chain(hosts)
        .filter(|kept| !kept.holds.is_empty())
        .collect()
}

/// What a box the app called told it before closing its connection, dated by this device on
/// arrival.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AnnouncedDown {
    pub(crate) down: RemoteHostPowerDown,
    pub(crate) at: RemoteHostTime,
}

/// Why the app left `off`, and since when: what `off` announced outranks what the box the app
/// uses now inferred, and the new box's word on an announcement, received later, outranks the
/// app's.
fn left_box_state(
    listed: Option<RemoteHostUnavailable>,
    announced: Option<AnnouncedDown>,
) -> (RemoteHostUnavailableCause, Option<RemoteHostTime>) {
    match (listed, announced) {
        (Some(listed), _) if listed.cause().is_announced() => (listed.cause(), listed.since()),
        (_, Some(announced)) => (announced.down.cause(), Some(announced.at)),
        (Some(listed), None) => (listed.cause(), listed.since()),
        (None, None) => (RemoteHostUnavailableCause::NotAnswering, None),
    }
}

/// The box the app called, and when it last answered the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GatewayAnswer {
    pub(crate) machine: String,
    pub(crate) at: RemoteHostTime,
}

/// The hosts the box the app called last held, when every one of them had stopped answering, so
/// the boxes going quiet one after another, rather than this phone's network, explains silence.
fn hosts_that_went_away(
    last_known_hosts: &[RemoteHostSessions],
) -> Option<Vec<RemoteHostUnavailable>> {
    if last_known_hosts.is_empty() {
        return None;
    }
    last_known_hosts
        .iter()
        .map(RemoteHostSessions::unavailable)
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
    /// The app moved to `using` because `off` stopped answering, for `cause` since `since`, as
    /// `off` announced or `using` tells; sessions on `off` are unavailable until it answers
    /// again, and nothing else is lost.
    MovedFrom {
        off: String,
        using: String,
        cause: RemoteHostUnavailableCause,
        since: Option<RemoteHostTime>,
    },
    /// No box answers, and nothing the app saw says why, which points at the phone's network or
    /// Tailscale.
    NothingAnswers,
    /// No box answers, after the box the app calls, `gateway`, which last answered it at
    /// `answered_at`, saw every other one stop answering, as `hosts` say, or after `gateway`
    /// announced it went down.
    ComputersWentAway {
        gateway: String,
        answered_at: Option<RemoteHostTime>,
        /// What `gateway` announced as it went down, if it did.
        announced: Option<AnnouncedDown>,
        hosts: Vec<RemoteHostUnavailable>,
    },
    Unpaired,
    /// The box the app calls answers, but `first` and `others`, hosts it reaches for their
    /// sessions, do not; nothing else is lost.
    HostUnavailable {
        first: RemoteHostUnavailable,
        others: Vec<RemoteHostUnavailable>,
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
    /// What the box the app left announced as it went down, if it did.
    pub(crate) left_announced: Option<AnnouncedDown>,
    /// What the box the app calls announced as it went down, while no other box answered.
    pub(crate) gateway_announced: Option<AnnouncedDown>,
    /// The hosts the box the app calls holds as not answering, as [`reported_unavailable_hosts`]
    /// chooses them.
    pub(crate) unavailable_hosts: &'a [RemoteHostUnavailable],
    /// The hosts the box the app called last listed, live or as the app saved them.
    pub(crate) last_known_hosts: &'a [RemoteHostSessions],
    /// When the box the app called last answered it.
    pub(crate) gateway_answer: Option<&'a GatewayAnswer>,
}

impl ConnectionStatus {
    pub(crate) fn classify(facts: ConnectionFacts<'_>) -> Self {
        let gateway = facts.gateway.to_owned();
        match facts.authentication {
            AuthenticationState::Unpaired => Self::Unpaired,
            AuthenticationState::Checking => Self::Connecting { gateway },
            AuthenticationState::Disconnected => match facts.others {
                OtherBoxes::NoneKnown | OtherBoxes::Silent if !facts.checking => {
                    // The box the app calls announcing it went down explains the silence, whatever
                    // the others last did.
                    let hosts = match facts.gateway_announced {
                        Some(_) => Some(
                            facts
                                .last_known_hosts
                                .iter()
                                .filter_map(RemoteHostSessions::unavailable)
                                .collect(),
                        ),
                        None => hosts_that_went_away(facts.last_known_hosts),
                    };
                    let Some(hosts) = hosts else {
                        return Self::NothingAnswers;
                    };
                    Self::ComputersWentAway {
                        answered_at: facts
                            .gateway_answer
                            .filter(|answer| answer.machine == facts.gateway)
                            .map(|answer| answer.at),
                        gateway,
                        announced: facts.gateway_announced,
                        hosts,
                    }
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
                (None, Some(off)) => {
                    let listed = facts
                        .last_known_hosts
                        .iter()
                        .find(|host| host.host.as_ref() == off)
                        .and_then(RemoteHostSessions::unavailable);
                    let (cause, since) = left_box_state(listed, facts.left_announced);
                    Self::MovedFrom {
                        off: off.to_owned(),
                        using: gateway,
                        cause,
                        since,
                    }
                }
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
            Self::NothingAnswers | Self::ComputersWentAway { .. } => {
                Some(ConnectionStatusTone::Danger)
            }
        }
    }

    /// Whether the status reports a problem the user can retry, rather than progress or news.
    pub(crate) const fn offers_retry(&self) -> bool {
        matches!(
            self,
            Self::Reconnecting { .. } | Self::NothingAnswers | Self::ComputersWentAway { .. }
        )
    }

    /// Whether the status offers the wake relay, which wakes the computers while none answers:
    /// once no box answers, and through the checks that follow, such as a retry, while the app
    /// `offered_before`, until a box answers.
    pub(crate) const fn offers_wake_relay(&self, offered_before: bool) -> bool {
        match self {
            Self::NothingAnswers | Self::ComputersWentAway { .. } => true,
            Self::Reconnecting { .. } => offered_before,
            Self::Hidden
            | Self::Connecting { .. }
            | Self::MovedFrom { .. }
            | Self::Unpaired
            | Self::HostUnavailable { .. }
            | Self::DifferentVersion { .. } => false,
        }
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
            Self::ComputersWentAway { .. } => "computers-went-away",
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
            left_announced: None,
            gateway_announced: None,
            unavailable_hosts: &[],
            last_known_hosts: &[],
            gateway_answer: None,
        }
    }

    fn reached_and_lost() -> mimux_models::RemoteHostConnection {
        mimux_models::RemoteHostConnection::try_new(
            Some(RemoteHostTime::from_unix_millis(1_000)),
            Some(RemoteHostTime::from_unix_millis(2_000)),
            None,
        )
        .unwrap()
    }

    fn unavailable(host: &str) -> RemoteHostUnavailable {
        RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new(host.to_owned()).unwrap(),
            "ssh: connect to host port 22: Connection timed out".to_owned(),
            RemoteHostUnavailableCause::NotAnswering,
            reached_and_lost(),
        )
    }

    fn listed(
        host: &str,
        listing: mimux_models::RemoteHostListing,
        connection: mimux_models::RemoteHostConnection,
    ) -> RemoteHostSessions {
        RemoteHostSessions {
            host: mimux_models::RemoteHost::try_new(host.to_owned()).unwrap(),
            listing,
            connection,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    fn unreachable(cause: RemoteHostUnavailableCause) -> mimux_models::RemoteHostListing {
        mimux_models::RemoteHostListing::Unreachable {
            reason: "ssh: connect to host port 22: Connection timed out".to_owned(),
            cause,
            last_known_sessions: Vec::new(),
        }
    }

    #[test]
    fn with_no_other_box_answering_the_box_that_announced_it_went_down_names_why() {
        let announced = AnnouncedDown {
            down: RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::Idle),
            at: RemoteHostTime::from_unix_millis(7_000),
        };
        let answering = listed(
            "build",
            mimux_models::RemoteHostListing::Running(Vec::new()),
            reached_and_lost(),
        );
        let asleep = listed(
            "gus",
            unreachable(RemoteHostUnavailableCause::AsleepOrOff),
            reached_and_lost(),
        );
        for others in [OtherBoxes::NoneKnown, OtherBoxes::Silent] {
            for (hosts, reported) in [
                (Vec::new(), Vec::new()),
                (
                    vec![asleep.clone(), answering.clone()],
                    vec![asleep.unavailable().unwrap()],
                ),
            ] {
                assert_eq!(
                    ConnectionStatus::classify(ConnectionFacts {
                        gateway_announced: Some(announced),
                        last_known_hosts: &hosts,
                        ..facts(AuthenticationState::Disconnected, others)
                    }),
                    ConnectionStatus::ComputersWentAway {
                        gateway: "tower".to_owned(),
                        answered_at: None,
                        announced: Some(announced),
                        hosts: reported,
                    },
                    "{others:?} {hosts:?}"
                );
            }
        }
    }

    #[test]
    fn with_no_box_answering_the_status_blames_the_network_unless_the_boxes_went_away_first() {
        let asleep = listed(
            "tower",
            unreachable(RemoteHostUnavailableCause::AsleepOrOff),
            reached_and_lost(),
        );
        let answering = listed(
            "build",
            mimux_models::RemoteHostListing::Running(Vec::new()),
            reached_and_lost(),
        );
        let gateway_answer = GatewayAnswer {
            machine: "gus".to_owned(),
            at: RemoteHostTime::from_unix_millis(9_000),
        };
        let silent = |hosts| ConnectionFacts {
            gateway: "gus",
            last_known_hosts: hosts,
            gateway_answer: Some(&gateway_answer),
            ..facts(AuthenticationState::Disconnected, OtherBoxes::Silent)
        };
        let went_away = ConnectionStatus::classify(silent(std::slice::from_ref(&asleep)));
        assert_eq!(
            went_away,
            ConnectionStatus::ComputersWentAway {
                gateway: "gus".to_owned(),
                answered_at: Some(RemoteHostTime::from_unix_millis(9_000)),
                announced: None,
                hosts: vec![asleep.unavailable().unwrap()],
            }
        );
        assert_eq!(went_away.as_str(), "computers-went-away");
        assert_eq!(went_away.tone(), Some(ConnectionStatusTone::Danger));
        assert!(went_away.offers_retry() && !went_away.dismissible());
        let other_answer = GatewayAnswer {
            machine: "tower".to_owned(),
            ..gateway_answer.clone()
        };
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                gateway_answer: Some(&other_answer),
                ..silent(std::slice::from_ref(&asleep))
            }),
            ConnectionStatus::ComputersWentAway {
                gateway: "gus".to_owned(),
                answered_at: None,
                announced: None,
                hosts: vec![asleep.unavailable().unwrap()],
            },
            "another box's last answer does not date the box the app calls"
        );
        assert_eq!(
            ConnectionStatus::classify(silent(&[])),
            ConnectionStatus::NothingAnswers,
            "nothing saved says the boxes went away"
        );
        let one_answering = [asleep.clone(), answering];
        assert_eq!(
            ConnectionStatus::classify(silent(&one_answering)),
            ConnectionStatus::NothingAnswers,
            "a box last seen answering went quiet with the gateway, as when the phone's network fails"
        );
        let one_pending = [
            asleep.clone(),
            listed(
                "new",
                mimux_models::RemoteHostListing::Pending,
                mimux_models::RemoteHostConnection::default(),
            ),
        ];
        assert_eq!(
            ConnectionStatus::classify(silent(&one_pending)),
            ConnectionStatus::NothingAnswers
        );
        assert_eq!(
            ConnectionStatus::classify(ConnectionFacts {
                checking: true,
                ..silent(std::slice::from_ref(&asleep))
            })
            .as_str(),
            "reconnecting"
        );
    }

    #[test]
    fn moving_off_a_box_says_why_the_new_box_holds_it_as_gone() {
        let tower = |cause| listed("tower", unreachable(cause), reached_and_lost());
        for cause in [
            RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostUnavailableCause::MimuxNotAnswering,
            RemoteHostUnavailableCause::NetworkUnreachable,
        ] {
            let hosts = [tower(cause)];
            assert_eq!(
                ConnectionStatus::classify(ConnectionFacts {
                    gateway: "gus",
                    left: Some("tower"),
                    last_known_hosts: &hosts,
                    ..facts(AuthenticationState::Paired, OtherBoxes::Unchecked)
                }),
                ConnectionStatus::MovedFrom {
                    off: "tower".to_owned(),
                    using: "gus".to_owned(),
                    cause,
                    since: None,
                }
            );
        }
    }

    #[test]
    fn moving_off_a_box_that_announced_its_sleep_says_so_until_the_new_box_says_otherwise() {
        let idle = RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::Idle);
        let announced = AnnouncedDown {
            down: idle,
            at: RemoteHostTime::from_unix_millis(7_000),
        };
        let moved = |hosts: &[RemoteHostSessions]| {
            ConnectionStatus::classify(ConnectionFacts {
                gateway: "gus",
                left: Some("tower"),
                left_announced: Some(announced),
                last_known_hosts: hosts,
                ..facts(AuthenticationState::Paired, OtherBoxes::Unchecked)
            })
        };
        let went_to_sleep = ConnectionStatus::MovedFrom {
            off: "tower".to_owned(),
            using: "gus".to_owned(),
            cause: idle.cause(),
            since: Some(RemoteHostTime::from_unix_millis(7_000)),
        };
        assert_eq!(moved(&[]), went_to_sleep, "before the new box lists tower");
        assert_eq!(
            moved(&[listed(
                "tower",
                unreachable(RemoteHostUnavailableCause::NotAnswering),
                reached_and_lost(),
            )]),
            went_to_sleep,
            "the announcement outranks what the new box inferred"
        );
        let mut asleep = mimux_models::RemoteHostConnection::default();
        asleep.observe_success(RemoteHostTime::from_unix_millis(1_000));
        asleep.observe_power_change(mimux_models::RemoteHostPowerChange {
            kind: mimux_models::RemoteHostPowerChangeKind::Down(idle),
            at: RemoteHostTime::from_unix_millis(7_200),
        });
        assert_eq!(
            moved(&[listed("tower", unreachable(idle.cause()), asleep)]),
            ConnectionStatus::MovedFrom {
                off: "tower".to_owned(),
                using: "gus".to_owned(),
                cause: idle.cause(),
                since: Some(RemoteHostTime::from_unix_millis(7_200)),
            },
            "the new box's record of the announcement dates it"
        );
    }

    #[test]
    fn only_hosts_reached_before_or_seen_going_to_sleep_are_reported_as_not_answering() {
        let dated_by_tailscale = mimux_models::RemoteHostConnection::try_new(
            None,
            None,
            Some(RemoteHostTime::from_unix_millis(500)),
        )
        .unwrap();
        let reported = reported_unavailable_hosts(&[
            listed(
                "notebook",
                unreachable(RemoteHostUnavailableCause::NotAnswering),
                reached_and_lost(),
            ),
            listed(
                "never-reached",
                unreachable(RemoteHostUnavailableCause::NotAnswering),
                mimux_models::RemoteHostConnection::default(),
            ),
            listed(
                "asleep-since-start",
                unreachable(RemoteHostUnavailableCause::AsleepOrOff),
                dated_by_tailscale,
            ),
            listed(
                "answering",
                mimux_models::RemoteHostListing::Running(Vec::new()),
                reached_and_lost(),
            ),
            listed(
                "unlisted",
                mimux_models::RemoteHostListing::Pending,
                reached_and_lost(),
            ),
        ]);
        assert_eq!(
            reported
                .iter()
                .map(|unavailable| unavailable.host().as_ref())
                .collect::<Vec<_>>(),
            ["notebook", "asleep-since-start"]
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
    fn the_wake_relay_is_offered_while_no_box_answers_and_through_the_checks_after() {
        let nothing = ConnectionStatus::classify(facts(
            AuthenticationState::Disconnected,
            OtherBoxes::NoneKnown,
        ));
        let went_away = ConnectionStatus::ComputersWentAway {
            gateway: "tower".to_owned(),
            answered_at: None,
            announced: None,
            hosts: Vec::new(),
        };
        let rechecking = ConnectionStatus::classify(ConnectionFacts {
            checking: true,
            ..facts(AuthenticationState::Disconnected, OtherBoxes::NoneKnown)
        });
        assert_eq!(rechecking.as_str(), "reconnecting");
        for offered_before in [false, true] {
            assert!(nothing.offers_wake_relay(offered_before));
            assert!(went_away.offers_wake_relay(offered_before));
            assert_eq!(
                rechecking.offers_wake_relay(offered_before),
                offered_before,
                "a check after nothing answered keeps the link, and one before does not show it"
            );
        }
        for answered in [
            ConnectionStatus::classify(facts(AuthenticationState::Paired, OtherBoxes::Unchecked)),
            ConnectionStatus::MovedFrom {
                off: "tower".to_owned(),
                using: "gus".to_owned(),
                cause: RemoteHostUnavailableCause::AsleepOrOff,
                since: None,
            },
            ConnectionStatus::HostUnavailable {
                first: unavailable("gus"),
                others: Vec::new(),
            },
            ConnectionStatus::Unpaired,
            ConnectionStatus::Connecting {
                gateway: "tower".to_owned(),
            },
        ] {
            assert!(!answered.offers_wake_relay(true), "{answered:?}");
        }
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
                using: "gus".to_owned(),
                cause: RemoteHostUnavailableCause::NotAnswering,
                since: None,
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

    #[test]
    fn the_boxes_kept_awake_are_the_gateway_then_each_answering_host_that_names_a_hold() {
        let terminal = SleepHolds {
            agents_working: None,
            terminal_in_use_until: "2026-11-29T15:02:00Z".parse().ok(),
        };
        let agents = SleepHolds {
            agents_working: std::num::NonZeroUsize::new(1)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: None,
        };
        let answering = |host, holds| {
            listed(
                host,
                mimux_models::RemoteHostListing::Running(Vec::new()),
                mimux_models::RemoteHostConnection::default().with_sleep_holds(holds),
            )
        };
        let hosts = [
            answering("gus", agents),
            answering("rig", SleepHolds::default()),
            listed(
                "nas",
                unreachable(RemoteHostUnavailableCause::AsleepOrOff),
                reached_and_lost().with_sleep_holds(agents),
            ),
        ];
        assert_eq!(
            kept_awake_boxes("tower", terminal, &hosts),
            [
                KeptAwakeBox {
                    name: "tower".to_owned(),
                    holds: terminal,
                },
                KeptAwakeBox {
                    name: "gus".to_owned(),
                    holds: agents,
                },
            ]
        );
        assert!(
            kept_awake_boxes("tower", SleepHolds::default(), &hosts[1..]).is_empty(),
            "a box that nothing holds and a host held as not answering list nothing"
        );
    }
}
