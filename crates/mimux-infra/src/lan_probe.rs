//! Whether a machine answers a direct connection on the local network, which tells a machine that
//! is up from one that is asleep or off.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::Duration,
};

use mimux_models::RemoteHostLanProbe;

/// Connects to one port of a machine's local address, within a bounded wait.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LanProbe {
    port: u16,
    wait: Duration,
}

impl LanProbe {
    /// Probes `ssh`'s port, which a box Mimux reaches over `ssh` listens on; a machine that is up
    /// answers it within milliseconds on its local network.
    pub const SSH: Self = Self {
        port: 22,
        wait: Duration::from_millis(1_500),
    };

    #[cfg(test)]
    const fn at(port: u16, wait: Duration) -> Self {
        Self { port, wait }
    }

    /// Whether the machine at `address` accepted or refused a connection, either of which only a
    /// running machine sends, or stayed silent through the wait.
    pub async fn probe(self, address: Ipv4Addr) -> RemoteHostLanProbe {
        let connecting = tokio::net::TcpStream::connect(SocketAddrV4::new(address, self.port));
        match tokio::time::timeout(self.wait, connecting).await {
            Ok(Ok(_)) => RemoteHostLanProbe::Answered,
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                RemoteHostLanProbe::Answered
            }
            Ok(Err(_)) | Err(_) => RemoteHostLanProbe::Silent,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_millis(300);

    #[tokio::test]
    async fn a_machine_that_accepts_or_refuses_answers_and_one_that_stays_silent_does_not() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let open = listener.local_addr().unwrap().port();
        assert_eq!(
            LanProbe::at(open, WAIT).probe(Ipv4Addr::LOCALHOST).await,
            RemoteHostLanProbe::Answered
        );
        drop(listener);
        assert_eq!(
            LanProbe::at(open, WAIT).probe(Ipv4Addr::LOCALHOST).await,
            RemoteHostLanProbe::Answered,
            "a refusal comes from a running machine"
        );
        // TEST-NET-1 is never assigned, so nothing answers it within the wait.
        assert_eq!(
            LanProbe::at(22, WAIT)
                .probe(Ipv4Addr::new(192, 0, 2, 1))
                .await,
            RemoteHostLanProbe::Silent
        );
    }
}
