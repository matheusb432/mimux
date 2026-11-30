//! Sends Wake-on-LAN magic packets over UDP out of a chosen interface. mimux-server and Mimux's
//! native apps share it, and an app takes it without the server's other adapters.

use std::net::{SocketAddrV4, UdpSocket};

use anyhow::Context as _;
use mimux_application::ports::{WakePacketSendError, WakePacketSender};
use mimux_models::wake_on_lan::{MagicPacket, WakePacketRoute};

/// Sends each packet from a UDP socket bound to the route's local address, with broadcast allowed,
/// and on the route's interface where the platform's sender names it with the datagram.
#[derive(Clone, Copy, Debug, Default)]
pub struct UdpWakePacketSender;

impl WakePacketSender for UdpWakePacketSender {
    fn send(
        &self,
        packet: &MagicPacket,
        route: &WakePacketRoute,
    ) -> Result<(), WakePacketSendError> {
        send(packet, route).map_err(WakePacketSendError)
    }
}

fn send(packet: &MagicPacket, route: &WakePacketRoute) -> anyhow::Result<()> {
    let socket = UdpSocket::bind(SocketAddrV4::new(route.local_address, 0))
        .with_context(|| format!("opening a UDP socket at {}", route.local_address))?;
    socket
        .set_broadcast(true)
        .context("allowing broadcast on the UDP socket")?;
    let bytes = packet.bytes();
    let sent = send_along_route(&socket, bytes, route)?;
    anyhow::ensure!(
        sent == bytes.len(),
        "sent {sent} of the packet's {} bytes to {}",
        bytes.len(),
        route.destination
    );
    Ok(())
}

/// Names the interface with the datagram: the socket's address does not choose it, since the kernel
/// sends a broadcast to a subnet that two cards share on whichever card's broadcast route comes
/// first. Binding the socket to the interface would take a privilege before Linux 5.7, as on
/// Android 8.1, and naming it here takes none.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn send_along_route(
    socket: &UdpSocket,
    bytes: &[u8],
    route: &WakePacketRoute,
) -> anyhow::Result<usize> {
    use std::{io::IoSlice, os::fd::AsRawFd as _};

    use nix::{
        libc,
        sys::socket::{ControlMessage, MsgFlags, SockaddrIn, sendmsg},
    };

    let interface = &route.interface;
    let interface_index = nix::net::if_::if_nametoindex(interface.as_str())
        .with_context(|| format!("finding the interface {interface}"))?;
    let packet_info = libc::in_pktinfo {
        ipi_ifindex: interface_index
            .try_into()
            .with_context(|| format!("reading the index of the interface {interface}"))?,
        ipi_spec_dst: libc::in_addr {
            s_addr: u32::from_ne_bytes(route.local_address.octets()),
        },
        ipi_addr: libc::in_addr { s_addr: 0 },
    };
    sendmsg(
        socket.as_raw_fd(),
        &[IoSlice::new(bytes)],
        &[ControlMessage::Ipv4PacketInfo(&packet_info)],
        MsgFlags::empty(),
        Some(&SockaddrIn::from(route.destination)),
    )
    .with_context(|| format!("sending to {} on {interface}", route.destination))
}

/// Leaves the interface to the platform's routing.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn send_along_route(
    socket: &UdpSocket,
    bytes: &[u8],
    route: &WakePacketRoute,
) -> anyhow::Result<usize> {
    socket
        .send_to(bytes, route.destination)
        .with_context(|| format!("sending to {}", route.destination))
}
