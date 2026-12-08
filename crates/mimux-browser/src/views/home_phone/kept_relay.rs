//! The wake relay the app keeps for when no computer answers: the address the box in use names,
//! the address the relay's listener reported, and the certificates a session to it pins, kept as
//! one value so the home phone screen needs nothing but local storage.

use std::{fmt, net::SocketAddrV4, str::FromStr};

use jiff::Timestamp;
use mimux_models::{
    connections::wake_relay::{
        CertificateSha256, WakeRelay, WakeRelayAddress, WakeRelayCertificate, WakeRelayCertificates,
    },
    phone_relay::PhoneRelayCertificates,
};
use serde::{Deserialize, Serialize};

use crate::shared::browser_storage::{BrowserStorageKey, local_storage};

const KEPT_RELAY_STORAGE_KEY: BrowserStorageKey<KeptRelay> =
    BrowserStorageKey::new("mimux.wake_relay.v2");
/// The address alone, as apps kept it before the relay spoke WebTransport.
const ADDRESS_STORAGE_KEY: BrowserStorageKey<WakeRelayAddress> =
    BrowserStorageKey::new("mimux.wake_relay.v1");

/// The wake relay this page's app keeps, which a damaged stored value forgets; an address kept
/// before certificates existed becomes a relay with none.
pub(crate) fn load_wake_relay() -> Option<WakeRelay> {
    let storage = local_storage()?;
    if let Ok(Some(KeptRelay(relay))) = KEPT_RELAY_STORAGE_KEY.read(&storage) {
        return Some(relay);
    }
    let address = ADDRESS_STORAGE_KEY.read(&storage).ok().flatten()?;
    let relay = WakeRelay {
        address,
        listen: None,
        certificates: WakeRelayCertificates::default(),
    };
    save_wake_relay(Some(&relay));
    Some(relay)
}

/// Keeps `relay` for the next launch, or forgets the one kept; a full or refused storage only
/// costs the app the relay while no computer has answered since it started.
pub(crate) fn save_wake_relay(relay: Option<&WakeRelay>) {
    let Some(storage) = local_storage() else {
        return;
    };
    let _ = ADDRESS_STORAGE_KEY.remove(&storage);
    let _ = match relay {
        Some(relay) => KEPT_RELAY_STORAGE_KEY.write(&storage, &KeptRelay(relay.clone())),
        None => KEPT_RELAY_STORAGE_KEY.remove(&storage),
    };
}

/// What the app keeps after the box in use named `named`: a box that names no relay, or another
/// address, replaces everything; one that names the kept address replaces the certificates only
/// with a list that has some, since a box that could not reach the relay sends none.
pub(crate) fn learned_from_box(
    kept: Option<&WakeRelay>,
    named: Option<&WakeRelay>,
) -> Option<WakeRelay> {
    let named = named?;
    let Some(kept) = kept.filter(|kept| kept.address == named.address) else {
        return Some(named.clone());
    };
    let certificates = if named.certificates.is_empty() {
        &kept.certificates
    } else {
        &named.certificates
    };
    Some(WakeRelay {
        address: named.address.clone(),
        listen: named.listen.or(kept.listen),
        certificates: certificates.clone(),
    })
}

/// What the app keeps after the relay itself reported its listener and certificates.
pub(crate) fn learned_from_relay(kept: &WakeRelay, reported: &PhoneRelayCertificates) -> WakeRelay {
    WakeRelay {
        address: kept.address.clone(),
        listen: Some(reported.listen),
        certificates: if reported.certificates.is_empty() {
            kept.certificates.clone()
        } else {
            reported.certificates.clone()
        },
    }
}

/// The hashes a session started at `now` pins: the kept certificates valid now, at most the two
/// that started last, since the relay serves one of the two whose windows overlap.
pub(crate) fn pinned_hashes(relay: &WakeRelay, now: Timestamp) -> Vec<CertificateSha256> {
    let mut valid = relay.certificates.valid_at(now).collect::<Vec<_>>();
    valid.sort_by_key(|certificate| std::cmp::Reverse(certificate.not_before()));
    valid
        .into_iter()
        .take(PINNED_HASHES_MAX)
        .map(|certificate| *certificate.sha256())
        .collect()
}

const PINNED_HASHES_MAX: usize = 2;

/// A kept relay as local storage holds it, as JSON.
struct KeptRelay(WakeRelay);

#[derive(Deserialize, Serialize)]
struct StoredRelay {
    address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listen: Option<String>,
    #[serde(default)]
    certificates: Vec<StoredCertificate>,
}

#[derive(Deserialize, Serialize)]
struct StoredCertificate {
    sha256: String,
    not_before: i64,
    not_after: i64,
}

impl FromStr for KeptRelay {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let stored = serde_json::from_str::<StoredRelay>(value).map_err(|_| ())?;
        let certificates = stored
            .certificates
            .into_iter()
            .map(|certificate| {
                WakeRelayCertificate::try_new(
                    certificate
                        .sha256
                        .parse::<CertificateSha256>()
                        .map_err(|_| ())?,
                    Timestamp::from_second(certificate.not_before).map_err(|_| ())?,
                    Timestamp::from_second(certificate.not_after).map_err(|_| ())?,
                )
                .map_err(|_| ())
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self(WakeRelay {
            address: WakeRelayAddress::parse(&stored.address).map_err(|_| ())?,
            listen: stored
                .listen
                .map(|listen| listen.parse::<SocketAddrV4>().map_err(|_| ()))
                .transpose()?,
            certificates: WakeRelayCertificates::try_new(certificates).map_err(|_| ())?,
        }))
    }
}

