//! The wake relay: an HTTP listener on the phone's tailnet address that serves a page of the
//! computers the phone wakes, so another device on the tailnet can wake one through the phone.
//! Access is by tailnet policy alone; the page has no login.

mod access;
mod page;
mod server;
mod wake_limit;
mod wording;

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Arc, Mutex, PoisonError},
    thread::{self, JoinHandle},
    time::Duration,
};

use tokio::sync::oneshot;

pub use self::{
    page::PAGE_REFRESH_INTERVAL,
    wake_limit::{WAKE_REQUEST_WINDOW, WAKE_REQUESTS_MAX},
};
use crate::watch::ComputerWatch;

/// The port the relay listens at on the phone's tailnet address.
pub const RELAY_PORT: u16 = 7979;
/// How often the relay looks for its address while it has none, and checks that the one it listens
/// at is still the phone's.
pub const LISTEN_ADDRESS_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// What the relay is doing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayStatus {
    /// It has not looked for its address yet.
    Starting,
    /// It serves its page at `address`.
    Listening { address: SocketAddrV4 },
    /// The phone has no tailnet address, as while Tailscale is off, so it listens on nothing.
    NoTailnetAddress,
    /// The phone refused it `address`, as when another app holds the port.
    CannotListen { address: SocketAddrV4 },
    /// It could not start at all.
    Stopped,
}

impl RelayStatus {
    /// The page's address while the relay serves it: `http://100.64.0.12:7979/`.
    #[must_use]
    pub fn page_address(self) -> Option<String> {
        match self {
            Self::Listening { address } => Some(format!("http://{address}/")),
            _ => None,
        }
    }
}

/// Where and how the relay listens.
pub struct RelaySettings {
    pub port: u16,
    pub address_check_interval: Duration,
    /// The address to listen at, or `None` while there is none.
    pub listen_address: Box<dyn Fn() -> Option<Ipv4Addr> + Send>,
}

impl RelaySettings {
    /// At [`RELAY_PORT`] on the phone's tailnet address.
    #[must_use]
    pub fn on_tailnet() -> Self {
        Self {
            port: RELAY_PORT,
            address_check_interval: LISTEN_ADDRESS_CHECK_INTERVAL,
            listen_address: Box::new(tailnet_address),
        }
    }
}

/// The relay's thread, which stops when this drops.
pub struct Relay {
    status: Arc<Mutex<RelayStatus>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Relay {
    /// Starts the relay on a thread of its own, serving `watch`'s computers.
    pub fn start(watch: ComputerWatch, settings: RelaySettings) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let status = Arc::new(Mutex::new(RelayStatus::Starting));
        let (stop_sender, stop) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("wake-relay".to_owned())
            .spawn({
                let status = Arc::clone(&status);
                move || runtime.block_on(server::run(watch, settings, status, stop))
            })?;
        Ok(Self {
            status,
            stop: Some(stop_sender),
            thread: Some(thread),
        })
    }

    #[must_use]
    pub fn status(&self) -> RelayStatus {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            // The thread has ended already when the receiver has gone.
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("the wake relay's thread panicked");
        }
    }
}

/// The phone's address on the tailnet, which Tailscale gives from 100.64.0.0/10.
#[must_use]
pub fn tailnet_address() -> Option<Ipv4Addr> {
    let interfaces = match if_addrs::get_if_addrs() {
        Ok(interfaces) => interfaces,
        Err(error) => {
            log::warn!("cannot list the phone's interfaces: {error}");
            return None;
        }
    };
    interfaces
        .into_iter()
        .find_map(|interface| match interface.addr {
            if_addrs::IfAddr::V4(address) if is_tailnet_address(address.ip) => Some(address.ip),
            _ => None,
        })
}

const fn is_tailnet_address(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    first == 100 && second & 0b1100_0000 == 0b0100_0000
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::is_tailnet_address;

    #[test]
    fn a_tailnet_address_is_in_tailscales_shared_range() {
        for address in [
            Ipv4Addr::new(100, 64, 0, 1),
            Ipv4Addr::new(100, 64, 0, 12),
            Ipv4Addr::new(100, 127, 255, 254),
        ] {
            assert!(is_tailnet_address(address), "{address}");
        }
        for address in [
            Ipv4Addr::new(100, 63, 255, 255),
            Ipv4Addr::new(100, 128, 0, 1),
            Ipv4Addr::new(192, 0, 2, 146),
            Ipv4Addr::LOCALHOST,
        ] {
            assert!(!is_tailnet_address(address), "{address}");
        }
    }
}
