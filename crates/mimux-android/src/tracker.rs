//! The computers the home screen follows: what each is doing, from looks for it and from wakes,
//! and whether the phone can wake it from the network it is on. Its owner runs the looks and sends
//! the packets; this decides when to look and what each answer means.

use std::time::Duration;

use mimux_application::wake_on_lan::send_wake_packet::SendWakePacket;
use mimux_models::{
    LocalNetwork,
    phone_computer_list::{PhoneComputer, PhoneComputerList, PhoneComputerName, ProbeAddresses},
    wake_on_lan::WakePacketRoute,
};

use crate::{
    boot_clock::BootInstant,
    home::{Computer, ComputerState, HomeState, PhoneNetwork},
    probe::{PROBE_TIMEOUT, PROBE_TIMEOUT_HOME, Reach},
};

/// How often the app looks for a computer it woke until it answers.
pub const WAKE_CHECK_INTERVAL: Duration = Duration::from_millis(2500);
/// How long the app waits for a computer it woke before it says the wake failed.
pub const WAKE_WAIT_MAX: Duration = Duration::from_secs(180);
/// How often the app looks for each computer while it shows the home screen.
pub const PROBE_INTERVAL_IDLE: Duration = Duration::from_secs(15);

#[derive(Debug, Default)]
pub struct ComputerTracker {
    computers: Vec<TrackedComputer>,
    network: PhoneNetwork,
}

#[derive(Debug)]
struct TrackedComputer {
    listed: PhoneComputer,
    state: ComputerState,
    wake_sent_at: Option<BootInstant>,
    /// The route its wake packet takes from the network the phone was last on, when that is its
    /// home network.
    route: Option<WakePacketRoute>,
    probe_started_at: Option<BootInstant>,
    probing: bool,
}

/// A look for a computer that is due.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbeRequest {
    pub name: PhoneComputerName,
    pub addresses: ProbeAddresses,
    pub timeout: Duration,
}

/// What a press of Wake leads to.
#[derive(Clone, Debug)]
pub enum WakeDecision {
    /// Send the packet; the computer shows as waking.
    Send(SendWakePacket),
    /// The phone is not on the computer's home network, or cannot tell, so nothing goes out.
    Refused,
    /// No computer has that name, or it is not one that shows Wake.
    Ignored,
}

impl ComputerTracker {
    /// Follows the computers of `list`, keeping what it knew of each one the list still holds
    /// unchanged, as when the app reads its list again on returning to the front.
    pub fn follow(&mut self, list: &PhoneComputerList) {
        let mut previous = std::mem::take(&mut self.computers);
        self.computers = list
            .computers()
            .iter()
            .map(|listed| {
                previous
                    .iter()
                    .position(|tracked| tracked.listed == *listed)
                    .map_or_else(
                        || TrackedComputer {
                            listed: listed.clone(),
                            state: ComputerState::Unknown,
                            wake_sent_at: None,
                            route: None,
                            probe_started_at: None,
                            probing: false,
                        },
                        |index| previous.swap_remove(index),
                    )
            })
            .collect();
    }

    /// Takes the phone's networks, or `None` when the phone would not tell.
    pub fn read_networks(&mut self, networks: Option<&[LocalNetwork]>) {
        for computer in &mut self.computers {
            computer.route =
                networks.and_then(|networks| computer.listed.wake.route(networks).ok());
        }
        self.network = match networks {
            None => PhoneNetwork::Unknown,
            Some(_)
                if self
                    .computers
                    .iter()
                    .any(|computer| computer.route.is_some()) =>
            {
                PhoneNetwork::Home
            }
            Some(_) => PhoneNetwork::Elsewhere,
        };
    }

    /// Makes a look for every computer due at once, as when the app returns to the front, and
    /// leaves how an earlier wake ended behind.
    pub fn look_again(&mut self) {
        for computer in &mut self.computers {
            if !computer.probing {
                computer.probe_started_at = None;
            }
            if computer.wake_sent_at.is_none() {
                computer.state = ComputerState::Checking;
            }
        }
    }