impl fmt::Display for KeptRelay {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stored = StoredRelay {
            address: self.0.address.to_string(),
            listen: self.0.listen.map(|listen| listen.to_string()),
            certificates: self
                .0
                .certificates
                .including_expired()
                .iter()
                .map(|certificate| StoredCertificate {
                    sha256: certificate.sha256().to_string(),
                    not_before: certificate.not_before().as_second(),
                    not_after: certificate.not_after().as_second(),
                })
                .collect(),
        };
        formatter.write_str(&serde_json::to_string(&stored).map_err(|_| fmt::Error)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_SECONDS: i64 = 24 * 60 * 60;

    fn at(day: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + day * DAY_SECONDS).unwrap()
    }

    fn certificate(hash: u8, from_day: i64, to_day: i64) -> WakeRelayCertificate {
        WakeRelayCertificate::try_new(CertificateSha256::new([hash; 32]), at(from_day), at(to_day))
            .unwrap()
    }

    fn relay(
        address: &str,
        listen: Option<&str>,
        certificates: &[WakeRelayCertificate],
    ) -> WakeRelay {
        WakeRelay {
            address: WakeRelayAddress::parse(address).unwrap(),
            listen: listen.map(|listen| listen.parse().unwrap()),
            certificates: WakeRelayCertificates::try_new(certificates.to_vec()).unwrap(),
        }
    }

    #[test]
    fn a_kept_relay_reads_back_what_it_wrote() {
        let kept = relay(
            "http://home-phone:7979/",
            Some("100.64.0.7:7979"),
            &[certificate(0xab, 0, 13), certificate(0x01, 6, 19)],
        );
        let text = KeptRelay(kept.clone()).to_string();
        assert_eq!(text.parse::<KeptRelay>().map(|read| read.0), Ok(kept));
        let without_listen = relay("http://home-phone:7979/", None, &[]);
        assert_eq!(
            KeptRelay(without_listen.clone())
                .to_string()
                .parse::<KeptRelay>()
                .map(|read| read.0),
            Ok(without_listen)
        );
    }

    #[test]
    fn a_damaged_kept_relay_reads_as_nothing() {
        for damaged in [
            "",
            "http://home-phone:7979/",
            r#"{"address":"not a url"}"#,
            r#"{"address":"http://home-phone:7979/","listen":"home-phone:7979"}"#,
            r#"{"address":"http://home-phone:7979/","certificates":[{"sha256":"ab","not_before":0,"not_after":1}]}"#,
            r#"{"address":"http://home-phone:7979/","certificates":[{"sha256":"zz00000000000000000000000000000000000000000000000000000000000000","not_before":0,"not_after":1}]}"#,
        ] {
            assert!(damaged.parse::<KeptRelay>().is_err(), "{damaged}");
        }
    }

    #[test]
    fn a_box_naming_the_kept_relay_replaces_its_certificates_only_with_some() {
        let kept = relay(
            "http://home-phone:7979/",
            Some("100.64.0.7:7979"),
            &[certificate(1, 0, 13)],
        );
        let without = relay("http://home-phone:7979/", None, &[]);
        assert_eq!(
            learned_from_box(Some(&kept), Some(&without)),
            Some(kept.clone())
        );
        let fresh = relay(
            "http://home-phone:7979/",
            Some("100.64.0.8:7979"),
            &[certificate(2, 6, 19)],
        );
        assert_eq!(learned_from_box(Some(&kept), Some(&fresh)), Some(fresh));
    }

    #[test]
    fn a_box_naming_another_relay_or_none_drops_what_the_app_kept() {
        let kept = relay(
            "http://home-phone:7979/",
            Some("100.64.0.7:7979"),
            &[certificate(1, 0, 13)],
        );
        let other = relay("http://other-phone:7979/", None, &[]);
        assert_eq!(learned_from_box(Some(&kept), Some(&other)), Some(other));
        assert_eq!(learned_from_box(Some(&kept), None), None);
        assert_eq!(learned_from_box(None, None), None);
    }

    #[test]
    fn the_relay_reports_its_listener_and_a_list_with_certificates_replaces_the_kept_one() {
        let kept = relay("http://home-phone:7979/", None, &[certificate(1, 0, 13)]);
        let reported = PhoneRelayCertificates {
            listen: "100.64.0.7:7979".parse().unwrap(),
            certificates: WakeRelayCertificates::try_new(vec![certificate(2, 6, 19)]).unwrap(),
        };
        assert_eq!(
            learned_from_relay(&kept, &reported),
            relay(
                "http://home-phone:7979/",
                Some("100.64.0.7:7979"),
                &[certificate(2, 6, 19)]
            )
        );
        let empty = PhoneRelayCertificates {
            listen: "100.64.0.7:7979".parse().unwrap(),
            certificates: WakeRelayCertificates::default(),
        };
        assert_eq!(
            learned_from_relay(&kept, &empty),
            relay(
                "http://home-phone:7979/",
                Some("100.64.0.7:7979"),
                &[certificate(1, 0, 13)]
            )
        );
    }

    #[test]
    fn a_session_pins_at_most_the_two_latest_certificates_valid_now() {
        let kept = relay(
            "http://home-phone:7979/",
            None,
            &[
                certificate(1, -14, -1),
                certificate(2, 0, 13),
                certificate(3, 3, 16),
                certificate(4, 5, 18),
                certificate(5, 20, 33),
            ],
        );
        let pinned = pinned_hashes(&kept, at(6));
        assert_eq!(
            pinned,
            [
                CertificateSha256::new([4; 32]),
                CertificateSha256::new([3; 32])
            ]
        );
        assert_eq!(
            pinned_hashes(&kept, at(40)),
            Vec::<CertificateSha256>::new()
        );
    }
}
