//! Whether this box can wake a configured host over Wake-on-LAN now, and the network its packet
//! leaves on.
//!
//! A wake packet is a broadcast, so it reaches the host only from the host's own network. Private
//! networks repeat the same few address ranges, so the host's home network is told apart by the
//! card address of its default gateway, its router, which this box finds in its neighbour table.

use std::{
    collections::HashMap,
    fmt::{self, Display, Formatter},
    net::Ipv4Addr,
};

use thiserror::Error;

use super::RemoteHost;
use crate::wake_on_lan::{MacAddress, WakePacketRoute};

/// What waking a host takes: the address of its card that listens for the packet, and the card
/// address of its home network's default gateway.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemoteHostWakeTarget {
    pub mac: MacAddress,
    pub home_gateway_mac: MacAddress,
}

/// The wake targets of configured machines, this one and its hosts, at most one each.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RemoteHostWakeTargets(HashMap<RemoteHost, RemoteHostWakeTarget>);

#[derive(Debug, Error, Eq, PartialEq)]
pub enum RemoteHostWakeTargetsError {
    #[error("names `{0}`, which is neither `remote.name` nor one of `remote.hosts`")]
    UnknownHost(RemoteHost),
    #[error("names `{0}` twice")]
    Repeated(RemoteHost),
}

impl RemoteHostWakeTargets {
    /// Checks that each target's machine is one of `configured` and has no other target.
    pub fn try_new(
        targets: impl IntoIterator<Item = (RemoteHost, RemoteHostWakeTarget)>,
        configured: &[RemoteHost],
    ) -> Result<Self, RemoteHostWakeTargetsError> {
        let mut checked = HashMap::new();
        for (host, target) in targets {
            if !configured.contains(&host) {
                return Err(RemoteHostWakeTargetsError::UnknownHost(host));
            }
            if checked.contains_key(&host) {
                return Err(RemoteHostWakeTargetsError::Repeated(host));
            }
            checked.insert(host, target);
        }
        Ok(Self(checked))
    }

    #[must_use]
    pub fn get(&self, host: &RemoteHost) -> Option<&RemoteHostWakeTarget> {
        self.0.get(host)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// A network interface's name, such as `eth0`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct NetworkInterfaceName(String);

#[derive(Debug, Error, Eq, PartialEq)]
#[error("a network interface's name is not empty and holds no whitespace or `/`")]
pub struct NetworkInterfaceNameError;

impl NetworkInterfaceName {
    pub fn try_new(name: String) -> Result<Self, NetworkInterfaceNameError> {
        if name.is_empty()
            || name.contains(|character: char| character.is_whitespace() || character == '/')
        {
            return Err(NetworkInterfaceNameError);
        }
        Ok(Self(name))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for NetworkInterfaceName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One of this box's IPv4 networks with a default route: the interface, the interface's address on
/// the gateway's subnet and that subnet's broadcast address, and the gateway's card address,
/// absent until this box resolved it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalNetwork {
    pub interface: NetworkInterfaceName,
    pub address: Ipv4Addr,
    pub broadcast_address: Ipv4Addr,
    pub gateway_mac: Option<MacAddress>,
}

/// Why this box does not send a host's wake packet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostWakeRefusal {
    /// This box's configuration gives the host no wake target.
    Unconfigured,
    /// Every default gateway this box knows is another network's, so the packet would not reach
    /// the host.
    OtherNetwork,
    /// This box has no default gateway whose card address it knows, so it cannot tell whether it
    /// is on the host's home network.
    NetworkUnknown,
}

impl Display for RemoteHostWakeRefusal {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Unconfigured => "its configuration gives the host no wake target",
            Self::OtherNetwork => "it is on a network other than the host's home network",
            Self::NetworkUnknown => "it cannot tell which network it is on",
        })
    }
}

/// Whether this box can send a host's wake packet now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteHostWake {
    Ready,
    Refused(RemoteHostWakeRefusal),
}

impl Default for RemoteHostWake {
    fn default() -> Self {
        Self::Refused(RemoteHostWakeRefusal::Unconfigured)
    }
}

impl RemoteHostWakeTarget {
    /// The first of `networks` whose default gateway is the host's home gateway, from the
    /// interface's address to its subnet's broadcast address.
    pub fn route(
        &self,
        networks: &[LocalNetwork],
    ) -> Result<WakePacketRoute, RemoteHostWakeRefusal> {
        if let Some(home) = networks
            .iter()
            .find(|network| network.gateway_mac == Some(self.home_gateway_mac))
        {
            return Ok(WakePacketRoute::to_broadcast(
                home.interface.clone(),
                home.address,
                home.broadcast_address,
            ));
        }
        Err(
            if networks.iter().any(|network| network.gateway_mac.is_some()) {
                RemoteHostWakeRefusal::OtherNetwork
            } else {
                RemoteHostWakeRefusal::NetworkUnknown
            },
        )
    }
}

