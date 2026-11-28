//! What this box's Tailscale says about each configured host, polled while the server runs, and
//! the local network probe and Tailscale ping that tell a host that is up from one that is asleep
//! or off.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use mimux_infra::{
    lan_probe::LanProbe,
    tailnet_peers::{TailnetPingReply, TailscaleTailnet},
};
use mimux_models::{
    RemoteHost, RemoteHostLanProbe, RemoteHostListing, RemoteHostSignOfLife, RemoteHostTailnet,
    RemoteHostTailnetPeer, RemoteHostTailnetPing,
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
/// Spaces the starts of one host's Tailscale pings, whatever each found.
pub(super) const TAILNET_PING_SPACING_MIN: Duration = Duration::from_secs(30);
/// How long a Tailscale ping waits for its reply; a machine that is up answers through the relay
/// in well under a second.
const TAILNET_PING_WAIT: Duration = Duration::from_secs(3);

/// What the latest Tailscale poll said about one host, the local address to probe its machine at,
/// which [`polled_tailnet`] keeps only while Tailscale reports the machine, and the Tailscale
/// address to ping it at while Tailscale lists it online.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct HostTailnet {
    pub(super) tailnet: RemoteHostTailnet,
    pub(super) lan_address: Option<Ipv4Addr>,
    pub(super) ping_address: Option<IpAddr>,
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

    /// Forgets the latest probe, as once this box resumed: its monotonic clock stood still while
    /// it slept, so the probe would read as recent.
    pub(super) fn forget(&self) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// A host's latest Tailscale ping, which the watcher and a failed tab share within its spacing,
/// whether it got a reply, none, or could not run.
#[derive(Default)]
pub(super) struct HostTailnetPings {
    latest: Mutex<Option<KeptPing>>,
    /// Held while a ping runs, so a second caller waits for its result instead of pinging too.
    in_flight: tokio::sync::Mutex<()>,
    /// Whether the latest ping could not run, so its warning is logged once per change.
    failing: AtomicBool,
}

#[derive(Clone, Copy)]
struct KeptPing {
    /// When the ping started.
    at: Instant,
    address: IpAddr,
    outcome: PingOutcome,
    /// What the ping tells, after the one before it.
    reading: Option<RemoteHostTailnetPing>,
}

/// How one ping ended, with what Tailscale's status said of this box's own link after no reply.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PingOutcome {
    /// `tailscale ping` did not run or said neither that a reply came nor that none did.
    Failed,
    Answered,
    /// No reply came; `link_works` is whether the status read right after it showed this box's
    /// own link to the tailnet working.
    Silent {
        link_works: bool,
    },
}

impl PingOutcome {
    /// What a ping that ended so tells, after `previous`, the one before it at the same address:
    /// no reply counts as the machine's silence only when this ping and the one before it both
    /// got none while this box's link worked, since Tailscale's warnings about that link come
    /// seconds to minutes after it fails.
    const fn reading(self, previous: Option<Self>) -> Option<RemoteHostTailnetPing> {
        match (self, previous) {
            (Self::Failed, _) => None,
            (Self::Answered, _) => Some(RemoteHostTailnetPing::Answered),
            (Self::Silent { link_works: true }, Some(Self::Silent { link_works: true })) => {
                Some(RemoteHostTailnetPing::NoReply)
            }
            (Self::Silent { .. }, _) => Some(RemoteHostTailnetPing::NoReplyUnconfirmed),
        }
    }
}

impl HostTailnetPings {
    /// The ping of `address` started within `spacing`, pinging again once it has passed; `None`
    /// when the ping could not run.
    pub(super) async fn ping(
        &self,
        address: IpAddr,
        spacing: Duration,
    ) -> Option<RemoteHostTailnetPing> {
        let _in_flight = self.in_flight.lock().await;
        let kept = self.kept(address);
        if let Some(kept) = kept.filter(|kept| kept.at.elapsed() < spacing) {
            return kept.reading;
        }
        let at = Instant::now();
        let outcome = self.run(address).await;
        let reading = outcome.reading(kept.map(|kept| kept.outcome));
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(KeptPing {
            at,
            address,
            outcome,
            reading,
        });
        reading
    }

    /// Pings `address` and, without a reply, reads whether this box's own link worked.
    async fn run(&self, address: IpAddr) -> PingOutcome {
        let tailscale = TailscaleTailnet::default();
        match tailscale.ping(address, TAILNET_PING_WAIT).await {
            Ok(TailnetPingReply::Answered) => {
                self.ran(address);
                PingOutcome::Answered
            }
            Ok(TailnetPingReply::NoReply) => match tailscale.read().await {
                Ok(status) => {
                    self.ran(address);
                    PingOutcome::Silent {
                        link_works: status.this_box_link_works(),
                    }
                }
                Err(error) => {
                    self.failed(address, &error.into());
                    PingOutcome::Silent { link_works: false }
                }
            },
            Err(error) => {
                self.failed(address, &error.into());
                PingOutcome::Failed
            }
        }
    }

    fn ran(&self, address: IpAddr) {
        if self.failing.swap(false, Ordering::Relaxed) {
            tracing::info!(%address, "pinging a tailnet machine works again");
        }
    }

    /// Warns once per run of failures, since each one leaves a silent host without the ping's
    /// evidence.
    fn failed(&self, address: IpAddr, error: &anyhow::Error) {
        let error = format!("{error:#}");
        if self.failing.swap(true, Ordering::Relaxed) {
            tracing::debug!(%address, error, "pinging a tailnet machine still fails");
        } else {
            tracing::warn!(
                %address,
                error,
                "pinging a tailnet machine failed; until a ping runs, a host that does not answer is not read as asleep or off on its word"
            );
        }
    }

