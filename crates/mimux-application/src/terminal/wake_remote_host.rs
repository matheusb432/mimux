//! Sends a configured host's wake packet from this box, which it does only from the host's home
//! network, since a broadcast reaches no other.

use mimux_models::{
    NetworkInterfaceName, RemoteHost, RemoteHostWakeRefusal, RemoteHostWakeTargets,
};
use thiserror::Error;

use crate::{
    ports::{LocalNetworkReader, LocalNetworksError, WakePacketSendError, WakePacketSender},
    wake_on_lan::send_wake_packet::{self, SendWakePacket},
};

#[derive(Clone, Debug)]
pub struct WakeRemoteHost {
    pub host: RemoteHost,
}

/// The packets left on `interface`; whether the host wakes shows once it answers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostWakeSent {
    pub interface: NetworkInterfaceName,
}

#[derive(Debug, Error)]
pub enum WakeRemoteHostError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("this box does not send {host}'s wake packet: {refusal}")]
    Refused {
        host: RemoteHost,
        refusal: RemoteHostWakeRefusal,
    },
    /// This box cannot tell which network it is on, as [`RemoteHostWakeRefusal::NetworkUnknown`]
    /// says, because its networks could not be read.
    #[error(transparent)]
    NetworksUnreadable(LocalNetworksError),
    #[error(transparent)]
    Send(WakePacketSendError),
}

impl WakeRemoteHostError {
    /// Why this box does not wake the host, for a host it knows.
    #[must_use]
    pub const fn refusal(&self) -> Option<RemoteHostWakeRefusal> {
        match self {
            Self::Refused { refusal, .. } => Some(*refusal),
            Self::NetworksUnreadable(_) => Some(RemoteHostWakeRefusal::NetworkUnknown),
            Self::UnknownHost(_) | Self::Send(_) => None,
        }
    }
}

pub fn execute(
    command: WakeRemoteHost,
    configured: &[RemoteHost],
    targets: &RemoteHostWakeTargets,
    networks: &impl LocalNetworkReader,
    sender: &impl WakePacketSender,
) -> Result<RemoteHostWakeSent, WakeRemoteHostError> {
    let host = command.host;
    if !configured.contains(&host) {
        return Err(WakeRemoteHostError::UnknownHost(host));
    }
    let Some(target) = targets.get(&host) else {
        return Err(WakeRemoteHostError::Refused {
            host,
            refusal: RemoteHostWakeRefusal::Unconfigured,
        });
    };
    let networks = networks
        .read_local_networks()
        .map_err(WakeRemoteHostError::NetworksUnreadable)?;
    let route = target
        .route(&networks)
        .map_err(|refusal| WakeRemoteHostError::Refused {
            host: host.clone(),
            refusal,
        })?;
    let interface = route.interface.clone();
    send_wake_packet::execute(
        SendWakePacket {
            mac: target.mac,
            route,
        },
        sender,
    )
    .map_err(WakeRemoteHostError::Send)?;
    Ok(RemoteHostWakeSent { interface })
}
