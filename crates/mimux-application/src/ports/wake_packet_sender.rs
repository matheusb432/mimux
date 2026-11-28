use mimux_models::wake_on_lan::{MagicPacket, WakePacketRoute};
use thiserror::Error;

/// Sends wake packets over the network.
pub trait WakePacketSender: Send + Sync {
    /// Sends one copy of `packet` along `route`.
    fn send(&self, packet: &MagicPacket, route: WakePacketRoute)
    -> Result<(), WakePacketSendError>;
}

#[derive(Debug, Error)]
#[error("could not send the wake packet")]
pub struct WakePacketSendError(#[source] pub anyhow::Error);
