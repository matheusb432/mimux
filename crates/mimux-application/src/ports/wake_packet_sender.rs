use mimux_models::wake_on_lan::{MagicPacket, WakePacketRoute};
use thiserror::Error;

/// Sends wake packets over the network.
pub trait WakePacketSender: Send + Sync {
    /// Sends one copy of `packet` along `route`: from its local address to its destination, and on
    /// its interface where the adapter can choose one.
    fn send(
        &self,
        packet: &MagicPacket,
        route: &WakePacketRoute,
    ) -> Result<(), WakePacketSendError>;
}

#[derive(Debug, Error)]
#[error("could not send the wake packet")]
pub struct WakePacketSendError(#[source] pub anyhow::Error);
