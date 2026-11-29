#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

//! This box's IPv4 networks with a default route. On Linux they come from the kernel's routing and
//! neighbour tables under `/proc/self/net`, which describe the network namespace this process runs
//! in, and the interfaces' addresses; other platforms report them unreadable.

use std::{collections::HashMap, net::Ipv4Addr, path::PathBuf};

use anyhow::Context as _;
use mimux_application::ports::{LocalNetworkReader, LocalNetworksError};
use mimux_models::{LocalNetwork, NetworkInterfaceName, wake_on_lan::MacAddress};

/// Where this box's networks come from.
#[derive(Clone, Debug, Default)]
pub enum LocalNetworkSource {
    /// The kernel's tables and the interfaces' addresses.
    #[default]
    System,
    /// A file that lists them in their place, which browser checks write to stand in for a home
    /// network: one network per line, as `interface address broadcast-address gateway-mac`, with
    /// `-` for a gateway whose card address is unresolved.
    Listed(PathBuf),
}

impl LocalNetworkReader for LocalNetworkSource {
    fn read_local_networks(&self) -> Result<Vec<LocalNetwork>, LocalNetworksError> {
        match self {
            Self::System => read(),
            Self::Listed(path) => std::fs::read_to_string(path)
                .with_context(|| format!("reading the networks listed in {}", path.display()))
                .and_then(|listed| listed_networks(&listed)),
        }
        .map_err(LocalNetworksError)
    }
}

/// The networks `listed` names, one per non-empty line, in order.
fn listed_networks(listed: &str) -> anyhow::Result<Vec<LocalNetwork>> {
    listed
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            let [interface, address, broadcast_address, gateway_mac] = fields[..] else {
                anyhow::bail!(
                    "a listed network is `interface address broadcast-address gateway-mac`, not {line:?}"
                );
            };
            Ok(LocalNetwork {
                interface: NetworkInterfaceName::try_new(interface.to_owned())
                    .with_context(|| format!("reading the interface of {line:?}"))?,
                address: address
                    .parse()
                    .with_context(|| format!("reading the address of {line:?}"))?,
                broadcast_address: broadcast_address
                    .parse()
                    .with_context(|| format!("reading the broadcast address of {line:?}"))?,
                gateway_mac: match gateway_mac {
                    "-" => None,
                    mac => Some(
                        mac.parse()
                            .with_context(|| format!("reading the gateway's card address of {line:?}"))?,
                    ),
                },
            })
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn read() -> anyhow::Result<Vec<LocalNetwork>> {
    let routes = std::fs::read_to_string("/proc/self/net/route")
        .context("reading the routing table at /proc/self/net/route")?;
    let neighbours = std::fs::read_to_string("/proc/self/net/arp")
        .context("reading the neighbour table at /proc/self/net/arp")?;
    let addresses = if_addrs::get_if_addrs()
        .context("listing this box's interfaces")?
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
    Ok(local_networks(
        &default_routes(&routes),
        &resolved_neighbours(&neighbours),
        &addresses,
    ))
}

#[cfg(not(target_os = "linux"))]
fn read() -> anyhow::Result<Vec<LocalNetwork>> {
    anyhow::bail!("this box reads its default gateways only on Linux")
}

/// A default route of the routing table.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DefaultRoute {
    interface: String,
    gateway: Ipv4Addr,
    metric: u32,
}

/// An IPv4 address an interface holds.
#[derive(Clone, Debug, Eq, PartialEq)]
struct InterfaceAddress {
    interface: String,
    address: Ipv4Addr,
    netmask: Ipv4Addr,
}

impl InterfaceAddress {
    /// The subnet's all-ones address, which the kernel routes as its broadcast whether or not the
    /// interface names a broadcast address, or the limited broadcast on a subnet too small to have
    /// one. Interface listings report an address without a broadcast address of its own as its
    /// broadcast address, so theirs is not used.
    fn broadcast_address(&self) -> Ipv4Addr {
        if self.netmask.to_bits().leading_ones() >= 31 {
            return Ipv4Addr::BROADCAST;
        }
        Ipv4Addr::from_bits(self.address.to_bits() | !self.netmask.to_bits())
    }
}

const ROUTE_UP: u32 = 0x1;
const ROUTE_GATEWAY: u32 = 0x2;
/// The neighbour entry holds a resolved card address.
const NEIGHBOUR_COMPLETE: u32 = 0x2;
const NEIGHBOUR_HARDWARE_ETHERNET: u32 = 0x1;