    /// What the latest ping of `address` told, however old, until the host answers.
    pub(super) fn latest(&self, address: IpAddr) -> Option<RemoteHostTailnetPing> {
        self.kept(address).and_then(|kept| kept.reading)
    }

    /// Forgets the latest ping once the host answered, which outdates it, or once this box
    /// resumed, whose monotonic clock stood still while it slept.
    pub(super) fn forget(&self) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn kept(&self, address: IpAddr) -> Option<KeptPing> {
        let latest = *self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.filter(|kept| kept.address == address)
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
        let reader = TailscaleTailnet::default();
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
        reader: &TailscaleTailnet,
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
                        ping_address: peer.ping_address(),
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
            came_back = state.tailnet.peer_offline() && polled.tailnet.peer_online();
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
    ping_address: Option<IpAddr>,
}

/// What a host's state becomes after `poll`, or a failed poll: a host once found on the tailnet
/// reads as cut off while this box is off it. The local address to probe is the one an online
/// machine's direct path goes through, and a machine Tailscale holds as gone keeps its last one;
/// without Tailscale's word on the machine, the machine may have left that address, so it has
/// none. Only an online machine is pinged.
fn polled_tailnet(
    previous: HostTailnet,
    poll: Option<TailnetPoll>,
    was_on_tailnet: bool,
) -> HostTailnet {
    let (tailnet, lan_address, ping_address) = match poll {
        Some(TailnetPoll {
            this_box_online: false,
            ..
        }) if was_on_tailnet => (RemoteHostTailnet::ThisBoxOffline, None, None),
        Some(TailnetPoll {
            this_box_online: true,
            peer: Some(peer),
        }) => match peer.state {
            RemoteHostTailnetPeer::Online { .. } => (
                RemoteHostTailnet::Peer(peer.state),
                peer.lan_address,
                peer.ping_address,
            ),
            RemoteHostTailnetPeer::Offline { .. } => (
                RemoteHostTailnet::Peer(peer.state),
                previous.lan_address,
                None,
            ),
        },
        Some(_) | None => (RemoteHostTailnet::Unknown, None, None),
    };
    HostTailnet {
        tailnet,
        lan_address,
        ping_address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME_ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 20, 30, 40);
    const TAILNET_ADDRESS: IpAddr = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 9));
    const ONLINE: RemoteHostTailnetPeer = RemoteHostTailnetPeer::Online {
        last_handshake: None,
    };

    const fn poll(state: RemoteHostTailnetPeer, lan_address: Option<Ipv4Addr>) -> TailnetPoll {
        TailnetPoll {
            this_box_online: true,
            peer: Some(PolledPeer {
                state,
                lan_address,
                ping_address: Some(TAILNET_ADDRESS),
            }),
        }
    }

    #[test]
    fn a_home_address_is_kept_only_while_tailscale_reports_the_machine() {
        let offline = RemoteHostTailnetPeer::Offline { last_seen: None };
        let at_home = polled_tailnet(
            HostTailnet::default(),
            Some(poll(ONLINE, Some(HOME_ADDRESS))),
            false,
        );
        assert_eq!(at_home.lan_address, Some(HOME_ADDRESS));
        assert_eq!(
            polled_tailnet(at_home, Some(poll(offline, None)), true).lan_address,
            Some(HOME_ADDRESS),
            "a machine Tailscale holds as gone is probed where it was last reached"
        );
        assert_eq!(
            polled_tailnet(at_home, Some(poll(ONLINE, None)), true).lan_address,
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
                ping_address: None,
            }
        );
    }

    #[test]
    fn no_reply_counts_only_after_two_pings_in_a_row_got_none_while_this_boxs_link_worked() {
        use RemoteHostTailnetPing::{Answered, NoReply, NoReplyUnconfirmed};
        let silent = PingOutcome::Silent { link_works: true };
        let silent_on_a_warned_link = PingOutcome::Silent { link_works: false };
        assert_eq!(silent.reading(Some(silent)), Some(NoReply));
        assert_eq!(
            silent.reading(None),
            Some(NoReplyUnconfirmed),
            "one silent ping may fall in the time before Tailscale warns of this box's link"
        );
        for previous in [
            None,
            Some(silent_on_a_warned_link),
            Some(PingOutcome::Answered),
            Some(PingOutcome::Failed),
        ] {
            assert_eq!(
                silent.reading(previous),
                Some(NoReplyUnconfirmed),
                "{previous:?}"
            );
        }
        assert_eq!(
            silent_on_a_warned_link.reading(Some(silent)),
            Some(NoReplyUnconfirmed)
        );
        assert_eq!(PingOutcome::Answered.reading(Some(silent)), Some(Answered));
        assert_eq!(PingOutcome::Failed.reading(Some(silent)), None);
    }

    #[test]
    fn only_a_machine_tailscale_lists_online_is_pinged() {
        let online = polled_tailnet(HostTailnet::default(), Some(poll(ONLINE, None)), false);
        assert_eq!(online.ping_address, Some(TAILNET_ADDRESS));
        let offline = RemoteHostTailnetPeer::Offline { last_seen: None };
        assert_eq!(
            polled_tailnet(online, Some(poll(offline, None)), true).ping_address,
            None,
            "Tailscale's word that the machine is gone needs no ping"
        );
        assert_eq!(polled_tailnet(online, None, true).ping_address, None);
    }
}
