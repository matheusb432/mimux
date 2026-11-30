//! Wake-on-LAN: a network card's address, the magic packet that wakes the machine it sits in, and
//! where a box sends that packet from and to.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddrV4},
    str::FromStr,
};

use thiserror::Error;

use crate::NetworkInterfaceName;

/// The port wake packets go to, the discard service's, which nothing on the target answers.
pub const WAKE_PACKET_PORT: u16 = 9;

const MAC_ADDRESS_OCTETS: usize = 6;
const MAGIC_PACKET_ADDRESS_REPEATS: usize = 16;
const MAGIC_PACKET_BYTES: usize = MAC_ADDRESS_OCTETS * (1 + MAGIC_PACKET_ADDRESS_REPEATS);

/// A network card's 48-bit hardware address, written as six two-digit hexadecimal octets separated
/// by `:` or `-` in either case, such as `00:11:22:33:44:55`, and shown lowercase with `:`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MacAddress([u8; MAC_ADDRESS_OCTETS]);

#[derive(Debug, Error, Eq, PartialEq)]
#[error(
    "`{text}` is not a card address: write six two-digit hexadecimal octets separated by `:`, such as `00:11:22:33:44:55`"
)]
pub struct MacAddressError {
    text: String,
}

impl MacAddress {
    #[must_use]
    pub const fn from_octets(octets: [u8; MAC_ADDRESS_OCTETS]) -> Self {
        Self(octets)
    }

    #[must_use]
    pub const fn octets(self) -> [u8; MAC_ADDRESS_OCTETS] {
        self.0
    }
}

impl FromStr for MacAddress {
    type Err = MacAddressError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || MacAddressError {
            text: text.to_owned(),
        };
        let separator = if text.contains(':') { ':' } else { '-' };
        let mut octets = [0; MAC_ADDRESS_OCTETS];
        let mut parts = text.split(separator);
        for octet in &mut octets {
            let part = parts.next().ok_or_else(error)?;
            if part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(error());
            }
            *octet = u8::from_str_radix(part, 16).map_err(|_| error())?;
        }
        if parts.next().is_some() {
            return Err(error());
        }
        Ok(Self(octets))
    }
}

impl fmt::Display for MacAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [first, second, third, fourth, fifth, sixth] = self.0;
        write!(
            formatter,
            "{first:02x}:{second:02x}:{third:02x}:{fourth:02x}:{fifth:02x}:{sixth:02x}"
        )
    }
}

/// The magic packet that wakes the machine whose card has an address: six `0xff` bytes, then the
/// address sixteen times, which the card matches while the machine sleeps or is off.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MagicPacket([u8; MAGIC_PACKET_BYTES]);

impl MagicPacket {
    #[must_use]
    pub fn from_mac(mac: MacAddress) -> Self {
        let mut packet = [0xff; MAGIC_PACKET_BYTES];
        for repeat in packet[MAC_ADDRESS_OCTETS..]
            .as_chunks_mut::<MAC_ADDRESS_OCTETS>()
            .0
        {
            *repeat = mac.octets();
        }
        Self(packet)
    }

    #[must_use]
    pub const fn bytes(&self) -> &[u8; MAGIC_PACKET_BYTES] {
        &self.0
    }
}

/// Where a box sends a wake packet: out of one of its interfaces, from an IPv4 address that
/// interface holds, to a broadcast address of that address's network, which carries it to every
/// card there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WakePacketRoute {
    pub interface: NetworkInterfaceName,
    pub local_address: Ipv4Addr,
    pub destination: SocketAddrV4,
}

impl WakePacketRoute {
    /// Out of `interface`, from `local_address` to `broadcast_address` at [`WAKE_PACKET_PORT`].
    #[must_use]
    pub const fn to_broadcast(
        interface: NetworkInterfaceName,
        local_address: Ipv4Addr,
        broadcast_address: Ipv4Addr,
    ) -> Self {
        Self {
            interface,
            local_address,
            destination: SocketAddrV4::new(broadcast_address, WAKE_PACKET_PORT),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    #[test]
    fn a_card_address_reads_either_separator_and_case_and_shows_lowercase_with_colons() {
        for text in ["0a:1B:2c:3D:4e:5F", "0A-1b-2C-3d-4E-5f"] {
            let mac: MacAddress = text.parse().unwrap();
            assert_eq!(mac.octets(), [0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f], "{text}");
            assert_eq!(mac.to_string(), "0a:1b:2c:3d:4e:5f");
        }
    }

    #[test]
    fn a_card_address_of_another_shape_is_refused() {
        for text in [
            "",
            "0a:1b:2c:3d:4e",
            "0a:1b:2c:3d:4e:5f:60",
            "0a:1b:2c:3d:4e:5",
            "0a:1b:2c:3d:4e:5f:",
            "0a:1b-2c:3d:4e:5f",
            "0a:1b:2c:3d:4e:5g",
            "+a:1b:2c:3d:4e:5f",
            "0a1b2c3d4e5f",
        ] {
            assert_eq!(
                text.parse::<MacAddress>(),
                Err(MacAddressError {
                    text: text.to_owned()
                }),
                "{text}"
            );
        }
    }

    #[test]
    fn the_magic_packet_is_a_sync_stream_then_sixteen_copies_of_the_address() {
        let mac = MacAddress::from_octets([0x00, 0x00, 0x5e, 0x10, 0x00, 0x01]);

        let packet = MagicPacket::from_mac(mac);

        let (sync, copies) = packet.bytes().split_at(6);
        assert_eq!(sync, [0xff; 6]);
        let copies: Vec<&[u8]> = copies.chunks(6).collect();
        assert_eq!(copies.len(), 16);
        assert!(copies.iter().all(|copy| *copy == mac.octets()));
    }
}
