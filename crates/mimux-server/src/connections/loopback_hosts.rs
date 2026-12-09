//! The hosts the loopback listener answers: this computer's loopback addresses and `localhost`
//! names, and this box's Tailscale name, which Tailscale Serve sends as the `Host` of each request
//! it forwards. A page whose own name its DNS points at 127.0.0.1 names neither, so it reaches
//! nothing here.

use std::{
    future::Future,
    net::IpAddr,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, uri::Authority},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use mimux_models::connections::{HttpsConnectionOrigin, TailscaleAccess};

use super::{ConnectionSecurity, pairing_attempts::PairingClient};

/// How long after a request naming an unknown host had the CLI read this box's Tailscale name
/// another such request waits before it may have it read again, which bounds how often refused
/// requests run the CLI.
const TAILSCALE_NAME_CHECK_INTERVAL_MIN: Duration = Duration::from_secs(10);

const X_FORWARDED_FOR: &str = "x-forwarded-for";

const UNKNOWN_HOST_MESSAGE: &str = "This Mimux server answers only at this computer's loopback \
     addresses, localhost names, and its Tailscale name.";

/// What the authority of a request on the loopback listener names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoopbackRequestHost {
    /// A loopback address or a `localhost` name, as this computer's programs and pages name it.
    /// Tailscale Serve passes on the `Host` a tailnet device sends, so a device's request through
    /// Serve can name one too.
    Loopback,
    /// This box's Tailscale name, as a tailnet device's request through Tailscale Serve names it.
    TailscaleName,
}

/// This box's Tailscale name as the loopback listener last learned it.
#[derive(Default)]
pub(super) struct LoopbackHosts {
    tailscale_origin: Mutex<Option<HttpsConnectionOrigin>>,
    /// When a request naming an unknown host last had the CLI read the Tailscale name; held while
    /// it reads, so requests that arrive meanwhile wait for that one read.
    tailscale_checked_at: tokio::sync::Mutex<Option<Instant>>,
}

impl LoopbackHosts {
    /// Notes the Tailscale name an access reports; an unavailable or conflicting access says
    /// nothing about the mapping and keeps what was known.
    pub(super) fn note_tailscale_access(&self, access: &TailscaleAccess) {
        let origin = match access {
            TailscaleAccess::Enabled(origin) => Some(origin.clone()),
            TailscaleAccess::Available => None,
            TailscaleAccess::Conflict(_) | TailscaleAccess::Unavailable(_) => return,
        };
        *self
            .tailscale_origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = origin;
    }

    /// What `authority` names, or `None` for a request to refuse. A host that names neither this
    /// computer nor the known Tailscale name has `read_tailscale_access` read the name again,
    /// at most once per [`TAILSCALE_NAME_CHECK_INTERVAL_MIN`], such as the first request Tailscale
    /// Serve forwards after this server starts.
    async fn admit<F>(
        &self,
        authority: Option<&str>,
        now: Instant,
        read_tailscale_access: impl FnOnce() -> F,
    ) -> Option<LoopbackRequestHost>
    where
        F: Future<Output = TailscaleAccess>,
    {
        let authority = authority?.parse::<Authority>().ok()?;
        let host = authority.host();
        if names_this_computer(host) {
            return Some(LoopbackRequestHost::Loopback);
        }
        if self.names_tailscale(host) {
            return Some(LoopbackRequestHost::TailscaleName);
        }
        let mut checked_at = self.tailscale_checked_at.lock().await;
        if self.names_tailscale(host) {
            return Some(LoopbackRequestHost::TailscaleName);
        }
        if checked_at.is_some_and(|checked_at| {
            now.saturating_duration_since(checked_at) < TAILSCALE_NAME_CHECK_INTERVAL_MIN
        }) {
            return None;
        }
        *checked_at = Some(now);
        self.note_tailscale_access(&read_tailscale_access().await);
        self.names_tailscale(host)
            .then_some(LoopbackRequestHost::TailscaleName)
    }

    fn names_tailscale(&self, host: &str) -> bool {
        let name = host.strip_suffix('.').unwrap_or(host);
        self.tailscale_origin
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|origin| origin.as_origin().host().eq_ignore_ascii_case(name))
    }
}

