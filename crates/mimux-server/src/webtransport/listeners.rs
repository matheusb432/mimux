//! The stream listener binds loopback, the configured proxy stream address and the addresses mapped
//! by Tailscale Serve.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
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

/// Which addresses the stream listener binds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ListenerAddressChoice {
    /// Only this address, whatever routes are enabled, as `--webtransport-interface` asks.
    Fixed(IpAddr),
    /// The HTTP listener's loopback address, both families' loopback addresses, and the addresses
    /// of the enabled access routes.
    Routed {
        loopback: IpAddr,
        proxy_stream_ip: Option<IpAddr>,
    },
}

impl ListenerAddressChoice {
    /// The address that must bind for the server to start, whose port the others share.
    pub(crate) const fn primary(self) -> IpAddr {
        match self {
            Self::Fixed(address)
            | Self::Routed {
                loopback: address, ..
            } => address,
        }
    }

    /// Whether the enabled access routes change what the listener binds.
    pub(crate) const fn follows_routes(self) -> bool {
        matches!(self, Self::Routed { .. })
    }

    pub(crate) fn addresses(
        self,
        tailscale_serve: Option<&TailscaleNodeAddresses>,
    ) -> BTreeSet<IpAddr> {
        match self {
            Self::Fixed(address) => BTreeSet::from([address]),
            Self::Routed {
                loopback,
                proxy_stream_ip,
            } => {
                let mut addresses = BTreeSet::from([
                    loopback,
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST),
                ]);
                addresses.extend(proxy_stream_ip);
                if let Some(tailscale_addresses) = tailscale_serve {
                    addresses.extend(tailscale_addresses.as_slice());
                }
                addresses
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
