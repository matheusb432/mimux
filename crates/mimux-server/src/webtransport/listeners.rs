//! The UDP addresses the stream listener binds: loopback, and the addresses of each access route
//! that is enabled, Tailscale Serve and LAN access, bound again as those change.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Context as _;
use mimux_models::connections::TailscaleNodeAddresses;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use wtransport::{
    Endpoint, Identity,
    endpoint::{IncomingSession, endpoint_side::Server},
};

#[cfg(test)]
mod tests;

/// The access routes besides loopback that are enabled, whose addresses the listener binds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct AccessRoutes {
    /// This machine's Tailscale addresses while Tailscale Serve maps its HTTPS address to this
    /// server.
    pub(crate) tailscale_serve: Option<TailscaleNodeAddresses>,
    /// The LAN listener serves.
    pub(crate) lan: bool,
}

/// Which addresses the stream listener binds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ListenerAddressChoice {
    /// Only this address, whatever routes are enabled, as `--webtransport-interface` asks.
    Fixed(IpAddr),
    /// The HTTP listener's loopback address, both families' loopback addresses, and the addresses
    /// of the enabled access routes.
    Routed { loopback: IpAddr },
}

impl ListenerAddressChoice {
    /// The address that must bind for the server to start, whose port the others share.
    pub(crate) const fn primary(self) -> IpAddr {
        match self {
            Self::Fixed(address) | Self::Routed { loopback: address } => address,
        }
    }

    /// Whether the enabled access routes change what the listener binds.
    pub(crate) const fn follows_routes(self) -> bool {
        matches!(self, Self::Routed { .. })
    }

    /// The addresses to bind while `routes` are enabled, reading the LAN addresses from
    /// `lan_addresses` while LAN access is on.
    pub(crate) fn addresses(
        self,
        routes: &AccessRoutes,
        lan_addresses: &dyn LanAddresses,
    ) -> BTreeSet<IpAddr> {
        match self {
            Self::Fixed(address) => BTreeSet::from([address]),
            Self::Routed { loopback } => {
                let mut addresses = BTreeSet::from([
                    loopback,
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST),
                ]);
                if let Some(tailscale_addresses) = &routes.tailscale_serve {
                    addresses.extend(tailscale_addresses.as_slice());
                }
                if routes.lan {
                    addresses.extend(lan_addresses.current());
                }
                addresses
            }
        }
    }
}

/// Reads the addresses at which LAN access reaches this machine.
pub(crate) trait LanAddresses: Send + Sync {
    /// The addresses the LAN listener lists as its origins now.
    fn current(&self) -> Vec<IpAddr>;
}

/// This machine's LAN addresses, as the system lists its interfaces now.
#[derive(Default)]
pub(crate) struct SystemLanAddresses {
    /// Whether the last read failed, so the next failure in a row logs only at debug level.
    read_failed: AtomicBool,
}

impl LanAddresses for SystemLanAddresses {
    fn current(&self) -> Vec<IpAddr> {
        match mimux_infra::connections::lan_addresses::addresses() {
            Ok(addresses) => {
                self.read_failed.store(false, Ordering::Relaxed);
                addresses.into_iter().map(IpAddr::V4).collect()
            }
            Err(error) => {
                if self.read_failed.swap(true, Ordering::Relaxed) {
                    tracing::debug!(%error, "reading this machine's LAN addresses failed again");
                } else {
                    tracing::warn!(
                        %error,
                        "reading this machine's LAN addresses failed; the stream listener binds none \
                         until a later read succeeds"
                    );
                }
                Vec::new()
            }
        }
    }
}

/// One endpoint per bound address, all on one port, each forwarding the sessions it accepts to
/// the runtime's accept loop.
pub(crate) struct StreamListeners {
    port: u16,
    bound: BTreeMap<IpAddr, BoundListener>,
    /// Addresses whose last attempt to bind failed, so their next failure logs only at debug
    /// level.
    failed: BTreeSet<IpAddr>,
    sessions: mpsc::Sender<IncomingSession>,
    /// Set once the runtime stopped, after which nothing binds again.
    closed: bool,
}

impl StreamListeners {
    /// Binds `primary` at `port`, or at a port the system picks for 0, which every other address
    /// then shares.
    pub(crate) fn bind(
        primary: IpAddr,
        port: u16,
        identity: &Identity,
        sessions: mpsc::Sender<IncomingSession>,
    ) -> anyhow::Result<Self> {
        let listener = BoundListener::open(SocketAddr::new(primary, port), identity, &sessions)
            .with_context(|| format!("binding the WebTransport UDP listener at {primary}"))?;
        let address = listener.address;
        tracing::info!(%address, "WebTransport UDP listener ready");
        Ok(Self {
            port: address.port(),
            bound: BTreeMap::from([(primary, listener)]),
            failed: BTreeSet::new(),
            sessions,
            closed: false,
        })
    }