/// The usable default routes of `/proc/net/route`, lowest metric first, as the kernel prefers
/// them. Its addresses are hexadecimal in the kernel's byte order, so they are read back in this
/// machine's order.
fn default_routes(table: &str) -> Vec<DefaultRoute> {
    let mut routes = table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            let [
                interface,
                destination,
                gateway,
                flags,
                _,
                _,
                metric,
                mask,
                ..,
            ] = fields[..]
            else {
                return None;
            };
            let flags = u32::from_str_radix(flags, 16).ok()?;
            let is_default = destination == "00000000" && mask == "00000000";
            let usable = flags & (ROUTE_UP | ROUTE_GATEWAY) == ROUTE_UP | ROUTE_GATEWAY;
            (is_default && usable).then_some(())?;
            Some(DefaultRoute {
                interface: interface.to_owned(),
                gateway: Ipv4Addr::from(u32::from_str_radix(gateway, 16).ok()?.to_ne_bytes()),
                metric: metric.parse().ok()?,
            })
        })
        .collect::<Vec<_>>();
    routes.sort_by_key(|route| route.metric);
    routes
}

/// The Ethernet card addresses `/proc/net/arp` has resolved, by IPv4 address and interface.
fn resolved_neighbours(table: &str) -> HashMap<(Ipv4Addr, String), MacAddress> {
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
            Some((
                (address.parse().ok()?, interface.to_owned()),
                mac.parse().ok()?,
            ))
        })
        .collect()
}

