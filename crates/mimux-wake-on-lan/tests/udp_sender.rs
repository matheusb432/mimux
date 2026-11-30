#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! The UDP sender against a listener on loopback.

use std::{
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    time::Duration,
};

use mimux_application::ports::WakePacketSender as _;
use mimux_models::{
    NetworkInterfaceName,
    wake_on_lan::{MacAddress, MagicPacket, WakePacketRoute},
};
use mimux_wake_on_lan::UdpWakePacketSender;

fn listener() -> (UdpSocket, SocketAddrV4) {
    let listener = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port());
    (listener, address)
}

fn interface(name: &str) -> NetworkInterfaceName {
    NetworkInterfaceName::try_new(name.to_owned()).unwrap()
}

#[test]
fn a_packet_leaves_from_the_routes_local_address_for_its_destination() {
    let (listener, address) = listener();
    let packet = MagicPacket::from_mac(MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]));

    UdpWakePacketSender
        .send(
            &packet,
            &WakePacketRoute {
                interface: interface("lo"),
                local_address: Ipv4Addr::LOCALHOST,
                destination: address,
            },
        )
        .unwrap();

    let mut received = [0; 256];
    let (length, source) = listener.recv_from(&mut received).unwrap();
    assert_eq!(&received[..length], packet.bytes());
    assert_eq!(source.ip(), Ipv4Addr::LOCALHOST);
}

#[test]
fn a_local_address_this_box_does_not_hold_fails_naming_it() {
    let (_listener, address) = listener();
    let packet = MagicPacket::from_mac(MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]));

    let error = UdpWakePacketSender
        .send(
            &packet,
            &WakePacketRoute {
                interface: interface("lo"),
                local_address: Ipv4Addr::new(192, 0, 2, 1),
                destination: address,
            },
        )
        .unwrap_err();

    let error = format!("{:#}", anyhow::Error::from(error));
    assert!(
        error.contains("opening a UDP socket at 192.0.2.1"),
        "{error}"
    );
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn an_interface_this_box_does_not_have_fails_naming_it() {
    let (_listener, address) = listener();
    let packet = MagicPacket::from_mac(MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]));

    let error = UdpWakePacketSender
        .send(
            &packet,
            &WakePacketRoute {
                interface: interface("absent0"),
                local_address: Ipv4Addr::LOCALHOST,
                destination: address,
            },
        )
        .unwrap_err();

    let error = format!("{:#}", anyhow::Error::from(error));
    assert!(error.contains("finding the interface absent0"), "{error}");
}
