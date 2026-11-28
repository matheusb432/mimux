//! Sends Wake-on-LAN magic packets over UDP from a chosen local address. mimux-server and Mimux's
//! native apps share it, and an app takes it without the server's other adapters.

use std::net::{SocketAddrV4, UdpSocket};

use anyhow::Context as _;
use mimux_application::ports::{WakePacketSendError, WakePacketSender};
use mimux_models::wake_on_lan::{MagicPacket, WakePacketRoute};

/// Sends each packet from a UDP socket bound to the route's local address, with broadcast allowed,
/// so it leaves on the interface that holds that address.
#[derive(Clone, Copy, Debug, Default)]
pub struct UdpWakePacketSender;

impl WakePacketSender for UdpWakePacketSender {
    fn send(
        &self,
        packet: &MagicPacket,
        route: WakePacketRoute,
    ) -> Result<(), WakePacketSendError> {
        send(packet, route).map_err(WakePacketSendError)
    }
}

fn send(packet: &MagicPacket, route: WakePacketRoute) -> anyhow::Result<()> {
    let socket = UdpSocket::bind(SocketAddrV4::new(route.local_address, 0))
        .with_context(|| format!("opening a UDP socket at {}", route.local_address))?;
    socket
        .set_broadcast(true)
        .context("allowing broadcast on the UDP socket")?;
    let bytes = packet.bytes();
    let sent = socket
        .send_to(bytes, route.destination)
        .with_context(|| format!("sending to {}", route.destination))?;
    anyhow::ensure!(
        sent == bytes.len(),
        "sent {sent} of the packet's {} bytes to {}",
        bytes.len(),
        route.destination
    );
    Ok(())
}