/// Each default route's network: the route's interface, its address on the gateway's subnet, or
/// its first address when none holds the gateway, and that address's broadcast address. A route
/// whose interface holds no IPv4 address is left out.
fn local_networks(
    routes: &[DefaultRoute],
    neighbours: &HashMap<(Ipv4Addr, String), MacAddress>,
    addresses: &[InterfaceAddress],
) -> Vec<LocalNetwork> {
    routes
        .iter()
        .filter_map(|route| {
            let on_interface = || {
                addresses
                    .iter()
                    .filter(|address| address.interface == route.interface)
            };
            let address = on_interface()
                .find(|address| {
                    address.address.to_bits() & address.netmask.to_bits()
                        == route.gateway.to_bits() & address.netmask.to_bits()
                })
                .or_else(|| on_interface().next())?;
            let interface = NetworkInterfaceName::try_new(route.interface.clone()).ok()?;
            Some(LocalNetwork {
                interface,
                address: address.address,
                broadcast_address: address.broadcast_address(),
                gateway_mac: neighbours
                    .get(&(route.gateway, route.interface.clone()))
                    .copied(),
            })
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    /// Two default routes, the Wi-Fi one preferred, one host route, and a route that is down.
    fn route_table() -> String {
        let gateway = |address: Ipv4Addr| format!("{:08X}", u32::from_ne_bytes(address.octets()));
        let home = gateway(Ipv4Addr::new(192, 168, 1, 1));
        format!(
            "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
             eth0\t00000000\t{home}\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
             wlan0\t00000000\t{home}\t0003\t0\t0\t50\t00000000\t0\t0\t0\n\
             eth0\t0001A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n\
             eth1\t00000000\t{other}\t0002\t0\t0\t10\t00000000\t0\t0\t0\n",
            other = gateway(Ipv4Addr::new(10, 0, 0, 1)),
        )
    }

    const NEIGHBOUR_TABLE: &str = "\
IP address       HW type     Flags       HW address            Mask     Device
192.168.1.1      0x1         0x2         02:00:00:00:00:01     *        eth0
192.168.1.1      0x1         0x0         00:00:00:00:00:00     *        wlan0
192.168.1.30     0x1         0x6         02:00:00:00:00:1e     *        eth0
10.0.0.1         0x20        0x2         02:00:00:00:00:02     *        ib0
";

    fn address(interface: &str, address: [u8; 4], prefix: u32) -> InterfaceAddress {
        InterfaceAddress {
            interface: interface.to_owned(),
            address: Ipv4Addr::from(address),
            netmask: Ipv4Addr::from_bits(u32::MAX.checked_shl(32 - prefix).unwrap_or(0)),
        }
    }

    #[test]
    fn default_routes_come_lowest_metric_first_with_their_gateways() {
        let routes = default_routes(&route_table());

        assert_eq!(
            routes,
            [
                DefaultRoute {
                    interface: "wlan0".to_owned(),
                    gateway: Ipv4Addr::new(192, 168, 1, 1),
                    metric: 50,
                },
                DefaultRoute {
                    interface: "eth0".to_owned(),
                    gateway: Ipv4Addr::new(192, 168, 1, 1),
                    metric: 100,
                },
            ]
        );
    }

    #[test]
    fn only_resolved_ethernet_neighbours_name_a_card() {
        let neighbours = resolved_neighbours(NEIGHBOUR_TABLE);

        assert_eq!(neighbours.len(), 2);
        assert_eq!(
            neighbours.get(&(Ipv4Addr::new(192, 168, 1, 1), "eth0".to_owned())),
            Some(&"02:00:00:00:00:01".parse().unwrap())
        );
        assert_eq!(
            neighbours.get(&(Ipv4Addr::new(192, 168, 1, 1), "wlan0".to_owned())),
            None
        );
    }

    #[test]
    fn each_routes_network_takes_the_interface_address_on_the_gateways_subnet() {
        let addresses = [
            address("eth0", [172, 17, 0, 1], 16),
            address("eth0", [192, 168, 1, 20], 24),
            address("wlan0", [192, 168, 1, 21], 24),
            address("eth2", [10, 1, 0, 5], 16),
            address("ppp0", [100, 64, 0, 9], 32),
        ];
        let routes = [
            DefaultRoute {
                interface: "wlan0".to_owned(),
                gateway: Ipv4Addr::new(192, 168, 1, 1),
                metric: 50,
            },
            DefaultRoute {
                interface: "eth0".to_owned(),
                gateway: Ipv4Addr::new(192, 168, 1, 1),
                metric: 100,
            },
            DefaultRoute {
                interface: "eth2".to_owned(),
                gateway: Ipv4Addr::new(10, 2, 0, 1),
                metric: 200,
            },
            DefaultRoute {
                interface: "tun0".to_owned(),
                gateway: Ipv4Addr::new(10, 8, 0, 1),
                metric: 300,
            },
            DefaultRoute {
                interface: "ppp0".to_owned(),
                gateway: Ipv4Addr::new(100, 64, 0, 1),
                metric: 400,
            },
        ];

        let networks = local_networks(&routes, &resolved_neighbours(NEIGHBOUR_TABLE), &addresses);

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
        assert_eq!(
            summary,
            [
                (
                    "wlan0",
                    Ipv4Addr::new(192, 168, 1, 21),
                    Ipv4Addr::new(192, 168, 1, 255),
                    None
                ),
                (
                    "eth0",
                    Ipv4Addr::new(192, 168, 1, 20),
                    Ipv4Addr::new(192, 168, 1, 255),
                    Some("02:00:00:00:00:01".to_owned())
                ),
                (
                    "eth2",
                    Ipv4Addr::new(10, 1, 0, 5),
                    Ipv4Addr::new(10, 1, 255, 255),
                    None
                ),
                (
                    "ppp0",
                    Ipv4Addr::new(100, 64, 0, 9),
                    Ipv4Addr::BROADCAST,
                    None
                ),
            ]
        );
    }

    #[test]
    fn a_listed_network_reads_its_fields_and_a_malformed_line_is_refused() {
        let networks = listed_networks(
            "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:01\n\neth0 192.0.2.20 192.0.2.255 -\n",
        )
        .unwrap();
        assert_eq!(
            networks,
            [
                LocalNetwork {
                    interface: NetworkInterfaceName::try_new("lo".to_owned()).unwrap(),
                    address: Ipv4Addr::LOCALHOST,
                    broadcast_address: Ipv4Addr::new(127, 255, 255, 255),
                    gateway_mac: Some(MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01])),
                },
                LocalNetwork {
                    interface: NetworkInterfaceName::try_new("eth0".to_owned()).unwrap(),
                    address: Ipv4Addr::new(192, 0, 2, 20),
                    broadcast_address: Ipv4Addr::new(192, 0, 2, 255),
                    gateway_mac: None,
                },
            ]
        );
        for malformed in [
            "lo 127.0.0.1 127.255.255.255",
            "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:01 extra",
            "lo 127.0.0.1 broadcast 02:00:00:00:00:01",
            "lo 127.0.0.1 127.255.255.255 router",
        ] {
            assert!(listed_networks(malformed).is_err(), "{malformed}");
        }
    }
}
