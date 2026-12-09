//! Stand-ins and probes for tests of the stream listener's addresses.

use std::net::IpAddr;

use super::LanAddresses;

/// LAN addresses that tests change as an interface's address would.
#[derive(Default)]
pub(crate) struct StandInLanAddresses(pub(crate) std::sync::Mutex<Vec<IpAddr>>);

impl StandInLanAddresses {
    pub(crate) fn new(addresses: Vec<IpAddr>) -> Self {
        Self(std::sync::Mutex::new(addresses))
    }

    pub(crate) fn set(&self, addresses: Vec<IpAddr>) {
        *self.0.lock().unwrap() = addresses;
    }
}

impl LanAddresses for StandInLanAddresses {
    fn current(&self) -> Vec<IpAddr> {
        self.0.lock().unwrap().clone()
    }
}

/// Whether some socket holds UDP `port` at `address`, as a listener bound there does.
#[cfg(target_os = "linux")]
pub(crate) fn udp_port_held(address: IpAddr, port: u16) -> bool {
    matches!(
        std::net::UdpSocket::bind((address, port)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse
    )
}

/// Whether UDP `port` at `address` is free within a few seconds: a closed listener's socket
/// stays open until its endpoint's driver ends.
#[cfg(target_os = "linux")]
pub(crate) async fn udp_port_released(address: IpAddr, port: u16) -> bool {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while udp_port_held(address, port) {
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    true
}