    /// The looks due at `now`, which count as started: one per computer at a time, every
    /// [`WAKE_CHECK_INTERVAL`] while it wakes and every [`PROBE_INTERVAL_IDLE`] otherwise.
    pub fn probes_due(&mut self, now: BootInstant) -> Vec<ProbeRequest> {
        self.computers
            .iter_mut()
            .filter(|computer| {
                let interval = if computer.wake_sent_at.is_some() {
                    WAKE_CHECK_INTERVAL
                } else {
                    PROBE_INTERVAL_IDLE
                };
                !computer.probing
                    && computer
                        .probe_started_at
                        .is_none_or(|started| now.saturating_duration_since(started) >= interval)
            })
            .map(|computer| {
                computer.probing = true;
                computer.probe_started_at = Some(now);
                ProbeRequest {
                    name: computer.listed.name.clone(),
                    addresses: computer.listed.addresses.clone(),
                    timeout: if computer.route.is_some() {
                        PROBE_TIMEOUT_HOME
                    } else {
                        PROBE_TIMEOUT
                    },
                }
            })
            .collect()
    }

    /// An edited computer can have a fresh check in flight when the old addresses answer.
    pub fn finish_probe(&mut self, request: &ProbeRequest, reach: Reach, now: BootInstant) {
        if self
            .computer_mut(&request.name)
            .is_some_and(|computer| computer.listed.addresses == request.addresses)
        {
            self.probed(&request.name, reach, now);
        }
    }

    fn probed(&mut self, name: &PhoneComputerName, reach: Reach, now: BootInstant) {
        let Some(computer) = self.computer_mut(name) else {
            return;
        };
        computer.probing = false;
        computer.state = match (computer.state, reach) {
            (ComputerState::Waking { .. }, Reach::Answered) => {
                let sent_at = computer.wake_sent_at.take().unwrap_or(now);
                ComputerState::Woke {
                    after: now.saturating_duration_since(sent_at),
                }
            }
            (
                state @ (ComputerState::Waking { .. } | ComputerState::WakeFailed { .. }),
                Reach::Silent | Reach::Inconclusive,
            )
            | (state @ ComputerState::Woke { .. }, Reach::Answered) => state,
            (_, Reach::Answered) => ComputerState::Awake,
            (_, Reach::Silent) => ComputerState::Asleep { since: None },
            (_, Reach::Inconclusive) => ComputerState::Unknown,
        };
    }

    /// Moves each wake's progress on to `now`, failing one unanswered for [`WAKE_WAIT_MAX`].
    pub fn tick(&mut self, now: BootInstant) {
        for computer in &mut self.computers {
            let Some(sent_at) = computer.wake_sent_at else {
                continue;
            };
            let elapsed = now.saturating_duration_since(sent_at);
            computer.state = if elapsed >= WAKE_WAIT_MAX {
                computer.wake_sent_at = None;
                ComputerState::WakeFailed {
                    waited: WAKE_WAIT_MAX,
                }
            } else {
                ComputerState::Waking { elapsed }
            };
        }
    }

    /// Decides a press of Wake or Try again for `name` at `now`, from the networks last read.
    pub fn request_wake(&mut self, name: &PhoneComputerName, now: BootInstant) -> WakeDecision {
        let Some(computer) = self.computer_mut(name) else {
            return WakeDecision::Ignored;
        };
        if !matches!(
            computer.state,
            ComputerState::Asleep { .. }
                | ComputerState::Checking
                | ComputerState::Unknown
                | ComputerState::WakeFailed { .. }
        ) {
            return WakeDecision::Ignored;
        }
        let Some(route) = computer.route.clone() else {
            return WakeDecision::Refused;
        };
        computer.state = ComputerState::Waking {
            elapsed: Duration::ZERO,
        };
        computer.wake_sent_at = Some(now);
        computer.probe_started_at = Some(now);
        WakeDecision::Send(SendWakePacket {
            mac: computer.listed.wake.mac,
            route,
        })
    }

    /// Whether the list it follows has a computer named `name`.
    #[must_use]
    pub fn follows(&self, name: &PhoneComputerName) -> bool {
        self.computers
            .iter()
            .any(|computer| computer.listed.name == *name)
    }

    /// Takes back a wake whose packet did not go out.
    pub fn wake_not_sent(&mut self, name: &PhoneComputerName) {
        if let Some(computer) = self.computer_mut(name) {
            computer.wake_sent_at = None;
            computer.state = ComputerState::Asleep { since: None };
        }
    }

    #[must_use]
    pub fn home_state(&self) -> HomeState {
        HomeState {
            network: self.network,
            computers: self
                .computers
                .iter()
                .map(|computer| Computer {
                    name: computer.listed.name.clone(),
                    kind: computer.listed.kind.into(),
                    state: computer.state,
                })
                .collect(),
        }
    }

