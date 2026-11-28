//! Whether this box can wake each configured host now.

use mimux_models::{RemoteHost, RemoteHostWake, RemoteHostWakeTargets};

use crate::ports::{LocalNetworkReader, LocalNetworksError};

#[derive(Debug)]
pub struct RemoteHostWakes {
    /// Each configured host in configuration order.
    pub wakes: Vec<(RemoteHost, RemoteHostWake)>,
    /// Why this box's networks could not be read, which leaves each host with a wake target
    /// unable to tell.
    pub unreadable: Option<LocalNetworksError>,
}

/// Reads this box's networks only when some host has a wake target.
pub fn execute(
    configured: &[RemoteHost],
    targets: &RemoteHostWakeTargets,
    networks: &impl LocalNetworkReader,
) -> RemoteHostWakes {
    let (networks, unreadable) = if targets.is_empty() {
        (Vec::new(), None)
    } else {
        match networks.read_local_networks() {
            Ok(networks) => (networks, None),
            Err(error) => (Vec::new(), Some(error)),
        }
    };
    RemoteHostWakes {
        wakes: configured
            .iter()
            .map(|host| {
                (
                    host.clone(),
                    RemoteHostWake::from_networks(targets.get(host), &networks),
                )
            })
            .collect(),
        unreadable,
    }
}
