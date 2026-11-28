//! What this box's Tailscale says about each configured host, polled while the server runs, and
//! the local network probe that tells a host that is up from one that is asleep or off.

use std::{
    collections::HashMap,
    net::Ipv4Addr,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use mimux_infra::{lan_probe::LanProbe, tailnet_peers::TailscaleStatusReader};
use mimux_models::{
    RemoteHost, RemoteHostLanProbe, RemoteHostListing, RemoteHostSignOfLife, RemoteHostTailnet,
    RemoteHostTailnetPeer,
};
use tokio::sync::watch;

use super::RemoteHosts;

/// Polls Tailscale this often while any host is unavailable or not yet listed, so a host that
/// leaves the tailnet stops costing `ssh` attempts soon after Tailscale notices.
const POLL_INTERVAL_UNSETTLED: Duration = Duration::from_secs(15);
/// Polls Tailscale this often while every host answers.
const POLL_INTERVAL_SETTLED: Duration = Duration::from_mins(1);
/// Spaces the local network probes of one host.
pub(super) const LAN_PROBE_SPACING_MIN: Duration = Duration::from_secs(30);

/// What the latest Tailscale poll said about one host, and the local address to probe its machine
/// at, which [`polled_tailnet`] keeps only while Tailscale reports the machine.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct HostTailnet {
    pub(super) tailnet: RemoteHostTailnet,
    pub(super) lan_address: Option<Ipv4Addr>,
}

/// A host's latest local network probe, kept for its spacing.
#[derive(Default)]
pub(super) struct HostLanProbes {
    latest: Mutex<Option<(Instant, Ipv4Addr, RemoteHostLanProbe)>>,
}

impl HostLanProbes {
    /// The probe of `address` within `spacing`, probing again once it has passed.
    pub(super) async fn probe(&self, address: Ipv4Addr, spacing: Duration) -> RemoteHostLanProbe {
        if let Some(probe) = self.recent(address, spacing) {
            return probe;
        }
        let probe = LanProbe::SSH.probe(address).await;
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((Instant::now(), address, probe));
        probe
    }

    /// The latest probe of `address`, while it is within `spacing`.
    fn recent(&self, address: Ipv4Addr, spacing: Duration) -> Option<RemoteHostLanProbe> {
        let latest = *self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest
            .filter(|(at, probed, _)| at.elapsed() < spacing && address == *probed)
            .map(|(_, _, probe)| probe)
    }
}

/// Waits until Tailscale's word on whether the host's machine is gone differs from `offline`,
/// or forever once the poller has stopped.
pub(super) async fn tailnet_turned(tailnet: &mut watch::Receiver<HostTailnet>, offline: bool) {
    loop {
        if tailnet.changed().await.is_err() {
            return std::future::pending().await;
        }
        if tailnet.borrow_and_update().tailnet.peer_offline() != offline {
            return;
        }
    }
}

impl RemoteHosts {
    /// Polls Tailscale for every configured host whose `ssh` configuration names a tailnet machine,
    /// until the caller stops awaiting it.
    pub(super) async fn poll_tailnet(&self) {
        if self.configured.is_empty() {
            return;
        }
        let reader = TailscaleStatusReader::default();
        let mut hostnames = HashMap::<RemoteHost, String>::new();
        let mut on_tailnet = Vec::<RemoteHost>::new();
        loop {
            self.resolve_hostnames(&mut hostnames).await;
            // Tailscale is read only for hosts it could name, so a box without one is never asked.
            if !hostnames.is_empty() {
                self.poll_tailnet_once(&reader, &hostnames, &mut on_tailnet)
                    .await;
            }
            let unsettled = self
                .listings
                .borrow()
                .iter()
                .any(|state| !matches!(state.listing, RemoteHostListing::Running(_)));
            let interval = if unsettled {
                POLL_INTERVAL_UNSETTLED
            } else {
                POLL_INTERVAL_SETTLED
            };
            tokio::time::sleep(self.timer_divisor.divide(interval)).await;
        }
    }

    /// Reads Tailscale once and gives each host's watcher what it says of the host, remembering in
    /// `on_tailnet` the hosts it found there.
    async fn poll_tailnet_once(
        &self,
        reader: &TailscaleStatusReader,
        hostnames: &HashMap<RemoteHost, String>,
        on_tailnet: &mut Vec<RemoteHost>,
    ) {
        let status = reader.read().await;
        if let Err(error) = &status {
            tracing::debug!(error = ?error, "reading the tailnet failed");
        }
        for host in self.configured.iter() {
            let poll = status.as_ref().ok().map(|status| TailnetPoll {
                this_box_online: status.this_box_online(),
                peer: hostnames
                    .get(host)
                    .and_then(|name| status.peer_for(name))
                    .map(|peer| PolledPeer {
                        state: peer.state(),
                        lan_address: peer.lan_address(),
                    }),
            });
            if poll.is_some_and(|poll| poll.this_box_online && poll.peer.is_some())
                && !on_tailnet.contains(host)
            {
                on_tailnet.push(host.clone());
            }
            self.apply_tailnet_poll(host, poll, on_tailnet.contains(host));
        }
    }