impl RemoteHostWake {
    /// Whether this box's networks show it is on another network than the host's home network,
    /// whose addresses there may be other machines' here.
    #[must_use]
    pub const fn is_away_from_home_network(self) -> bool {
        matches!(self, Self::Refused(RemoteHostWakeRefusal::OtherNetwork))
    }

    /// Whether a host with `target`, or with none, can be woken from `networks`.
    #[must_use]
    pub fn from_networks(target: Option<&RemoteHostWakeTarget>, networks: &[LocalNetwork]) -> Self {
        match target.map(|target| target.route(networks)) {
            Some(Ok(_)) => Self::Ready,
            Some(Err(refusal)) => Self::Refused(refusal),
            None => Self::Refused(RemoteHostWakeRefusal::Unconfigured),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const HOME_GATEWAY: MacAddress = MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]);
    const CAFE_GATEWAY: MacAddress = MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x02]);

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn target() -> RemoteHostWakeTarget {
        RemoteHostWakeTarget {
            mac: MacAddress::from_octets([0x02, 0, 0, 0, 0, 0xaa]),
            home_gateway_mac: HOME_GATEWAY,
        }
    }

    fn network(
        interface: &str,
        subnet_prefix_octets: [u8; 3],
        gateway_mac: Option<MacAddress>,
    ) -> LocalNetwork {
        let [first, second, third] = subnet_prefix_octets;
        LocalNetwork {
            interface: NetworkInterfaceName::try_new(interface.to_owned()).unwrap(),
            address: Ipv4Addr::new(first, second, third, 20),
            broadcast_address: Ipv4Addr::new(first, second, third, 255),
            gateway_mac,
        }
    }

    #[test]
    fn the_packet_leaves_on_the_first_network_whose_gateway_is_the_hosts_home_gateway() {
        let networks = [
            network("wlan0", [198, 51, 100], Some(CAFE_GATEWAY)),
            network("eth0", [192, 0, 2], Some(HOME_GATEWAY)),
            network("eth1", [203, 0, 113], Some(HOME_GATEWAY)),
        ];

        let route = target().route(&networks).unwrap();

        assert_eq!(
            route,
            WakePacketRoute::to_broadcast(
                NetworkInterfaceName::try_new("eth0".to_owned()).unwrap(),
                Ipv4Addr::new(192, 0, 2, 20),
                Ipv4Addr::new(192, 0, 2, 255)
            )
        );
        assert_eq!(
            RemoteHostWake::from_networks(Some(&target()), &networks),
            RemoteHostWake::Ready
        );
    }

    #[test]
    fn a_box_away_from_home_refuses_and_one_that_cannot_tell_says_so() {
        for (networks, refusal) in [
            (
                vec![
                    network("wlan0", [198, 51, 100], Some(CAFE_GATEWAY)),
                    network("eth0", [192, 0, 2], None),
                ],
                RemoteHostWakeRefusal::OtherNetwork,
            ),
            (
                vec![network("eth0", [192, 0, 2], None)],
                RemoteHostWakeRefusal::NetworkUnknown,
            ),
            (Vec::new(), RemoteHostWakeRefusal::NetworkUnknown),
        ] {
            assert_eq!(target().route(&networks), Err(refusal), "{networks:?}");
            assert_eq!(
                RemoteHostWake::from_networks(Some(&target()), &networks),
                RemoteHostWake::Refused(refusal)
            );
        }
        assert_eq!(
            RemoteHostWake::from_networks(
                None,
                &[network("eth0", [192, 0, 2], Some(HOME_GATEWAY))]
            ),
            RemoteHostWake::Refused(RemoteHostWakeRefusal::Unconfigured)
        );
    }

    #[test]
    fn wake_targets_name_configured_hosts_once_each() {
        let configured = [host("desktop"), host("laptop")];

        let targets =
            RemoteHostWakeTargets::try_new([(host("desktop"), target())], &configured).unwrap();
        assert_eq!(targets.get(&host("desktop")), Some(&target()));
        assert_eq!(targets.get(&host("laptop")), None);

        assert_eq!(
            RemoteHostWakeTargets::try_new([(host("server"), target())], &configured),
            Err(RemoteHostWakeTargetsError::UnknownHost(host("server")))
        );
        assert_eq!(
            RemoteHostWakeTargets::try_new(
                [(host("desktop"), target()), (host("desktop"), target())],
                &configured
            ),
            Err(RemoteHostWakeTargetsError::Repeated(host("desktop")))
        );
    }
}
