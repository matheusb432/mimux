use std::{collections::BTreeSet, net::IpAddr};

use mimux_models::connections::TailscaleNodeAddresses;

use super::ListenerAddressChoice;

fn address(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn addresses<const N: usize>(texts: [&str; N]) -> BTreeSet<IpAddr> {
    texts.into_iter().map(address).collect()
}

fn tailscale_addresses() -> TailscaleNodeAddresses {
    TailscaleNodeAddresses::from_reported([
        address("100.101.102.103"),
        address("fd7a:115c:a1e0::3"),
    ])
}

const ROUTED: ListenerAddressChoice = ListenerAddressChoice::Routed {
    proxy_stream_ip: None,
    loopback: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
};

#[test]
fn without_access_routes_the_listener_binds_only_loopback() {
    assert_eq!(ROUTED.addresses(None), addresses(["127.0.0.1", "::1"]));
}

#[test]
fn the_http_listeners_own_loopback_address_is_bound_too() {
    let choice = ListenerAddressChoice::Routed {
        proxy_stream_ip: None,
        loopback: address("127.0.0.5"),
    };
    assert_eq!(choice.primary(), address("127.0.0.5"));
    assert_eq!(
        choice.addresses(None),
        addresses(["127.0.0.1", "127.0.0.5", "::1"])
    );
}

#[test]
fn direct_proxy_streams_keep_loopback_and_follow_tailscale_changes() {
    let choice = ListenerAddressChoice::Routed {
        loopback: address("127.0.0.1"),
        proxy_stream_ip: Some(address("192.0.2.5")),
    };
    assert_eq!(
        choice.addresses(None),
        addresses(["127.0.0.1", "::1", "192.0.2.5"])
    );
    assert_eq!(
        choice.addresses(Some(&tailscale_addresses())),
        addresses([
            "127.0.0.1",
            "::1",
            "192.0.2.5",
            "100.101.102.103",
            "fd7a:115c:a1e0::3"
        ])
    );
}

#[test]
fn tailscale_serve_adds_its_reported_addresses() {
    assert_eq!(
        ROUTED.addresses(Some(&tailscale_addresses())),
        addresses(["127.0.0.1", "::1", "100.101.102.103", "fd7a:115c:a1e0::3"])
    );
}

#[test]
fn an_enabled_route_without_addresses_binds_nothing_more() {
    assert_eq!(
        ROUTED.addresses(Some(&TailscaleNodeAddresses::default())),
        addresses(["127.0.0.1", "::1"])
    );
}

#[test]
fn a_fixed_address_is_bound_alone_whatever_routes_are_enabled() {
    let choice = ListenerAddressChoice::Fixed(address("::"));
    assert!(!choice.follows_routes());
    assert_eq!(
        choice.addresses(Some(&tailscale_addresses())),
        addresses(["::"])
    );
}
