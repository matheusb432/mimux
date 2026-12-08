//! A wake relay: a page another device serves, such as the home phone's, that wakes the
//! computers on their home network while none of them answers, and the WebTransport certificates a
//! page pins to reach it directly.

use std::{fmt, net::SocketAddrV4};

use jiff::{SignedDuration, Timestamp};
use thiserror::Error;

use crate::phone_relay::PHONE_RELAY_SESSION_PATH;

/// Bounds what a configuration or a server answer can make a client keep and show.
const WAKE_RELAY_ADDRESS_LENGTH_MAX: usize = 256;

/// An `http` or `https` URL naming a host, without credentials or a fragment, which a client
/// opens as a link.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WakeRelayAddress(url::Url);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum WakeRelayAddressError {
    #[error("is longer than {WAKE_RELAY_ADDRESS_LENGTH_MAX} bytes")]
    TooLong,
    #[error("is not a URL")]
    NotUrl,
    #[error("is not an `http` or `https` URL")]
    NotHttp,
    #[error("names no host")]
    NoHost,
    #[error("carries a user name or password")]
    Credentials,
    #[error("carries a fragment")]
    Fragment,
}

impl WakeRelayAddress {
    /// # Errors
    ///
    /// Returns an error when `value` is not an `http` or `https` URL that names a host, or
    /// carries credentials or a fragment.
    pub fn parse(value: &str) -> Result<Self, WakeRelayAddressError> {
        if value.len() > WAKE_RELAY_ADDRESS_LENGTH_MAX {
            return Err(WakeRelayAddressError::TooLong);
        }
        let url = url::Url::parse(value).map_err(|_| WakeRelayAddressError::NotUrl)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(WakeRelayAddressError::NotHttp);
        }
        if url.host().is_none() {
            return Err(WakeRelayAddressError::NoHost);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(WakeRelayAddressError::Credentials);
        }
        if url.fragment().is_some() {
            return Err(WakeRelayAddressError::Fragment);
        }
        Ok(Self(url))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Where the relay lists its WebTransport certificates: the root's
    /// [`PHONE_RELAY_CERTIFICATES_PATH`](crate::phone_relay::PHONE_RELAY_CERTIFICATES_PATH) on
    /// this address's host and port.
    #[must_use]
    pub fn certificates_url(&self) -> url::Url {
        let mut url = self.0.clone();
        url.set_path(crate::phone_relay::PHONE_RELAY_CERTIFICATES_PATH);
        url.set_query(None);
        url
    }

    /// The host and port, the scheme's default port when the address names none.
    fn authority_with_port(&self) -> String {
        let authority = &self.0[url::Position::BeforeHost..url::Position::AfterPort];
        if self.0.port().is_some() {
            return authority.to_owned();
        }
        let port = if self.0.scheme() == "https" { 443 } else { 80 };
        format!("{authority}:{port}")
    }
}

impl fmt::Display for WakeRelayAddress {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for WakeRelayAddress {
    type Err = WakeRelayAddressError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// A wake relay as a box tells a client about it: the configured address, and what the relay last
/// reported about its WebTransport listener.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WakeRelay {
    pub address: WakeRelayAddress,
    /// The IPv4 address and port the relay listens on, absent until it reported them.
    pub listen: Option<SocketAddrV4>,
    pub certificates: WakeRelayCertificates,
}

impl WakeRelay {
    /// The URLs a WebTransport session to the relay may open, in the order to try them: its listen
    /// address when known, since pinned certificates skip host-name checks and an IP literal needs
    /// no name lookup, then the configured address's host and port, which still reaches the relay
    /// once its listen address changed.
    #[must_use]
    pub fn session_urls(&self) -> Vec<String> {
        let configured = session_url_at(&self.address.authority_with_port());
        let Some(listen) = self.listen else {
            return vec![configured];
        };
        let listen = session_url_at(&listen.to_string());
        if listen == configured {
            vec![listen]
        } else {
            vec![listen, configured]
        }
    }
}

fn session_url_at(authority: &str) -> String {
    format!("https://{authority}{PHONE_RELAY_SESSION_PATH}")
}

/// The SHA-256 hash of a certificate's DER encoding, by which a browser pins it. It reads and
/// writes as 64 lowercase hex digits, as the relay lists it and clients keep it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CertificateSha256([u8; 32]);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("a certificate hash is 64 hex digits")]
pub struct CertificateSha256Error;

impl CertificateSha256 {
    #[must_use]
    pub const fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for CertificateSha256 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02x}"))
    }
}

impl std::str::FromStr for CertificateSha256 {
    type Err = CertificateSha256Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
            return Err(CertificateSha256Error);
        };
        if pairs.len() != 32 {
            return Err(CertificateSha256Error);
        }
        let digit = |character: u8| {
            char::from(character)
                .to_digit(16)
                .ok_or(CertificateSha256Error)
        };
        let mut bytes = [0; 32];
        for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
            *byte = u8::try_from((digit(high)? << 4) | digit(low)?)
                .map_err(|_| CertificateSha256Error)?;
        }
        Ok(Self(bytes))
    }
}