    /// Gives `host`'s watcher what `poll` says of it, waking it only when that changed, and takes
    /// Tailscale's word that the host's machine came back as a sign of life.
    fn apply_tailnet_poll(
        &self,
        host: &RemoteHost,
        poll: Option<TailnetPoll>,
        was_on_tailnet: bool,
    ) {
        let Some(scans) = self.scans.get(host) else {
            return;
        };
        let mut came_back = false;
        scans.tailnet.send_if_modified(|state| {
            let polled = polled_tailnet(*state, poll, was_on_tailnet);
            came_back = state.tailnet.peer_offline()
                && polled.tailnet == RemoteHostTailnet::Peer(RemoteHostTailnetPeer::Online);
            std::mem::replace(state, polled) != polled
        });
        if came_back {
            self.observe_sign_of_life(host, RemoteHostSignOfLife::TailnetOnline);
        }
    }

    /// Reads the name each host's `ssh` configuration connects to, for the hosts not read yet.
    async fn resolve_hostnames(&self, hostnames: &mut HashMap<RemoteHost, String>) {
        for host in self.configured.iter() {
            if hostnames.contains_key(host) {
                continue;
            }
            match self.client.configured_hostname(host).await {
                Ok(hostname) => {
                    hostnames.insert(host.clone(), hostname);
                }
                Err(error) => tracing::debug!(
                    %host,
                    error = format!("{error:#}"),
                    "reading the ssh configuration of a remote host failed"
                ),
            }
        }
    }
}

/// What one Tailscale poll said that concerns one host.
#[derive(Clone, Copy, Debug)]
struct TailnetPoll {
    this_box_online: bool,
    peer: Option<PolledPeer>,
}

/// What one Tailscale poll said of a host's machine.
#[derive(Clone, Copy, Debug)]
struct PolledPeer {
    state: RemoteHostTailnetPeer,
    /// The local address Tailscale's current path to the machine goes through directly.
    lan_address: Option<Ipv4Addr>,
}

/// What a host's state becomes after `poll`, or a failed poll: a host once found on the tailnet
/// reads as cut off while this box is off it. The local address to probe is the one an online
/// machine's direct path goes through, and a machine Tailscale holds as gone keeps its last one;
/// without Tailscale's word on the machine, the machine may have left that address, so it has
/// none.
fn polled_tailnet(
    previous: HostTailnet,
    poll: Option<TailnetPoll>,
    was_on_tailnet: bool,
) -> HostTailnet {
    let (tailnet, lan_address) = match poll {
        Some(TailnetPoll {
            this_box_online: false,
            ..
        }) if was_on_tailnet => (RemoteHostTailnet::ThisBoxOffline, None),
        Some(TailnetPoll {
            this_box_online: true,
            peer: Some(peer),
        }) => {
            let lan_address = match peer.state {
                RemoteHostTailnetPeer::Online => peer.lan_address,
                RemoteHostTailnetPeer::Offline { .. } => previous.lan_address,
            };
            (RemoteHostTailnet::Peer(peer.state), lan_address)
        }
        Some(_) | None => (RemoteHostTailnet::Unknown, None),
    };
    HostTailnet {
        tailnet,
        lan_address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME_ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 20, 30, 40);

    const fn poll(state: RemoteHostTailnetPeer, lan_address: Option<Ipv4Addr>) -> TailnetPoll {
        TailnetPoll {
            this_box_online: true,
            peer: Some(PolledPeer { state, lan_address }),
        }
    }

    #[test]
    fn a_home_address_is_kept_only_while_tailscale_reports_the_machine() {
        let offline = RemoteHostTailnetPeer::Offline { last_seen: None };
        let at_home = polled_tailnet(
            HostTailnet::default(),
            Some(poll(RemoteHostTailnetPeer::Online, Some(HOME_ADDRESS))),
            false,
        );
        assert_eq!(at_home.lan_address, Some(HOME_ADDRESS));
        assert_eq!(
            polled_tailnet(at_home, Some(poll(offline, None)), true).lan_address,
            Some(HOME_ADDRESS),
            "a machine Tailscale holds as gone is probed where it was last reached"
        );
        assert_eq!(
            polled_tailnet(
                at_home,
                Some(poll(RemoteHostTailnetPeer::Online, None)),
                true
            )
            .lan_address,
            None,
            "an online machine without a direct local path is away from that address"
        );
        assert_eq!(
            polled_tailnet(at_home, None, true),
            HostTailnet::default(),
            "a failed Tailscale read says nothing of where the machine is"
        );
        let unlisted = Some(TailnetPoll {
            this_box_online: true,
            peer: None,
        });
        assert_eq!(
            polled_tailnet(at_home, unlisted, true),
            HostTailnet::default()
        );
        let cut_off = Some(TailnetPoll {
            this_box_online: false,
            peer: None,
        });
        assert_eq!(
            polled_tailnet(at_home, cut_off, true),
            HostTailnet {
                tailnet: RemoteHostTailnet::ThisBoxOffline,
                lan_address: None,
            }
        );
    }
}
