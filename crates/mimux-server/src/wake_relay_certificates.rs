//! The wake relay's WebTransport certificates as this box last read them from the relay, which it
//! passes on to the clients it authenticates so their pages can pin them.

use std::time::Duration;

use mimux_infra::connections::wake_relay_certificates::{
    WakeRelayCertificateSource, WakeRelayCertificatesError,
};
use mimux_models::{
    connections::wake_relay::{WakeRelayAddress, WakeRelayCertificates},
    phone_relay::PhoneRelayCertificates,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// How often the list is read again while the relay answers, by the wall clock, which keeps
/// running while the computer sleeps; the relay mints its certificates months ahead, so the list
/// changes slowly.
const REFRESH_INTERVAL: jiff::SignedDuration = jiff::SignedDuration::from_hours(6);
/// How often the follower wakes to read the list when it is due, and so how soon a failed read is
/// tried again, as while the phone is away from home.
const RETRY_INTERVAL: Duration = Duration::from_mins(5);

/// The relay's last list this box read, kept in memory.
#[derive(Clone)]
pub(crate) struct WakeRelayCertificateList(watch::Sender<Option<PhoneRelayCertificates>>);

impl Default for WakeRelayCertificateList {
    fn default() -> Self {
        Self(watch::Sender::new(None))
    }
}

impl WakeRelayCertificateList {
    /// The address the relay listens on and its certificates that have not expired at `now`, as
    /// last read; none before the first read succeeds.
    pub(crate) fn current(
        &self,
        now: jiff::Timestamp,
    ) -> (Option<std::net::SocketAddrV4>, WakeRelayCertificates) {
        let list = self.0.borrow();
        let Some(list) = list.as_ref() else {
            return (None, WakeRelayCertificates::default());
        };
        let unexpired = list.certificates.unexpired_at(now).copied().collect();
        (
            Some(list.listen),
            WakeRelayCertificates::try_new(unexpired).unwrap_or_default(),
        )
    }

    /// Reads `relay`'s list now, then whenever [`read_due`] says so, checking every
    /// [`RETRY_INTERVAL`] of the time the computer is awake, keeping the last list read, until
    /// `cancellation`.
    pub(crate) async fn follow(
        self,
        source: WakeRelayCertificateSource,
        relay: WakeRelayAddress,
        cancellation: CancellationToken,
    ) {
        let mut failing = false;
        let mut read_at = None;
        loop {
            if read_due(read_at, jiff::Timestamp::now()) {
                let fetched = tokio::select! {
                    () = cancellation.cancelled() => return,
                    fetched = source.fetch(&relay) => fetched,
                };
                let failed = fetched.is_err();
                read_at = self
                    .keep(fetched, failing)
                    .then(jiff::Timestamp::now)
                    .or(read_at);
                failing = failed;
            }
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = tokio::time::sleep(RETRY_INTERVAL) => {}
            }
        }
    }

    /// Keeps a list just read, or the last one after a failed read, which `failing_before` says
    /// followed another failure; whether the read succeeded.
    fn keep(
        &self,
        fetched: Result<PhoneRelayCertificates, WakeRelayCertificatesError>,
        failing_before: bool,
    ) -> bool {
        match fetched {
            Ok(list) => {
                tracing::debug!(
                    certificates = list.certificates.including_expired().len(),
                    "read the wake relay's certificates"
                );
                self.0.send_replace(Some(list));
                true
            }
            Err(error) => {
                log_failure(error, failing_before);
                false
            }
        }
    }
}

/// Whether the list is due at `now` after the last successful read at `read_at`: before any, once
/// [`REFRESH_INTERVAL`] has passed on the wall clock, and when the clock moved back past it.
fn read_due(read_at: Option<jiff::Timestamp>, now: jiff::Timestamp) -> bool {
    read_at.is_none_or(|read_at| now < read_at || now.duration_since(read_at) >= REFRESH_INTERVAL)
}

/// Warns of the first failure in a row, and notes the ones that follow, as while the phone is
/// away from home, only at debug level.
fn log_failure(error: WakeRelayCertificatesError, again: bool) {
    let error = format!("{:#}", anyhow::Error::from(error));
    if again {
        tracing::debug!(error, "reading the wake relay's certificates failed again");
    } else {
        tracing::warn!(error, "reading the wake relay's certificates failed");
    }
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddrV4};

    use mimux_models::connections::wake_relay::{CertificateSha256, WakeRelayCertificate};

    use super::*;

    #[test]
    fn a_failed_read_keeps_the_last_list_and_retries_sooner() {
        let now = jiff::Timestamp::now();
        let certificate = WakeRelayCertificate::try_new(
            CertificateSha256::new([1; 32]),
            now - jiff::SignedDuration::from_hours(24),
            now + jiff::SignedDuration::from_hours(24),
        )
        .unwrap();
        let listen = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 7980);
        let certificates = WakeRelayCertificates::try_new(vec![certificate]).unwrap();
        let list = WakeRelayCertificateList::default();

        let read = list.keep(
            Ok(PhoneRelayCertificates {
                listen,
                certificates: certificates.clone(),
            }),
            false,
        );
        let failed = list.keep(Err(WakeRelayCertificatesError::TooLarge), false);

        assert!(read);
        assert!(!failed);
        assert_eq!(list.current(now), (Some(listen), certificates));
    }

    #[test]
    fn the_list_is_read_first_then_once_the_wall_clock_passes_the_refresh_interval() {
        let read_at = jiff::Timestamp::from_second(1_800_000_000).unwrap();
        let after = |seconds: i64| read_at + jiff::SignedDuration::from_secs(seconds);
        let refresh = REFRESH_INTERVAL.as_secs();

        assert!(read_due(None, read_at));
        assert!(!read_due(Some(read_at), read_at));
        assert!(!read_due(Some(read_at), after(refresh - 1)));
        assert!(
            read_due(Some(read_at), after(refresh)),
            "however little of that the computer spent awake"
        );
        assert!(read_due(Some(read_at), after(-1)), "the clock moved back");
    }
}