/// A certificate the relay's WebTransport listener presents, valid from `not_before` through
/// `not_after` for at most [`Self::VALIDITY_MAX`], the longest browsers pin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WakeRelayCertificate {
    sha256: CertificateSha256,
    not_before: Timestamp,
    not_after: Timestamp,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum WakeRelayCertificateError {
    #[error("the certificate's validity ends before it starts")]
    EndsBeforeStart,
    #[error("the certificate is valid for longer than browsers pin")]
    ValidTooLong,
}

impl WakeRelayCertificate {
    pub const VALIDITY_MAX: SignedDuration = SignedDuration::from_hours(14 * 24);

    /// # Errors
    ///
    /// Returns an error unless `not_before` is before `not_after` and at most
    /// [`Self::VALIDITY_MAX`] earlier.
    pub fn try_new(
        sha256: CertificateSha256,
        not_before: Timestamp,
        not_after: Timestamp,
    ) -> Result<Self, WakeRelayCertificateError> {
        if not_after <= not_before {
            return Err(WakeRelayCertificateError::EndsBeforeStart);
        }
        if not_after.duration_since(not_before) > Self::VALIDITY_MAX {
            return Err(WakeRelayCertificateError::ValidTooLong);
        }
        Ok(Self {
            sha256,
            not_before,
            not_after,
        })
    }

    #[must_use]
    pub const fn sha256(&self) -> &CertificateSha256 {
        &self.sha256
    }

    #[must_use]
    pub const fn not_before(&self) -> Timestamp {
        self.not_before
    }

    #[must_use]
    pub const fn not_after(&self) -> Timestamp {
        self.not_after
    }

    /// Whether a browser whose clock reads `now` accepts the certificate.
    #[must_use]
    pub fn is_valid_at(&self, now: Timestamp) -> bool {
        self.not_before <= now && now <= self.not_after
    }

    #[must_use]
    pub fn is_expired_at(&self, now: Timestamp) -> bool {
        self.not_after < now
    }
}

/// The relay's certificates, at most [`Self::COUNT_MAX`], in the order the relay listed them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WakeRelayCertificates(Vec<WakeRelayCertificate>);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "a wake relay lists at most {} certificates",
    WakeRelayCertificates::COUNT_MAX
)]
pub struct WakeRelayCertificatesError;

impl WakeRelayCertificates {
    /// Room for the year of weekly certificates a relay mints ahead, and more.
    pub const COUNT_MAX: usize = 64;

