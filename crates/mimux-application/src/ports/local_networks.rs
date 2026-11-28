use mimux_models::LocalNetwork;
use thiserror::Error;

/// Reads this box's networks.
pub trait LocalNetworkReader: Send + Sync {
    /// This box's IPv4 networks with a default route, in the order the kernel prefers them.
    fn read_local_networks(&self) -> Result<Vec<LocalNetwork>, LocalNetworksError>;
}

#[derive(Debug, Error)]
#[error("could not read this box's networks")]
pub struct LocalNetworksError(#[source] pub anyhow::Error);
