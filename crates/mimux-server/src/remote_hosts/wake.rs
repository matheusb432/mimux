//! Whether this box can wake each configured host over Wake-on-LAN, kept on the hosts' listings,
//! and the wake itself.

use std::{sync::Arc, time::Duration};

use mimux_application::terminal::{
    read_remote_host_wakes::{self, RemoteHostWakes},
    wake_remote_host::{self, RemoteHostWakeSent, WakeRemoteHost, WakeRemoteHostError},
};
use mimux_models::{
    RemoteHost, RemoteHostSessions, RemoteHostWake, RemoteHostWakeTargets,
    connections::wake_relay::WakeRelayAddress,
};
use mimux_wake_on_lan::UdpWakePacketSender;

use super::RemoteHosts;

/// Follows this box moving between networks, as a laptop does, at the cost of reading two small
/// kernel tables.
const LOCAL_NETWORKS_READ_INTERVAL: Duration = Duration::from_secs(15);

impl RemoteHosts {
    /// Reads this box's networks from `source`. Call before [`Self::with_wake_targets`], which
    /// reads them.
    #[must_use]
    pub(crate) fn with_local_networks(
        mut self,
        source: mimux_infra::local_networks::LocalNetworkSource,
    ) -> Self {
        self.local_networks = source;
        self
    }

    /// Takes `targets` as what waking each configured host takes, and lists whether this box
    /// can wake each now.
    #[must_use]
    pub(crate) fn with_wake_targets(mut self, targets: RemoteHostWakeTargets) -> Self {
        self.wake_targets = Arc::new(targets);
        self.record_wakes(&self.read_wakes().wakes);
        self
    }

    /// Takes `relay` as the page that wakes the hosts while none of them answers, which this box
    /// tells the clients it authenticates.
    #[must_use]
    pub(crate) fn with_wake_relay(mut self, relay: Option<WakeRelayAddress>) -> Self {
        self.wake_relay = relay;
        self
    }

    pub(crate) const fn wake_relay(&self) -> Option<&WakeRelayAddress> {
        self.wake_relay.as_ref()
    }

    /// Whether this box can wake `host`, as its latest listing says.
    pub(crate) fn wake_of(&self, host: &RemoteHost) -> RemoteHostWake {
        self.listings
            .borrow()
            .iter()
            .find(|state| &state.host == host)
            .map_or_default(|state| state.wake)
    }

    /// Sends `host`'s wake packet when this box is on its home network, and lists what that
    /// found this box can do. It reads the kernel's tables and sends without waiting, so callers
    /// run it off the asynchronous workers.
    pub(crate) fn wake(&self, host: RemoteHost) -> Result<RemoteHostWakeSent, WakeRemoteHostError> {
        let woken = wake_remote_host::execute(
            WakeRemoteHost { host: host.clone() },
            &self.configured,
            &self.wake_targets,
            &self.local_networks,
            &UdpWakePacketSender,
        );
        let wake = match &woken {
            Ok(_) => Some(RemoteHostWake::Ready),
            Err(error) => error.refusal().map(RemoteHostWake::Refused),
        };
        if let Some(wake) = wake {
            self.record_wakes(&[(host, wake)]);
        }
        woken
    }

    /// Reads this box's networks again every [`LOCAL_NETWORKS_READ_INTERVAL`] while some host has
    /// a wake target, logging once each time they turn unreadable.
    pub(super) async fn follow_local_networks(&self) {
        if self.wake_targets.is_empty() {
            return std::future::pending().await;
        }
        let mut unreadable_logged = false;
        loop {
            tokio::time::sleep(LOCAL_NETWORKS_READ_INTERVAL).await;
            let monitor = self.clone();
            let Ok(RemoteHostWakes { wakes, unreadable }) =
                tokio::task::spawn_blocking(move || monitor.read_wakes()).await
            else {
                continue;
            };
            self.record_wakes(&wakes);
            match unreadable {
                Some(error) if !unreadable_logged => {
                    tracing::warn!(
                        error = format!("{:#}", anyhow::Error::from(error)),
                        "cannot tell which network this machine is on, so it wakes no host"
                    );
                    unreadable_logged = true;
                }
                Some(_) => {}
                None => unreadable_logged = false,
            }
        }
    }

    fn read_wakes(&self) -> RemoteHostWakes {
        read_remote_host_wakes::execute(&self.configured, &self.wake_targets, &self.local_networks)
    }

    /// Lists each of `wakes`, publishing only a change.
    fn record_wakes(&self, wakes: &[(RemoteHost, RemoteHostWake)]) {
        self.listings
            .send_if_modified(|listings| apply_wakes(listings, wakes));
    }
}

/// Sets the wake of each of `listings` that `wakes` names, returning whether one changed.
fn apply_wakes(
    listings: &mut [RemoteHostSessions],
    wakes: &[(RemoteHost, RemoteHostWake)],
) -> bool {
    let mut changed = false;
    for state in listings {
        if let Some((_, wake)) = wakes.iter().find(|(host, _)| *host == state.host) {
            changed |= std::mem::replace(&mut state.wake, *wake) != *wake;
        }
    }
    changed
}
