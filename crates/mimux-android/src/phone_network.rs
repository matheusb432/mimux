//! The phone's networks as the wake decision reads them, from the kernel's neighbour table and the
//! interfaces' addresses.
//!
//! Android keeps each network's default route in a routing table of its own, which
//! `/proc/net/route` does not show, so each resolved neighbour on an interface stands in for that
//! network's gateway: the home router's card answers only on the home network.

use std::{io, net::Ipv4Addr};

use mimux_models::{LocalNetwork, NetworkInterfaceName, wake_on_lan::MacAddress};

const NEIGHBOUR_TABLE_PATH: &str = "/proc/net/arp";
/// The neighbour entry holds a resolved card address.
const NEIGHBOUR_COMPLETE: u32 = 0x2;
const NEIGHBOUR_HARDWARE_ETHERNET: u32 = 0x1;

/// The phone's networks, one for each resolved neighbour on an interface with an IPv4 address on
/// the neighbour's subnet. Android 10 and later deny apps the neighbour table, which this reports
/// as an error.
pub fn read_phone_networks() -> Result<Vec<LocalNetwork>, ReadPhoneNetworksError> {
    let neighbours = std::fs::read_to_string(NEIGHBOUR_TABLE_PATH)
        .map_err(ReadPhoneNetworksError::Neighbours)?;
    let addresses = if_addrs::get_if_addrs()
        .map_err(ReadPhoneNetworksError::Interfaces)?
        .into_iter()
        .filter_map(|interface| match interface.addr {
            if_addrs::IfAddr::V4(address) => Some(InterfaceAddress {
                interface: interface.name,
                address: address.ip,
                netmask: address.netmask,
            }),
            if_addrs::IfAddr::V6(_) => None,
        })
        .collect::<Vec<_>>();
    Ok(phone_networks(
        &resolved_neighbours(&neighbours),
        &addresses,
    ))
}

#[derive(Debug, thiserror::Error)]
pub enum ReadPhoneNetworksError {
    #[error("cannot read the neighbour table at {NEIGHBOUR_TABLE_PATH}: {0}")]
    Neighbours(#[source] io::Error),
    #[error("cannot list the phone's interfaces: {0}")]
    Interfaces(#[source] io::Error),
}

/// A neighbour whose card address the kernel resolved.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Neighbour {
    address: Ipv4Addr,
    interface: String,
    mac: MacAddress,
}

/// An IPv4 address an interface holds.
#[derive(Clone, Debug, Eq, PartialEq)]
struct InterfaceAddress {
    interface: String,
    address: Ipv4Addr,
    netmask: Ipv4Addr,
}

impl InterfaceAddress {
    fn holds_subnet_of(&self, address: Ipv4Addr) -> bool {
        let mask = self.netmask.to_bits();
        self.address.to_bits() & mask == address.to_bits() & mask
    }

    /// The subnet's all-ones address, or the limited broadcast on a subnet too small to have one.
    fn broadcast_address(&self) -> Ipv4Addr {
        if self.netmask.to_bits().leading_ones() >= 31 {
            return Ipv4Addr::BROADCAST;
        }
        Ipv4Addr::from_bits(self.address.to_bits() | !self.netmask.to_bits())
    }
}

/// The resolved Ethernet neighbours of a `/proc/net/arp` table.
fn resolved_neighbours(table: &str) -> Vec<Neighbour> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            let [address, hardware, flags, mac, _, interface] = fields[..] else {
                return None;
            };
            let hex = |field: &str| u32::from_str_radix(field.trim_start_matches("0x"), 16).ok();
            let resolved = hex(flags)? & NEIGHBOUR_COMPLETE != 0
                && hex(hardware)? == NEIGHBOUR_HARDWARE_ETHERNET;
            resolved.then_some(())?;
            Some(Neighbour {
                address: address.parse().ok()?,
                interface: interface.to_owned(),
                mac: mac.parse().ok()?,
            })
        })
        .collect()
}

fn phone_networks(neighbours: &[Neighbour], addresses: &[InterfaceAddress]) -> Vec<LocalNetwork> {
    neighbours
        .iter()
        .filter_map(|neighbour| {
            let address = addresses.iter().find(|address| {
                address.interface == neighbour.interface
                    && address.holds_subnet_of(neighbour.address)
            })?;
            Some(LocalNetwork {
                interface: NetworkInterfaceName::try_new(neighbour.interface.clone()).ok()?,
                address: address.address,
                broadcast_address: address.broadcast_address(),
                gateway_mac: Some(neighbour.mac),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::{InterfaceAddress, phone_networks, resolved_neighbours};

    const NEIGHBOUR_TABLE: &str = "\
IP address       HW type     Flags       HW address            Mask     Device
192.168.1.1      0x1         0x2         02:00:00:00:00:01     *        wlan0
192.168.1.30     0x1         0x0         00:00:00:00:00:00     *        wlan0
192.168.1.31     0x1         0x2         02:00:00:00:00:1f     *        wlan0
10.0.0.1         0x1         0x2         02:00:00:00:00:02     *        rmnet0
172.16.0.1       0x20        0x2         02:00:00:00:00:03     *        ib0
";

    fn address(interface: &str, address: [u8; 4], prefix: u32) -> InterfaceAddress {
        InterfaceAddress {
            interface: interface.to_owned(),
            address: Ipv4Addr::from(address),
            netmask: Ipv4Addr::from_bits(u32::MAX.checked_shl(32 - prefix).unwrap_or(0)),
        }
    }

    #[test]
    fn each_resolved_neighbour_on_an_addressed_interface_is_a_network_to_broadcast_on() {
        let addresses = [
            address("wlan0", [192, 168, 1, 20], 24),
            address("tun0", [100, 64, 0, 9], 32),
        ];

        let networks = phone_networks(&resolved_neighbours(NEIGHBOUR_TABLE), &addresses);

        let summary = networks
            .iter()
            .map(|network| {
                (
                    network.interface.as_str(),
                    network.address,
                    network.broadcast_address,
                    network.gateway_mac.map(|mac| mac.to_string()),
                )
            })
            .collect::<Vec<_>>();
        let wifi = |mac: &str| {
            (
                "wlan0",
                Ipv4Addr::new(192, 168, 1, 20),
                Ipv4Addr::new(192, 168, 1, 255),
                Some(mac.to_owned()),
            )
        };
        assert_eq!(
            summary,
            [wifi("02:00:00:00:00:01"), wifi("02:00:00:00:00:1f")],
            "unresolved neighbours, other hardware, and interfaces without an address are left out"
        );
    }

    #[test]
    fn a_phone_with_wi_fi_off_has_no_networks() {
        let addresses = [address("tun0", [100, 64, 0, 9], 32)];
        assert_eq!(
            phone_networks(&resolved_neighbours(NEIGHBOUR_TABLE), &addresses),
            Vec::new()
        );
    }
}
