use std::{collections::BTreeSet, net::IpAddr};

use mimux_models::connections::TailscaleNodeAddresses;

use super::{AccessRoutes, ListenerAddressChoice};
use crate::webtransport::test_support::StandInLanAddresses;

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn addresses<const N: usize>(texts: [&str; N]) -> BTreeSet<IpAddr> {
    texts.into_iter().map(address).collect()
}

fn lan_addresses() -> StandInLanAddresses {
    StandInLanAddresses::new(vec![address("192.168.1.20"), address("10.0.0.7")])
}

fn tailscale_addresses() -> TailscaleNodeAddresses {
    TailscaleNodeAddresses::from_reported([
        address("100.101.102.103"),
        address("fd7a:115c:a1e0::3"),
    ])
}

const ROUTED: ListenerAddressChoice = ListenerAddressChoice::Routed {
    loopback: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
};

#[test]
fn without_access_routes_the_listener_binds_only_loopback() {
    assert_eq!(
        ROUTED.addresses(&AccessRoutes::default(), &lan_addresses()),
        addresses(["127.0.0.1", "::1"])
    );
}

#[test]
fn the_http_listeners_own_loopback_address_is_bound_too() {
    let choice = ListenerAddressChoice::Routed {
        loopback: address("127.0.0.5"),
    };
    assert_eq!(choice.primary(), address("127.0.0.5"));
    assert_eq!(
        choice.addresses(&AccessRoutes::default(), &lan_addresses()),
        addresses(["127.0.0.1", "127.0.0.5", "::1"])
    );
}

#[test]
fn each_enabled_route_adds_only_its_own_addresses() {
    let lan_addresses = lan_addresses();
    let tailscale = AccessRoutes {
        tailscale_serve: Some(tailscale_addresses()),
        lan: false,
    };
    assert_eq!(
        ROUTED.addresses(&tailscale, &lan_addresses),
        addresses(["127.0.0.1", "::1", "100.101.102.103", "fd7a:115c:a1e0::3"])
    );
    let lan = AccessRoutes {
        tailscale_serve: None,
        lan: true,
    };
    assert_eq!(
        ROUTED.addresses(&lan, &lan_addresses),
        addresses(["127.0.0.1", "::1", "192.168.1.20", "10.0.0.7"])
    );
    let both = AccessRoutes {
        tailscale_serve: Some(tailscale_addresses()),
        lan: true,
    };
    assert_eq!(
        ROUTED.addresses(&both, &lan_addresses),
        addresses([
            "127.0.0.1",
            "::1",
            "100.101.102.103",
            "fd7a:115c:a1e0::3",
            "192.168.1.20",
            "10.0.0.7"
        ])
    );
}

#[test]
fn an_enabled_route_without_addresses_binds_nothing_more() {
    let both = AccessRoutes {
        tailscale_serve: Some(TailscaleNodeAddresses::default()),
        lan: true,
    };
    assert_eq!(
        ROUTED.addresses(&both, &StandInLanAddresses::default()),
        addresses(["127.0.0.1", "::1"])
    );
}

#[test]
fn a_fixed_address_is_bound_alone_whatever_routes_are_enabled() {
    let choice = ListenerAddressChoice::Fixed(address("::"));
    let both = AccessRoutes {
        tailscale_serve: Some(tailscale_addresses()),
        lan: true,
    };
    assert!(!choice.follows_routes());
    assert_eq!(choice.addresses(&both, &lan_addresses()), addresses(["::"]));
}
