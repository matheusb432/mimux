//! The hosts the LAN listener answers: the LAN IP origins it reports, this computer's LAN
//! addresses at the listener's port, which a phone's page at one of them names. A page whose own
//! name its DNS points at this computer names none of them, so it reaches nothing here at any of
//! this computer's addresses.

use std::{
    future::Future,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{StatusCode, uri::Authority},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use mimux_infra::connections::lan_addresses;
use mimux_models::connections::ConnectionOrigin;

/// How long the LAN IP origins the listener read answer requests before a request reads them
/// again, which bounds how often requests read this computer's addresses and how long the listener
/// takes to follow a changed address.
const LAN_ORIGINS_READ_INTERVAL: Duration = Duration::from_secs(1);

const LAN_UNKNOWN_HOST_MESSAGE: &str = "This Mimux server answers LAN requests only at the LAN IP \
     addresses `mimux lan status` reports.";

/// The LAN IP origins the LAN listener at its port last read.
pub(super) struct LanHosts {
    port: u16,
    /// Held while a request reads the origins, so requests that arrive meanwhile wait for that one
    /// read.
    read: tokio::sync::Mutex<Option<LanOriginsRead>>,
}

struct LanOriginsRead {
    read_at: Instant,
    origins: Vec<ConnectionOrigin>,
}

impl LanHosts {
    pub(super) fn new(port: u16) -> Self {
        Self {
            port,
            read: tokio::sync::Mutex::new(None),
        }
    }

    /// Whether `authority` names one of the LAN IP origins `read_origins` lists, which it reads
    /// again once the last read is [`LAN_ORIGINS_READ_INTERVAL`] old.
    async fn admits<F>(
        &self,
        authority: Option<&str>,
        now: Instant,
        read_origins: impl FnOnce() -> F,
    ) -> bool
    where
        F: Future<Output = Vec<ConnectionOrigin>>,
    {
        let Some(origin) = named_origin(authority) else {
            return false;
        };
        let mut read = self.read.lock().await;
        if read.as_ref().is_none_or(|read| {
            now.saturating_duration_since(read.read_at) >= LAN_ORIGINS_READ_INTERVAL
        }) {
            *read = Some(LanOriginsRead {
                read_at: now,
                origins: read_origins().await,
            });
        }
        read.as_ref()
            .is_some_and(|read| read.origins.contains(&origin))
    }
}

/// This computer's LAN addresses as origins at `port`, which the LAN listener reports and answers,
/// read on a blocking thread since reading them reads the routing table and the interfaces.
pub(super) async fn lan_ip_origins(port: u16) -> std::io::Result<Vec<ConnectionOrigin>> {
    let addresses = tokio::task::spawn_blocking(lan_addresses::addresses)
        .await
        .map_err(std::io::Error::other)??;
    Ok(addresses
        .into_iter()
        .filter_map(|ip| ConnectionOrigin::parse(&format!("http://{ip}:{port}")).ok())
        .collect())
}

/// The plain HTTP origin a page that sends `authority` as its requests' host is at.
fn named_origin(authority: Option<&str>) -> Option<ConnectionOrigin> {
    let authority = authority?.parse::<Authority>().ok()?;
    ConnectionOrigin::parse(&format!("http://{authority}")).ok()
}

/// Refuses a request on the LAN listener whose authority names no LAN IP origin the listener
/// reports.
pub(super) async fn admit_lan_host(
    State(hosts): State<Arc<LanHosts>>,
    request: Request,
    next: Next,
) -> Response {
    let authority = super::request_authority(request.uri(), request.headers()).map(str::to_owned);
    let admitted = hosts
        .admits(authority.as_deref(), Instant::now(), || async {
            lan_ip_origins(hosts.port).await.unwrap_or_else(|error| {
                tracing::warn!(
                    %error,
                    "reading this computer's LAN addresses failed, so the LAN listener answers no \
                     host until a later request reads them"
                );
                Vec::new()
            })
        })
        .await;
    if !admitted {
        tracing::debug!(
            status = 421,
            authority = super::authority_for_log(authority.as_deref().unwrap_or_default()),
            "refused a LAN request: it names a host other than this computer's LAN addresses"
        );
        return (StatusCode::MISDIRECTED_REQUEST, LAN_UNKNOWN_HOST_MESSAGE).into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const PORT: u16 = 7682;

    fn origins(origins: &[&str]) -> Vec<ConnectionOrigin> {
        origins
            .iter()
            .map(|origin| ConnectionOrigin::parse(origin).unwrap())
            .collect()
    }

    /// Reads `reported`, counting the read in `reads`.
    fn read(reads: &Cell<u32>, reported: &[&str]) -> std::future::Ready<Vec<ConnectionOrigin>> {
        reads.set(reads.get() + 1);
        std::future::ready(origins(reported))
    }

    #[tokio::test]
    async fn requests_name_a_reported_lan_address_at_the_listener_port() {
        let hosts = LanHosts::new(PORT);
        let reported = || {
            std::future::ready(origins(&[
                "http://192.168.1.20:7682",
                "http://10.0.0.7:7682",
            ]))
        };
        for authority in ["192.168.1.20:7682", "10.0.0.7:7682"] {
            assert!(
                hosts
                    .admits(Some(authority), Instant::now(), reported)
                    .await,
                "{authority}"
            );
        }
        for authority in [
            None,
            Some(""),
            Some("192.168.1.20"),
            Some("192.168.1.20:7681"),
            Some("192.168.1.21:7682"),
            Some("127.0.0.1:7682"),
            Some("localhost:7682"),
            Some("[::1]:7682"),
            Some("rebound.example:7682"),
            Some("user@192.168.1.20:7682"),
            Some("192.168.1.20:7682/path"),
        ] {
            assert!(
                !hosts.admits(authority, Instant::now(), reported).await,
                "{authority:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_listener_on_the_default_http_port_answers_hosts_without_a_port() {
        let hosts = LanHosts::new(80);
        let reported = || std::future::ready(origins(&["http://192.168.1.20:80"]));
        for authority in ["192.168.1.20", "192.168.1.20:80"] {
            assert!(
                hosts
                    .admits(Some(authority), Instant::now(), reported)
                    .await,
                "{authority}"
            );
        }
    }

    #[tokio::test]
    async fn the_origins_are_read_again_once_the_last_read_is_an_interval_old() {
        let hosts = LanHosts::new(PORT);
        let reads = Cell::new(0);
        let start = Instant::now();
        assert!(
            hosts
                .admits(Some("192.168.1.20:7682"), start, || {
                    read(&reads, &["http://192.168.1.20:7682"])
                })
                .await
        );
        let within_interval =
            start + LAN_ORIGINS_READ_INTERVAL.saturating_sub(Duration::from_millis(1));
        assert!(
            !hosts
                .admits(Some("192.168.1.30:7682"), within_interval, || {
                    read(&reads, &["http://192.168.1.30:7682"])
                })
                .await,
            "an address new within the interval waits for the next read"
        );
        assert_eq!(reads.get(), 1, "requests within the interval read nothing");
        let next_read = start + LAN_ORIGINS_READ_INTERVAL;
        assert!(
            hosts
                .admits(Some("192.168.1.30:7682"), next_read, || {
                    read(&reads, &["http://192.168.1.30:7682"])
                })
                .await
        );
        assert_eq!(reads.get(), 2);
        assert!(
            !hosts
                .admits(Some("192.168.1.20:7682"), next_read, || {
                    read(&reads, &["http://192.168.1.30:7682"])
                })
                .await,
            "an address this computer no longer has is refused"
        );
        assert_eq!(reads.get(), 2);
    }
}