/// Whom the pairing attempts of a request naming `host` count against. Tailscale Serve writes
/// `X-Forwarded-For` on every request it forwards, so a request that names a loopback host and
/// carries it counts with the forwarded requests whose device is unknown, and not as this
/// computer.
fn pairing_client(host: LoopbackRequestHost, headers: &HeaderMap) -> PairingClient {
    match host {
        LoopbackRequestHost::TailscaleName => tailscale_serve_client_address(headers).map_or(
            PairingClient::UnidentifiedForwarded,
            PairingClient::from_device_address,
        ),
        LoopbackRequestHost::Loopback if headers.contains_key(X_FORWARDED_FOR) => {
            PairingClient::UnidentifiedForwarded
        }
        LoopbackRequestHost::Loopback => PairingClient::ThisComputer,
    }
}

/// The address of the tailnet device whose request Tailscale Serve forwarded: the last one
/// `X-Forwarded-For` lists, which Serve wrote whether it replaced the header or added to one the
/// device sent.
fn tailscale_serve_client_address(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get(X_FORWARDED_FOR)?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Whether `host` is a loopback address or a `localhost` name, which browsers resolve to this
/// computer without asking DNS.
fn names_this_computer(host: &str) -> bool {
    let address = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(address) = address.parse::<IpAddr>() {
        return crate::is_loopback(address.to_canonical());
    }
    let name = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    name == "localhost" || name.ends_with(".localhost")
}

/// Refuses a request on the loopback listener whose authority names neither this computer nor
/// this box's Tailscale name, and tells each request it passes on which client its pairing attempts
/// count against.
pub(crate) async fn admit_loopback(
    State(security): State<ConnectionSecurity>,
    mut request: Request,
    next: Next,
) -> Response {
    let authority = super::request_authority(request.uri(), request.headers()).map(str::to_owned);
    let host = security
        .loopback_hosts
        .admit(authority.as_deref(), Instant::now(), || async {
            security.tailscale.status().await.access
        })
        .await;
    let Some(host) = host else {
        tracing::debug!(
            status = 421,
            authority = super::authority_for_log(authority.as_deref().unwrap_or_default()),
            "refused a loopback request: it names a host this server does not answer"
        );
        return (StatusCode::MISDIRECTED_REQUEST, UNKNOWN_HOST_MESSAGE).into_response();
    };
    let client = pairing_client(host, request.headers());
    request.extensions_mut().insert(client);
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use mimux_models::connections::{TailscaleUnavailable, TailscaleUnavailableReason};

    use super::*;

    const TAILSCALE_ORIGIN: &str = "https://desk.example-tailnet.ts.net";

    fn enabled() -> TailscaleAccess {
        TailscaleAccess::Enabled(HttpsConnectionOrigin::try_new(TAILSCALE_ORIGIN).unwrap())
    }

    /// Reads `access`, counting the read in `reads`.
    fn read(reads: &Cell<u32>, access: TailscaleAccess) -> std::future::Ready<TailscaleAccess> {
        reads.set(reads.get() + 1);
        std::future::ready(access)
    }

    fn forwarded_for(addresses: &str) -> HeaderMap {
        HeaderMap::from_iter([(
            axum::http::HeaderName::from_static(X_FORWARDED_FOR),
            addresses.parse().unwrap(),
        )])
    }

    #[test]
    fn a_forwarded_tailnet_device_is_the_last_address_tailscale_serve_names() {
        let device = |address: &str| PairingClient::from_device_address(address.parse().unwrap());
        for (addresses, expected) in [
            ("100.64.0.7", device("100.64.0.7")),
            ("203.0.113.9, 100.64.0.7", device("100.64.0.7")),
            (" fd7a:115c:a1e0::7 ", device("fd7a:115c:a1e0::7")),
            (
                "100.64.0.7, not an address",
                PairingClient::UnidentifiedForwarded,
            ),
            ("", PairingClient::UnidentifiedForwarded),
        ] {
            assert_eq!(
                pairing_client(
                    LoopbackRequestHost::TailscaleName,
                    &forwarded_for(addresses)
                ),
                expected,
                "{addresses}"
            );
        }
        assert_eq!(
            pairing_client(LoopbackRequestHost::TailscaleName, &HeaderMap::new()),
            PairingClient::UnidentifiedForwarded
        );
    }

    #[test]
    fn a_loopback_host_is_this_computer_unless_a_proxy_forwarded_the_request() {
        assert_eq!(
            pairing_client(LoopbackRequestHost::Loopback, &HeaderMap::new()),
            PairingClient::ThisComputer
        );
        for addresses in ["100.64.0.7", ""] {
            assert_eq!(
                pairing_client(LoopbackRequestHost::Loopback, &forwarded_for(addresses)),
                PairingClient::UnidentifiedForwarded,
                "{addresses}"
            );
        }
    }

    #[test]
    fn loopback_addresses_and_localhost_names_are_this_computer() {
        for host in [
            "127.0.0.1",
            "127.5.5.5",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "localhost",
            "LocalHost.",
            "app.mimux.localhost",
        ] {
            assert!(names_this_computer(host), "{host}");
        }
        for host in [
            "0.0.0.0",
            "[::]",
            "192.168.1.10",
            "100.64.0.5",
            "rebound.example",
            "localhost.example",
            "notlocalhost",
            "",
        ] {
            assert!(!names_this_computer(host), "{host}");
        }
    }

    #[tokio::test]
    async fn requests_name_this_computer_or_the_tailscale_name_with_any_port() {
        let hosts = LoopbackHosts::default();
        hosts.note_tailscale_access(&enabled());
        let reads = Cell::new(0);
        for (authority, expected) in [
            ("127.0.0.1:7681", LoopbackRequestHost::Loopback),
            ("localhost:7681", LoopbackRequestHost::Loopback),
            ("[::1]:7681", LoopbackRequestHost::Loopback),
            (
                "desk.example-tailnet.ts.net",
                LoopbackRequestHost::TailscaleName,
            ),
            (
                "Desk.Example-Tailnet.TS.NET.:443",
                LoopbackRequestHost::TailscaleName,
            ),
        ] {
            assert_eq!(
                hosts
                    .admit(Some(authority), Instant::now(), || read(&reads, enabled()))
                    .await,
                Some(expected),
                "{authority}"
            );
        }
        for authority in [None, Some(""), Some("not a host")] {
            assert_eq!(
                hosts
                    .admit(authority, Instant::now(), || read(&reads, enabled()))
                    .await,
                None,
                "{authority:?}"
            );
        }
        assert_eq!(reads.get(), 0, "a known or unreadable host reads nothing");
    }

    #[tokio::test]
    async fn unknown_hosts_read_the_tailscale_name_at_most_once_per_interval() {
        let hosts = LoopbackHosts::default();
        let start = Instant::now();
        let next_check = start + TAILSCALE_NAME_CHECK_INTERVAL_MIN;
        let reads = Cell::new(0);
        assert_eq!(
            hosts
                .admit(Some("desk.example-tailnet.ts.net"), start, || {
                    read(&reads, enabled())
                })
                .await,
            Some(LoopbackRequestHost::TailscaleName),
            "the first forwarded request learns the name"
        );
        assert_eq!(reads.get(), 1);
        let within_interval =
            start + TAILSCALE_NAME_CHECK_INTERVAL_MIN.saturating_sub(Duration::from_secs(1));
        assert_eq!(
            hosts
                .admit(Some("rebound.example:7681"), within_interval, || {
                    read(&reads, enabled())
                })
                .await,
            None
        );
        assert_eq!(
            reads.get(),
            1,
            "a refused host within the interval reads nothing"
        );
        assert_eq!(
            hosts
                .admit(Some("rebound.example:7681"), next_check, || {
                    read(&reads, TailscaleAccess::Available)
                })
                .await,
            None
        );
        assert_eq!(reads.get(), 2);
        assert_eq!(
            hosts
                .admit(Some("desk.example-tailnet.ts.net"), next_check, || {
                    read(&reads, enabled())
                })
                .await,
            None,
            "disabled access forgets the name until the next read"
        );
        hosts.note_tailscale_access(&enabled());
        hosts.note_tailscale_access(&TailscaleAccess::Unavailable(TailscaleUnavailable {
            reason: TailscaleUnavailableReason::CommandTimedOut,
            message: String::new(),
        }));
        assert_eq!(
            hosts
                .admit(Some("desk.example-tailnet.ts.net"), next_check, || {
                    read(&reads, enabled())
                })
                .await,
            Some(LoopbackRequestHost::TailscaleName),
            "an unavailable access keeps the known name"
        );
        assert_eq!(reads.get(), 2);
    }
}