    fn computer_mut(&mut self, name: &PhoneComputerName) -> Option<&mut TrackedComputer> {
        self.computers
            .iter_mut()
            .find(|computer| computer.listed.name == *name)
    }
}

#[cfg(test)]
mod tests {
    use std::{net::Ipv4Addr, time::Duration};

    use mimux_models::{
        LocalNetwork, NetworkInterfaceName,
        phone_computer_list::{PhoneComputerList, PhoneComputerName},
        wake_on_lan::WakePacketRoute,
    };
    use mimux_wire::phone_computer_list::phone_computer_list_from_toml;

    use super::{
        ComputerTracker, PROBE_INTERVAL_IDLE, WAKE_CHECK_INTERVAL, WAKE_WAIT_MAX, WakeDecision,
    };
    use crate::{
        boot_clock::BootInstant,
        home::{ComputerState, PhoneNetwork},
        probe::Reach,
    };

    const HOME_GATEWAY: &str = "02:00:00:00:00:01";
    const CAFE_GATEWAY: &str = "02:00:00:00:00:02";

    fn list() -> PhoneComputerList {
        phone_computer_list_from_toml(&format!(
            r#"
[[computers]]
name = "desk"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "{HOME_GATEWAY}"
addresses = ["192.168.1.10"]

[[computers]]
name = "notebook"
kind = "laptop"
mac = "02:00:00:00:00:0b"
home_gateway_mac = "{HOME_GATEWAY}"
addresses = ["notebook"]
"#
        ))
        .unwrap()
    }

    fn wifi(gateway_mac: &str) -> LocalNetwork {
        LocalNetwork {
            interface: NetworkInterfaceName::try_new("wlan0".to_owned()).unwrap(),
            address: Ipv4Addr::new(192, 168, 1, 20),
            broadcast_address: Ipv4Addr::new(192, 168, 1, 255),
            gateway_mac: Some(gateway_mac.parse().unwrap()),
        }
    }

    fn name(name: &str) -> PhoneComputerName {
        PhoneComputerName::new(name).unwrap()
    }

    fn state_of(tracker: &ComputerTracker, computer: &str) -> ComputerState {
        tracker
            .home_state()
            .computers
            .into_iter()
            .find(|listed| listed.name.as_str() == computer)
            .unwrap()
            .state
    }

    /// Following the list at home, with desk asleep.
    fn at_home_with_desk_asleep(now: BootInstant) -> ComputerTracker {
        let mut tracker = ComputerTracker::default();
        tracker.follow(&list());
        tracker.read_networks(Some(&[wifi(HOME_GATEWAY)]));
        tracker.probes_due(now);
        tracker.probed(&name("desk"), Reach::Silent, now);
        tracker.probed(&name("notebook"), Reach::Answered, now);
        tracker
    }

    #[test]
    fn a_computer_shows_unknown_until_looked_for_then_what_the_look_found() {
        let now = BootInstant::now();
        let mut tracker = ComputerTracker::default();
        tracker.follow(&list());
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Unknown);

