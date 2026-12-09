//! The pairing codes clients may try: a few per client each minute, under a cap for every client
//! together, which bounds a client that counts as several, such as a device with several
//! addresses.

use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    time::{Duration, Instant},
};

/// Pairing attempts one client may make within [`PAIRING_ATTEMPT_WINDOW`].
const PAIRING_ATTEMPTS_PER_CLIENT_MAX: usize = 5;
/// Pairing attempts every client together may make within [`PAIRING_ATTEMPT_WINDOW`], which
/// bounds how many codes a client with many addresses can guess before a code expires.
const PAIRING_ATTEMPTS_MAX: usize = 20;
const PAIRING_ATTEMPT_WINDOW: Duration = Duration::from_mins(1);

/// Whom a pairing attempt counts against.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum PairingClient {
    /// A request on the local socket, or one on the loopback listener that names a loopback host
    /// and that no proxy forwarded, as this computer's programs and pages send.
    ThisComputer,
    /// A device by its address: a LAN device's own, or the tailnet address Tailscale Serve names
    /// for the device whose request it forwards.
    Device(IpAddr),
    /// A request forwarded to the loopback listener whose device the server does not tell apart:
    /// one that names the Tailscale name with no readable `X-Forwarded-For`, or one that names a
    /// loopback host and carries `X-Forwarded-For`, as a tailnet device's request does when the
    /// device sends a loopback `Host` through Tailscale Serve. They share one client's attempts.
    UnidentifiedForwarded,
}

impl PairingClient {
    /// The device at `address`, in its standard form, so an IPv4-mapped IPv6 address counts as
    /// the IPv4 address it maps.
    pub(super) fn from_device_address(address: IpAddr) -> Self {
        Self::Device(address.to_canonical())
    }
}

/// A pairing attempt refused because its client, or every client together, used up the window's
/// attempts.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct PairingAttemptsExhausted;

/// The pairing attempts within the window, overall and by client, oldest first. Each client's
/// attempts are also among the overall ones, so at most [`PAIRING_ATTEMPTS_MAX`] clients are
/// kept.
#[derive(Default)]
pub(super) struct PairingAttempts {
    all: VecDeque<Instant>,
    clients: HashMap<PairingClient, VecDeque<Instant>>,
}

impl PairingAttempts {
    /// Takes an attempt for `client` at `now`, unless its own or every client's attempts within
    /// the window are used up.
    pub(super) fn take(
        &mut self,
        client: PairingClient,
        now: Instant,
    ) -> Result<(), PairingAttemptsExhausted> {
        let within_window =
            |taken: &Instant| now.saturating_duration_since(*taken) < PAIRING_ATTEMPT_WINDOW;
        self.all.retain(within_window);
        self.clients.retain(|_, attempts| {
            attempts.retain(within_window);
            !attempts.is_empty()
        });
        let client_attempts = self.clients.get(&client).map_or(0, VecDeque::len);
        if client_attempts >= PAIRING_ATTEMPTS_PER_CLIENT_MAX
            || self.all.len() >= PAIRING_ATTEMPTS_MAX
        {
            return Err(PairingAttemptsExhausted);
        }
        self.all.push_back(now);
        self.clients.entry(client).or_default().push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(last_octet: u8) -> PairingClient {
        PairingClient::from_device_address(IpAddr::from([100, 64, 0, last_octet]))
    }

    #[test]
    fn a_client_past_its_attempts_waits_for_the_window_while_others_still_pair() {
        let start = Instant::now();
        let mut attempts = PairingAttempts::default();
        for second in 0..5 {
            assert_eq!(
                attempts.take(device(1), start + Duration::from_secs(second)),
                Ok(())
            );
        }
        let later = start + Duration::from_secs(30);
        assert_eq!(
            attempts.take(device(1), later),
            Err(PairingAttemptsExhausted)
        );
        assert_eq!(attempts.take(device(2), later), Ok(()));
        assert_eq!(attempts.take(PairingClient::ThisComputer, later), Ok(()));
        assert_eq!(
            attempts.take(device(1), start + PAIRING_ATTEMPT_WINDOW),
            Ok(()),
            "the oldest attempt left the window"
        );
        assert_eq!(
            attempts.take(device(1), start + PAIRING_ATTEMPT_WINDOW),
            Err(PairingAttemptsExhausted)
        );
    }

    #[test]
    fn a_mapped_ipv4_address_spends_the_attempts_of_its_ipv4_address() {
        let start = Instant::now();
        let mut attempts = PairingAttempts::default();
        for _ in 0..PAIRING_ATTEMPTS_PER_CLIENT_MAX {
            assert_eq!(attempts.take(device(1), start), Ok(()));
        }
        let mapped = PairingClient::from_device_address(
            std::net::Ipv4Addr::new(100, 64, 0, 1)
                .to_ipv6_mapped()
                .into(),
        );
        assert_eq!(attempts.take(mapped, start), Err(PairingAttemptsExhausted));
    }

    #[test]
    fn every_client_together_stops_at_the_cap_and_keeps_only_the_windows_clients() {
        let start = Instant::now();
        let mut attempts = PairingAttempts::default();
        for client in 0..20 {
            assert_eq!(attempts.take(device(client), start), Ok(()));
        }
        assert_eq!(
            attempts.take(device(20), start),
            Err(PairingAttemptsExhausted)
        );
        assert_eq!(
            attempts.take(PairingClient::UnidentifiedForwarded, start),
            Err(PairingAttemptsExhausted)
        );
        assert_eq!(attempts.clients.len(), 20);
        let next_window = start + PAIRING_ATTEMPT_WINDOW;
        assert_eq!(attempts.take(device(20), next_window), Ok(()));
        assert_eq!(
            attempts.clients.len(),
            1,
            "clients whose attempts left the window are forgotten"
        );
    }
}