    /// # Errors
    ///
    /// Returns an error for more than [`Self::COUNT_MAX`] certificates.
    pub fn try_new(
        certificates: Vec<WakeRelayCertificate>,
    ) -> Result<Self, WakeRelayCertificatesError> {
        if certificates.len() > Self::COUNT_MAX {
            return Err(WakeRelayCertificatesError);
        }
        Ok(Self(certificates))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every certificate, expired ones included, as an encoder writes them; readers that choose
    /// certificates use [`Self::unexpired_at`] or [`Self::valid_at`].
    #[must_use]
    pub fn including_expired(&self) -> &[WakeRelayCertificate] {
        &self.0
    }

    /// The certificates not yet expired at `now`, in order.
    pub fn unexpired_at(&self, now: Timestamp) -> impl Iterator<Item = &WakeRelayCertificate> {
        self.0
            .iter()
            .filter(move |certificate| !certificate.is_expired_at(now))
    }

    /// The certificates a browser whose clock reads `now` accepts, in order.
    pub fn valid_at(&self, now: Timestamp) -> impl Iterator<Item = &WakeRelayCertificate> {
        self.0
            .iter()
            .filter(move |certificate| certificate.is_valid_at(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_http_address_on_the_tailnet_parses_and_reads_back_normalized() {
        let address = WakeRelayAddress::parse("http://home-phone:7979").unwrap();
        assert_eq!(address.as_str(), "http://home-phone:7979/");
        assert_eq!(
            WakeRelayAddress::parse("https://phone.example.ts.net/wake")
                .unwrap()
                .as_str(),
            "https://phone.example.ts.net/wake"
        );
    }

    #[test]
    fn addresses_a_link_should_not_open_are_rejected() {
        for (value, error) in [
            ("home-phone:7979", WakeRelayAddressError::NotHttp),
            ("not a url", WakeRelayAddressError::NotUrl),
            ("javascript:alert(1)", WakeRelayAddressError::NotHttp),
            ("file:///etc/passwd", WakeRelayAddressError::NotHttp),
            (
                "http://user:secret@phone:7979/",
                WakeRelayAddressError::Credentials,
            ),
            ("http://phone:7979/#wake", WakeRelayAddressError::Fragment),
        ] {
            assert_eq!(WakeRelayAddress::parse(value), Err(error), "{value}");
        }
        let long = format!("http://phone/{}", "a".repeat(WAKE_RELAY_ADDRESS_LENGTH_MAX));
        assert_eq!(
            WakeRelayAddress::parse(&long),
            Err(WakeRelayAddressError::TooLong)
        );
    }

    const DAY_SECONDS: i64 = 24 * 60 * 60;

    fn at(day: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + day * DAY_SECONDS).unwrap()
    }

    fn certificate(hash: u8, from_day: i64, to_day: i64) -> WakeRelayCertificate {
        WakeRelayCertificate::try_new(CertificateSha256::new([hash; 32]), at(from_day), at(to_day))
            .unwrap()
    }

    fn hashes<'a>(certificates: impl Iterator<Item = &'a WakeRelayCertificate>) -> Vec<u8> {
        certificates
            .map(|certificate| certificate.sha256().as_bytes()[0])
            .collect()
    }

    #[test]
    fn a_certificate_starts_before_it_ends_and_lasts_at_most_what_browsers_pin() {
        let hash = CertificateSha256::new([7; 32]);
        assert!(WakeRelayCertificate::try_new(hash, at(0), at(14)).is_ok());
        assert_eq!(
            WakeRelayCertificate::try_new(
                hash,
                at(0),
                at(14).checked_add(SignedDuration::from_secs(1)).unwrap()
            ),
            Err(WakeRelayCertificateError::ValidTooLong)
        );
        for (from, to) in [(at(1), at(1)), (at(2), at(1))] {
            assert_eq!(
                WakeRelayCertificate::try_new(hash, from, to),
                Err(WakeRelayCertificateError::EndsBeforeStart)
            );
        }
    }

    #[test]
    fn reads_skip_expired_certificates_and_choose_those_valid_now() {
        let certificates = WakeRelayCertificates::try_new(vec![
            certificate(1, -13, -1),
            certificate(2, -6, 7),
            certificate(3, 1, 14),
        ])
        .unwrap();
        assert_eq!(hashes(certificates.unexpired_at(at(0))), [2, 3]);
        assert_eq!(hashes(certificates.valid_at(at(0))), [2]);
        assert_eq!(hashes(certificates.valid_at(at(1))), [2, 3]);
        assert_eq!(
            hashes(certificates.valid_at(at(7))),
            [2, 3],
            "ends inclusive"
        );
        assert_eq!(certificates.including_expired().len(), 3);
    }

    #[test]
    fn a_relay_lists_a_bounded_number_of_certificates() {
        let many = |count| vec![certificate(1, 0, 13); count];
        assert!(WakeRelayCertificates::try_new(many(WakeRelayCertificates::COUNT_MAX)).is_ok());
        assert_eq!(
            WakeRelayCertificates::try_new(many(WakeRelayCertificates::COUNT_MAX + 1)),
            Err(WakeRelayCertificatesError)
        );
    }

    #[test]
    fn a_session_tries_the_listen_address_then_the_configured_host_and_port() {
        let relay = |address: &str, listen: Option<&str>| WakeRelay {
            address: WakeRelayAddress::parse(address).unwrap(),
            listen: listen.map(|listen| listen.parse().unwrap()),
            certificates: WakeRelayCertificates::default(),
        };
        assert_eq!(
            relay("http://home-phone:7979", Some("100.64.0.9:7979")).session_urls(),
            [
                "https://100.64.0.9:7979/relay",
                "https://home-phone:7979/relay"
            ]
        );
        assert_eq!(
            relay("http://100.64.0.9:7979", Some("100.64.0.9:7979")).session_urls(),
            ["https://100.64.0.9:7979/relay"],
            "a configured listen address is tried once"
        );
        assert_eq!(
            relay("http://home-phone:7979/wake?x=1", None).session_urls(),
            ["https://home-phone:7979/relay"]
        );
        assert_eq!(
            relay("http://phone.example.ts.net", None).session_urls(),
            ["https://phone.example.ts.net:80/relay"]
        );
        assert_eq!(
            relay("http://[fd7a:115c::9]:7979", None).session_urls(),
            ["https://[fd7a:115c::9]:7979/relay"]
        );
    }

    #[test]
    fn a_certificate_hash_reads_back_from_its_lowercase_hex() {
        let hash = CertificateSha256::new(std::array::from_fn(|index| {
            u8::try_from(index * 8).unwrap()
        }));
        let hex = hash.to_string();
        assert_eq!(hex.len(), 64);
        assert_eq!(&hex[..6], "000810");
        assert_eq!(hex.parse(), Ok(hash));
        assert_eq!(hex.to_uppercase().parse(), Ok(hash));
        for damaged in [
            "",
            "ab",
            &hex[..63],
            &format!("{hex}0"),
            &format!("zz{}", &hex[2..]),
            &format!("+1{}", &hex[2..]),
        ] {
            assert_eq!(
                damaged.parse::<CertificateSha256>(),
                Err(CertificateSha256Error),
                "{damaged}"
            );
        }
    }

    #[test]
    fn the_certificate_list_is_at_the_root_of_the_configured_host_and_port() {
        assert_eq!(
            WakeRelayAddress::parse("http://home-phone:7979/wake?x=1")
                .unwrap()
                .certificates_url()
                .as_str(),
            "http://home-phone:7979/certificates"
        );
    }
}