        for (reach, state) in [
            (Reach::Answered, ComputerState::Awake),
            (Reach::Silent, ComputerState::Asleep { since: None }),
            (Reach::Inconclusive, ComputerState::Unknown),
        ] {
            tracker.probed(&name("desk"), reach, now);
            assert_eq!(state_of(&tracker, "desk"), state, "{reach:?}");
        }
    }

    #[test]
    fn the_phone_is_home_only_where_a_computers_home_router_is_a_neighbour() {
        let mut tracker = ComputerTracker::default();
        tracker.follow(&list());
        for (networks, expected) in [
            (
                Some(vec![wifi(CAFE_GATEWAY), wifi(HOME_GATEWAY)]),
                PhoneNetwork::Home,
            ),
            (Some(vec![wifi(CAFE_GATEWAY)]), PhoneNetwork::Elsewhere),
            (Some(Vec::new()), PhoneNetwork::Elsewhere),
            (None, PhoneNetwork::Unknown),
        ] {
            tracker.read_networks(networks.as_deref());
            assert_eq!(tracker.home_state().network, expected, "{networks:?}");
        }
    }

    #[test]
    fn a_wake_goes_out_only_from_the_home_network_and_only_for_a_computer_showing_wake() {
        let now = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(now);

        assert!(
            matches!(
                tracker.request_wake(&name("notebook"), now),
                WakeDecision::Ignored
            ),
            "an awake computer shows no Wake"
        );
        assert!(matches!(
            tracker.request_wake(&name("rig"), now),
            WakeDecision::Ignored
        ));

        tracker.read_networks(Some(&[wifi(CAFE_GATEWAY)]));
        assert!(matches!(
            tracker.request_wake(&name("desk"), now),
            WakeDecision::Refused
        ));
        tracker.read_networks(None);
        assert!(matches!(
            tracker.request_wake(&name("desk"), now),
            WakeDecision::Refused
        ));
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Asleep { since: None }
        );

        tracker.read_networks(Some(&[wifi(HOME_GATEWAY)]));
        let packet = match tracker.request_wake(&name("desk"), now) {
            WakeDecision::Send(packet) => Some(packet),
            _ => None,
        };
        let packet = packet.unwrap();
        assert_eq!(packet.mac.to_string(), "02:00:00:00:00:0a");
        assert_eq!(
            packet.route,
            WakePacketRoute::to_broadcast(
                NetworkInterfaceName::try_new("wlan0".to_owned()).unwrap(),
                Ipv4Addr::new(192, 168, 1, 20),
                Ipv4Addr::new(192, 168, 1, 255)
            )
        );
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Waking {
                elapsed: Duration::ZERO
            }
        );
        assert!(
            matches!(
                tracker.request_wake(&name("desk"), now),
                WakeDecision::Ignored
            ),
            "a waking computer is not woken twice"
        );
    }

    #[test]
    fn a_waking_computer_is_looked_for_every_few_seconds_and_wakes_when_it_answers() {
        let start = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(start);
        let sent = start + Duration::from_secs(1);
        tracker.request_wake(&name("desk"), sent);

        let due = |tracker: &mut ComputerTracker, at| {
            tracker
                .probes_due(at)
                .into_iter()
                .map(|request| request.name.as_str().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            due(&mut tracker, sent + WAKE_CHECK_INTERVAL / 2),
            Vec::<String>::new()
        );
        assert_eq!(due(&mut tracker, sent + WAKE_CHECK_INTERVAL), ["desk"]);
        assert_eq!(
            due(&mut tracker, sent + WAKE_CHECK_INTERVAL * 3),
            Vec::<String>::new(),
            "one look at a time"
        );
        tracker.probed(&name("desk"), Reach::Silent, sent + WAKE_CHECK_INTERVAL * 3);
        tracker.tick(sent + Duration::from_secs(12));
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Waking {
                elapsed: Duration::from_secs(12)
            }
        );

        assert_eq!(
            due(&mut tracker, sent + Duration::from_secs(20)),
            ["desk", "notebook"]
        );
        tracker.probed(
            &name("desk"),
            Reach::Answered,
            sent + Duration::from_secs(24),
        );
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Woke {
                after: Duration::from_secs(24)
            }
        );
        tracker.tick(sent + Duration::from_secs(25));
        tracker.probed(
            &name("desk"),
            Reach::Answered,
            sent + Duration::from_secs(40),
        );
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Woke {
                after: Duration::from_secs(24)
            },
            "it keeps saying how long the wake took while it answers"
        );
    }

    #[test]
    fn a_wake_unanswered_for_three_minutes_fails_until_the_computer_answers() {
        let sent = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(sent);
        tracker.request_wake(&name("desk"), sent);

        tracker.tick(sent + WAKE_WAIT_MAX.saturating_sub(Duration::from_secs(1)));
        assert!(matches!(
            state_of(&tracker, "desk"),
            ComputerState::Waking { .. }
        ));
        tracker.tick(sent + WAKE_WAIT_MAX);
        let failed = ComputerState::WakeFailed {
            waited: WAKE_WAIT_MAX,
        };
        assert_eq!(state_of(&tracker, "desk"), failed);

        let later = sent + WAKE_WAIT_MAX + PROBE_INTERVAL_IDLE;
        assert_eq!(tracker.probes_due(later).len(), 2, "back to idle looks");
        tracker.probed(&name("desk"), Reach::Silent, later);
        assert_eq!(state_of(&tracker, "desk"), failed, "the failure stays");
        assert!(matches!(
            tracker.request_wake(&name("desk"), later),
            WakeDecision::Send(_)
        ));
        tracker.wake_not_sent(&name("desk"));
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Asleep { since: None }
        );
        tracker.probed(&name("desk"), Reach::Answered, later);
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Awake);
    }

    #[test]
    fn home_checks_finish_quickly_and_reopening_does_not_queue_duplicate_checks() {
        let now = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(now);
        tracker.look_again();
        let requests = tracker.probes_due(now);
        assert_eq!(requests.len(), 2);
        assert!(
            requests
                .iter()
                .all(|request| request.timeout < Duration::from_secs(1))
        );
        tracker.look_again();
        assert_eq!(tracker.probes_due(now), Vec::new());
        tracker.probed(&name("desk"), Reach::Answered, now);
        assert_eq!(tracker.probes_due(now), Vec::new());
        tracker.read_networks(Some(&[wifi(CAFE_GATEWAY)]));
        tracker.look_again();
        assert_eq!(tracker.probes_due(now)[0].timeout, crate::PROBE_TIMEOUT);
    }

    #[test]
    fn resume_hides_old_answers_and_allows_wake_before_either_answer() {
        let now = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(now);
        tracker.look_again();
        assert_eq!(tracker.probes_due(now).len(), 2);
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Checking);
        assert_eq!(state_of(&tracker, "notebook"), ComputerState::Checking);
        assert!(matches!(
            tracker.request_wake(&name("notebook"), now),
            WakeDecision::Send(_)
        ));
        tracker.probed(&name("notebook"), Reach::Silent, now);
        assert!(matches!(
            state_of(&tracker, "notebook"),
            ComputerState::Waking { .. }
        ));
        tracker.probed(&name("desk"), Reach::Answered, now);
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Awake);
    }

    #[test]
    fn returning_to_the_front_leaves_how_a_wake_ended_behind_but_not_a_wake_in_progress() {
        let sent = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(sent);
        tracker.request_wake(&name("desk"), sent);
        tracker.probed(
            &name("desk"),
            Reach::Answered,
            sent + Duration::from_secs(20),
        );

        tracker.look_again();
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Checking);

        let mut failed = at_home_with_desk_asleep(sent);
        failed.request_wake(&name("desk"), sent);
        failed.tick(sent + WAKE_WAIT_MAX);
        failed.look_again();
        assert_eq!(state_of(&failed, "desk"), ComputerState::Checking);

        let mut waking = at_home_with_desk_asleep(sent);
        waking.request_wake(&name("desk"), sent);
        waking.look_again();
        waking.tick(sent + Duration::from_secs(5));
        assert_eq!(
            state_of(&waking, "desk"),
            ComputerState::Waking {
                elapsed: Duration::from_secs(5)
            }
        );
        assert_eq!(
            waking.probes_due(sent + Duration::from_secs(5)).len(),
            2,
            "every computer is looked for at once"
        );
    }

    #[test]
    fn an_answer_for_an_old_address_cannot_finish_the_replacement_check() {
        let now = BootInstant::now();
        let mut tracker = ComputerTracker::default();
        tracker.follow(&list());
        let old = tracker.probes_due(now).remove(0);
        let edited = phone_computer_list_from_toml(&format!(
            r#"[[computers]]
name = "desk"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "{HOME_GATEWAY}"
addresses = ["desk"]
"#
        ))
        .unwrap();
        tracker.follow(&edited);
        tracker.look_again();
        let current = tracker.probes_due(now).remove(0);
        tracker.finish_probe(&old, Reach::Answered, now);
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Checking);
        tracker.finish_probe(&current, Reach::Silent, now);
        assert_eq!(
            state_of(&tracker, "desk"),
            ComputerState::Asleep { since: None }
        );
    }

    #[test]
    fn reading_the_list_again_keeps_each_unchanged_computers_state() {
        let now = BootInstant::now();
        let mut tracker = at_home_with_desk_asleep(now);
        tracker.request_wake(&name("desk"), now);

        tracker.follow(&list());
        assert!(matches!(
            state_of(&tracker, "desk"),
            ComputerState::Waking { .. }
        ));

        let renamed = phone_computer_list_from_toml(&format!(
            "[[computers]]\nname = \"desk\"\nmac = \"02:00:00:00:00:0c\"\nhome_gateway_mac = \"{HOME_GATEWAY}\"\naddresses = [\"desk\"]\n"
        ))
        .unwrap();
        tracker.follow(&renamed);
        assert_eq!(tracker.home_state().computers.len(), 1);
        assert_eq!(state_of(&tracker, "desk"), ComputerState::Unknown);
    }
}
