//! What a page and a home phone's wake relay say over a WebTransport session: the
//! computers the phone wakes and what each is doing, and how a wake the page asked for went.
//!
//! A page opens a session at [`PHONE_RELAY_SESSION_PATH`] and drives it. On a watch stream it
//! sends a hello, then reads while it shows the computers, more often during the initial checks;
//! the relay answers the hello with its certificates and its state, and each read with its state,
//! preceded by its certificates when they changed. On a wake stream the page sends one wake and the
//! relay answers one outcome.

use std::{collections::HashSet, net::SocketAddrV4, time::Duration};

use crate::{
    connections::wake_relay::WakeRelayCertificates,
    phone_computer_list::{PhoneComputerKind, PhoneComputerName, RepeatedPhoneComputerName},
};

/// The protocol version this build speaks.
pub const PHONE_RELAY_PROTOCOL: u32 = 1;

/// The path of the relay's WebTransport sessions.
pub const PHONE_RELAY_SESSION_PATH: &str = "/relay";

/// The path at which the relay's HTTP listener lists its certificates.
pub const PHONE_RELAY_CERTIFICATES_PATH: &str = "/certificates";

/// How often a page follows up while the phone checks the computers' initial state.
pub const PHONE_RELAY_CHECKING_READ_INTERVAL: Duration = Duration::from_millis(150);

/// How often a page showing the computers asks for their state after the checks finish.
pub const PHONE_RELAY_READ_INTERVAL: Duration = Duration::from_secs(2);

/// How long a page waits for the answer to a read before it counts the session lost.
pub const PHONE_RELAY_READ_ANSWER_WAIT_MAX: Duration = Duration::from_secs(6);

/// How long a computer usually takes to answer after a wake, which a waking progress fills
/// towards.
pub const PHONE_WAKE_DURATION_TYPICAL: Duration = Duration::from_secs(30);

/// Whether the phone is on the computers' network, the only one a wake reaches them from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneNetwork {
    Home,
    Elsewhere,
    /// The phone cannot read what it needs to tell.
    Unknown,
}

/// What a computer the phone wakes is doing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneComputerState {
    Awake,
    /// The phone is checking its addresses.
    Checking,
    /// The phone could not try any of its addresses.
    Unknown,
    /// Asleep or off.
    Asleep,
    /// A wake went out `elapsed` ago and the computer has not answered yet.
    Waking {
        elapsed: Duration,
    },
    /// It answered `after` its wake went out.
    Woke {
        after: Duration,
    },
    /// It did not answer within `waited` of its wake.
    WakeFailed {
        waited: Duration,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneRelayComputer {
    pub name: PhoneComputerName,
    pub kind: PhoneComputerKind,
    pub state: PhoneComputerState,
}

/// The phone's computers in its list's order, each name once, and its network.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneRelayState {
    network: PhoneNetwork,
    computers: Vec<PhoneRelayComputer>,
}

impl PhoneRelayState {
    /// # Errors
    ///
    /// Returns an error when two computers share a name.
    pub fn try_new(
        network: PhoneNetwork,
        computers: Vec<PhoneRelayComputer>,
    ) -> Result<Self, RepeatedPhoneComputerName> {
        let mut names = HashSet::with_capacity(computers.len());
        for (index, computer) in computers.iter().enumerate() {
            if !names.insert(&computer.name) {
                return Err(RepeatedPhoneComputerName {
                    position: index + 1,
                    name: computer.name.clone(),
                });
            }
        }
        Ok(Self { network, computers })
    }

    #[must_use]
    pub const fn network(&self) -> PhoneNetwork {
        self.network
    }

    #[must_use]
    pub fn computers(&self) -> &[PhoneRelayComputer] {
        &self.computers
    }
}

/// The relay's certificates and the address its listener has, which `GET`
/// [`PHONE_RELAY_CERTIFICATES_PATH`] and a session's certificates frame carry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneRelayCertificates {
    pub listen: SocketAddrV4,
    pub certificates: WakeRelayCertificates,
}

/// How a wake a page asked for went.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneWakeOutcome {
    /// Its packets are on their way, and it shows as waking.
    Sending,
    /// The phone is not on the computer's home network, or cannot tell, so nothing went out.
    Refused,
    /// It is awake, waking, or just woke.
    NotAsleep,
    /// The phone's list has no computer by that name.
    NoSuchComputer,
    /// The relay took as many wakes as it allows for now; whole seconds on the wire, at least one.
    TooMany { retry_after: Duration },
}

/// What a page sends the relay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PhoneRelayClientFrame {
    /// Opens a watch stream in the protocol version the page speaks.
    Hello { protocol: u32 },
    /// Asks for the state, which makes the phone look for its computers.
    Read,
    /// Opens a wake stream for the named computer.
    Wake { computer: PhoneComputerName },
}

/// What the relay sends a page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PhoneRelayServerFrame {
    Certificates(PhoneRelayCertificates),
    State(PhoneRelayState),
    /// The relay speaks another protocol version, `protocol`, and ends the stream.
    Unsupported {
        protocol: u32,
    },
    WakeOutcome(PhoneWakeOutcome),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(name: &str) -> PhoneRelayComputer {
        PhoneRelayComputer {
            name: PhoneComputerName::new(name).unwrap(),
            kind: PhoneComputerKind::Desktop,
            state: PhoneComputerState::Awake,
        }
    }

    #[test]
    fn a_state_names_each_computer_once() {
        let state =
            PhoneRelayState::try_new(PhoneNetwork::Home, vec![computer("tower"), computer("gus")])
                .unwrap();
        assert_eq!(state.computers().len(), 2);
        assert_eq!(
            PhoneRelayState::try_new(
                PhoneNetwork::Home,
                vec![computer("tower"), computer("gus"), computer("tower")],
            ),
            Err(RepeatedPhoneComputerName {
                position: 3,
                name: PhoneComputerName::new("tower").unwrap(),
            })
        );
    }
}