    pub(crate) const fn port(&self) -> u16 {
        self.port
    }

    /// Binds each of `addresses` that is not bound yet, serving `identity`, and closes the
    /// listener at every other address, with its connections. An address that does not bind is
    /// tried again the next time.
    pub(crate) async fn bind_only(&mut self, addresses: &BTreeSet<IpAddr>, identity: &Identity) {
        if self.closed {
            return;
        }
        let unwanted: Vec<IpAddr> = self
            .bound
            .keys()
            .filter(|address| !addresses.contains(address))
            .copied()
            .collect();
        for address in unwanted {
            if let Some(mut listener) = self.bound.remove(&address) {
                listener.close(b"access route disabled").await;
                tracing::info!(address = %listener.address, "WebTransport UDP listener closed");
            }
        }
        self.failed.retain(|address| addresses.contains(address));
        for &address in addresses {
            if self.bound.contains_key(&address) {
                continue;
            }
            match BoundListener::open(
                SocketAddr::new(address, self.port),
                identity,
                &self.sessions,
            ) {
                Ok(listener) => {
                    self.failed.remove(&address);
                    tracing::info!(address = %listener.address, "WebTransport UDP listener ready");
                    self.bound.insert(address, listener);
                }
                Err(error) => self.log_bind_failure(address, &error),
            }
        }
    }

    /// Logs that `address` did not bind, as a warning only the first time in a row.
    fn log_bind_failure(&mut self, address: IpAddr, error: &anyhow::Error) {
        let error = format!("{error:#}");
        if self.failed.insert(address) {
            tracing::warn!(
                %address,
                port = self.port,
                error,
                "binding the WebTransport UDP listener failed; retrying later"
            );
        } else {
            tracing::debug!(
                %address,
                port = self.port,
                error,
                "binding the WebTransport UDP listener failed again"
            );
        }
    }

    /// Serves `identity` to new connections at every bound address; open ones keep theirs.
    pub(crate) fn reload(&self, identity: &Identity) -> anyhow::Result<()> {
        for listener in self.bound.values() {
            listener.endpoint.reload_config(
                super::configuration(listener.address, identity.clone_identity())?,
                false,
            )?;
        }
        Ok(())
    }

    /// Closes every listener and its connections, for good.
    pub(crate) async fn close(&mut self) {
        self.closed = true;
        for (_, mut listener) in std::mem::take(&mut self.bound) {
            listener.close(b"server stopping").await;
        }
    }
}

/// An endpoint at one address and the task that forwards the sessions it accepts.
struct BoundListener {
    address: SocketAddr,
    endpoint: Arc<Endpoint<Server>>,
    stop: CancellationToken,
    forwarding: Option<tokio::task::JoinHandle<()>>,
}

impl BoundListener {
    fn open(
        address: SocketAddr,
        identity: &Identity,
        sessions: &mpsc::Sender<IncomingSession>,
    ) -> anyhow::Result<Self> {
        let endpoint = Arc::new(Endpoint::server(super::configuration(
            address,
            identity.clone_identity(),
        )?)?);
        let address = endpoint.local_addr()?;
        let stop = CancellationToken::new();
        let forwarding = tokio::spawn(forward_sessions(
            Arc::clone(&endpoint),
            sessions.clone(),
            stop.clone(),
        ));
        Ok(Self {
            address,
            endpoint,
            stop,
            forwarding: Some(forwarding),
        })
    }

    /// Stops forwarding, then closes the endpoint with its connections: wtransport panics in an
    /// `accept` that is waiting when its endpoint closes.
    async fn close(&mut self, reason: &[u8]) {
        self.stop.cancel();
        if let Some(forwarding) = self.forwarding.take()
            && let Err(error) = forwarding.await
            && error.is_panic()
        {
            tracing::error!(
                address = %self.address,
                %error,
                "forwarding WebTransport sessions panicked"
            );
        }
        self.endpoint.close(wtransport::VarInt::from_u32(0), reason);
    }
}

impl Drop for BoundListener {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(forwarding) = self.forwarding.take() {
            forwarding.abort();
        }
    }
}

/// Forwards each session `endpoint` accepts to `sessions` until `stop`.
async fn forward_sessions(
    endpoint: Arc<Endpoint<Server>>,
    sessions: mpsc::Sender<IncomingSession>,
    stop: CancellationToken,
) {
    loop {
        let incoming = tokio::select! {
            () = stop.cancelled() => return,
            incoming = endpoint.accept() => incoming,
        };
        tokio::select! {
            () = stop.cancelled() => return,
            sent = sessions.send(incoming) => if sent.is_err() { return },
        }
    }
}
