//! Sends the magic packet that wakes the machine whose card has an address, along the route the
//! caller chose.

use mimux_models::wake_on_lan::{MacAddress, MagicPacket, WakePacketRoute};

use crate::ports::{WakePacketSendError, WakePacketSender};

/// UDP gives no delivery receipt, so a few copies cover a dropped one.
pub const WAKE_PACKET_COPIES: usize = 3;

#[derive(Clone, Debug)]
pub struct SendWakePacket {
    pub mac: MacAddress,
    pub route: WakePacketRoute,
}

/// Sends [`WAKE_PACKET_COPIES`] copies of the packet, stopping at the first that fails.
pub fn execute(
    command: SendWakePacket,
    sender: &impl WakePacketSender,
) -> Result<(), WakePacketSendError> {
    let SendWakePacket { mac, route } = command;
    let packet = MagicPacket::from_mac(mac);
    for _ in 0..WAKE_PACKET_COPIES {
        sender.send(&packet, &route)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::{net::Ipv4Addr, sync::Mutex};

    use mimux_models::{
        NetworkInterfaceName,
        wake_on_lan::{MacAddress, MagicPacket, WakePacketRoute},
    };

    use super::{SendWakePacket, WAKE_PACKET_COPIES};
    use crate::{
        ports::{WakePacketSendError, WakePacketSender},
        wake_on_lan::send_wake_packet,
    };

    /// Records each packet and route, failing from the `fails_from`th send on.
    struct RecordingSender {
        sent: Mutex<Vec<(MagicPacket, WakePacketRoute)>>,
        fails_from: usize,
    }

    impl RecordingSender {
        fn new(fails_from: usize) -> Self {
            Self {
                sent: Mutex::default(),
                fails_from,
            }
        }
    }

    impl WakePacketSender for RecordingSender {
        fn send(
            &self,
            packet: &MagicPacket,
            route: &WakePacketRoute,
        ) -> Result<(), WakePacketSendError> {
            let mut sent = self.sent.lock().unwrap();
            if sent.len() >= self.fails_from {
                return Err(WakePacketSendError(anyhow::anyhow!("network is down")));
            }
            sent.push((packet.clone(), route.clone()));
            Ok(())
        }
    }

    fn command() -> SendWakePacket {
        SendWakePacket {
            mac: MacAddress::from_octets([0x02, 0, 0, 0, 0, 0x01]),
            route: WakePacketRoute::to_broadcast(
                NetworkInterfaceName::try_new("eth0".to_owned()).unwrap(),
                Ipv4Addr::new(192, 168, 1, 20),
                Ipv4Addr::new(192, 168, 1, 255),
            ),
        }
    }

    #[test]
    fn three_copies_of_the_addresss_packet_go_along_the_chosen_route() {
        let sender = RecordingSender::new(usize::MAX);

        send_wake_packet::execute(command(), &sender).unwrap();

        let expected = (MagicPacket::from_mac(command().mac), command().route);
        assert_eq!(
            *sender.sent.lock().unwrap(),
            vec![expected; WAKE_PACKET_COPIES]
        );
    }

    #[test]
    fn a_copy_that_fails_stops_the_rest() {
        let sender = RecordingSender::new(1);

        assert!(send_wake_packet::execute(command(), &sender).is_err());

        assert_eq!(sender.sent.lock().unwrap().len(), 1);
    }
}
