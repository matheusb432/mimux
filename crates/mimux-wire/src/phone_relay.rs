//! The phone relay's JSON: the frames a page and the relay exchange over WebTransport, framed by
//! [`streaming`](crate::streaming) within [`PHONE_RELAY_FRAME_BYTES_MAX`], and the body of the
//! relay's certificate list.
//!
//! Decoders ignore keys they do not know, so a newer peer's additions leave an older one working,
//! and refuse values that break the protocol's rules.

use std::{net::SocketAddrV4, time::Duration};

use jiff::Timestamp;
use mimux_models::{
    connections::wake_relay::{CertificateSha256, WakeRelayCertificate, WakeRelayCertificates},
    phone_computer_list::{PhoneComputerKind, PhoneComputerName},
    phone_relay::{
        PhoneComputerState, PhoneNetwork, PhoneRelayCertificates, PhoneRelayClientFrame,
        PhoneRelayComputer, PhoneRelayServerFrame, PhoneRelayState, PhoneWakeOutcome,
    },
};
use serde::{Deserialize, Serialize};

/// The longest frame either side of a relay session sends.
pub const PHONE_RELAY_FRAME_BYTES_MAX: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PhoneRelayJsonError {
    #[error("the relay message is not the protocol's JSON: {0}")]
    Syntax(#[source] serde_json::Error),
    #[error("the relay message has an invalid `{0}`")]
    Invalid(&'static str),
}

/// Parses a frame a page sent.
pub fn phone_relay_client_frame_from_json(
    json: &[u8],
) -> Result<PhoneRelayClientFrame, PhoneRelayJsonError> {
    Ok(
        match serde_json::from_slice(json).map_err(PhoneRelayJsonError::Syntax)? {
            RawClientFrame::Hello { protocol } => PhoneRelayClientFrame::Hello { protocol },
            RawClientFrame::Read => PhoneRelayClientFrame::Read,
            RawClientFrame::Wake { computer } => PhoneRelayClientFrame::Wake {
                computer: PhoneComputerName::new(&computer)
                    .ok_or(PhoneRelayJsonError::Invalid("computer"))?,
            },
        },
    )
}

pub fn phone_relay_client_frame_to_json(
    frame: &PhoneRelayClientFrame,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&match frame {
        PhoneRelayClientFrame::Hello { protocol } => RawClientFrame::Hello {
            protocol: *protocol,
        },
        PhoneRelayClientFrame::Read => RawClientFrame::Read,
        PhoneRelayClientFrame::Wake { computer } => RawClientFrame::Wake {
            computer: computer.as_str().to_owned(),
        },
    })
}

/// Parses a frame the relay sent.
pub fn phone_relay_server_frame_from_json(
    json: &[u8],
) -> Result<PhoneRelayServerFrame, PhoneRelayJsonError> {
    Ok(
        match serde_json::from_slice(json).map_err(PhoneRelayJsonError::Syntax)? {
            RawServerFrame::Certificates(certificates) => {
                PhoneRelayServerFrame::Certificates(certificates.parse()?)
            }
            RawServerFrame::State { network, computers } => PhoneRelayServerFrame::State(
                PhoneRelayState::try_new(
                    network.into(),
                    computers
                        .into_iter()
                        .map(RawComputer::parse)
                        .collect::<Result<_, _>>()?,
                )
                .map_err(|_| PhoneRelayJsonError::Invalid("computers.name"))?,
            ),
            RawServerFrame::Unsupported { protocol } => {
                PhoneRelayServerFrame::Unsupported { protocol }
            }
            RawServerFrame::WakeOutcome {
                outcome,
                retry_after_seconds,
            } => PhoneRelayServerFrame::WakeOutcome(match (outcome, retry_after_seconds) {
                (RawOutcome::Sending, None) => PhoneWakeOutcome::Sending,
                (RawOutcome::Refused, None) => PhoneWakeOutcome::Refused,
                (RawOutcome::NotAsleep, None) => PhoneWakeOutcome::NotAsleep,
                (RawOutcome::NoSuchComputer, None) => PhoneWakeOutcome::NoSuchComputer,
                (RawOutcome::TooMany, Some(seconds)) if seconds > 0 => PhoneWakeOutcome::TooMany {
                    retry_after: Duration::from_secs(u64::from(seconds)),
                },
                _ => return Err(PhoneRelayJsonError::Invalid("retry_after_seconds")),
            }),
        },
    )
}

pub fn phone_relay_server_frame_to_json(
    frame: &PhoneRelayServerFrame,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&match frame {
        PhoneRelayServerFrame::Certificates(certificates) => {
            RawServerFrame::Certificates(certificates.into())
        }
        PhoneRelayServerFrame::State(state) => RawServerFrame::State {
            network: state.network().into(),
            computers: state.computers().iter().map(RawComputer::from).collect(),
        },
        PhoneRelayServerFrame::Unsupported { protocol } => RawServerFrame::Unsupported {
            protocol: *protocol,
        },
        PhoneRelayServerFrame::WakeOutcome(outcome) => {
            let (outcome, retry_after_seconds) = match outcome {
                PhoneWakeOutcome::Sending => (RawOutcome::Sending, None),
                PhoneWakeOutcome::Refused => (RawOutcome::Refused, None),
                PhoneWakeOutcome::NotAsleep => (RawOutcome::NotAsleep, None),
                PhoneWakeOutcome::NoSuchComputer => (RawOutcome::NoSuchComputer, None),
                PhoneWakeOutcome::TooMany { retry_after } => (
                    RawOutcome::TooMany,
                    Some(whole_seconds_at_least_one(*retry_after)),
                ),
            };
            RawServerFrame::WakeOutcome {
                outcome,
                retry_after_seconds,
            }
        }
    })
}

/// Parses the body of the relay's certificate list.
pub fn phone_relay_certificates_from_json(
    json: &[u8],
) -> Result<PhoneRelayCertificates, PhoneRelayJsonError> {
    serde_json::from_slice::<RawCertificates>(json)
        .map_err(PhoneRelayJsonError::Syntax)?
        .parse()
}

pub fn phone_relay_certificates_to_json(
    certificates: &PhoneRelayCertificates,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&RawCertificates::from(certificates))
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawClientFrame {
    Hello { protocol: u32 },
    Read,
    Wake { computer: String },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawServerFrame {
    Certificates(RawCertificates),
    State {
        network: RawNetwork,
        computers: Vec<RawComputer>,
    },
    Unsupported {
        protocol: u32,
    },
    WakeOutcome {
        outcome: RawOutcome,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_seconds: Option<u32>,
    },
}

#[derive(Deserialize, Serialize)]
struct RawCertificates {
    address: String,
    certificates: Vec<RawCertificate>,
}

#[derive(Deserialize, Serialize)]
struct RawCertificate {
    sha256: String,
    not_before: i64,
    not_after: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RawNetwork {
    Home,
    Elsewhere,
    Unknown,
}

#[derive(Deserialize, Serialize)]
struct RawComputer {
    name: String,
    kind: RawKind,
    state: RawState,
    // A client without this field still understands the computer as unknown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    checking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waited_ms: Option<u64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RawKind {
    Desktop,
    Laptop,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RawState {
    Awake,
    Unknown,
    Asleep,
    Waking,
    Woke,
    WakeFailed,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RawOutcome {
    Sending,
    Refused,
    NotAsleep,
    NoSuchComputer,
    TooMany,
}

impl RawCertificates {
    fn parse(self) -> Result<PhoneRelayCertificates, PhoneRelayJsonError> {
        let listen = self
            .address
            .parse::<SocketAddrV4>()
            .map_err(|_| PhoneRelayJsonError::Invalid("address"))?;
        let certificates = self
            .certificates
            .into_iter()
            .map(RawCertificate::parse)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PhoneRelayCertificates {
            listen,
            certificates: WakeRelayCertificates::try_new(certificates)
                .map_err(|_| PhoneRelayJsonError::Invalid("certificates"))?,
        })
    }
}

impl From<&PhoneRelayCertificates> for RawCertificates {
    fn from(certificates: &PhoneRelayCertificates) -> Self {
        Self {
            address: certificates.listen.to_string(),
            certificates: certificates
                .certificates
                .including_expired()
                .iter()
                .map(|certificate| RawCertificate {
                    sha256: certificate.sha256().to_string(),
                    not_before: certificate.not_before().as_second(),
                    not_after: certificate.not_after().as_second(),
                })
                .collect(),
        }
    }
}

impl RawCertificate {
    fn parse(self) -> Result<WakeRelayCertificate, PhoneRelayJsonError> {
        let sha256 = self
            .sha256
            .parse::<CertificateSha256>()
            .map_err(|_| PhoneRelayJsonError::Invalid("certificates.sha256"))?;
        let not_before = Timestamp::from_second(self.not_before)
            .map_err(|_| PhoneRelayJsonError::Invalid("certificates.not_before"))?;
        let not_after = Timestamp::from_second(self.not_after)
            .map_err(|_| PhoneRelayJsonError::Invalid("certificates.not_after"))?;
        WakeRelayCertificate::try_new(sha256, not_before, not_after)
            .map_err(|_| PhoneRelayJsonError::Invalid("certificates.not_after"))
    }
}

impl From<RawNetwork> for PhoneNetwork {
    fn from(network: RawNetwork) -> Self {
        match network {
            RawNetwork::Home => Self::Home,
            RawNetwork::Elsewhere => Self::Elsewhere,
            RawNetwork::Unknown => Self::Unknown,
        }
    }
}

impl From<PhoneNetwork> for RawNetwork {
    fn from(network: PhoneNetwork) -> Self {
        match network {
            PhoneNetwork::Home => Self::Home,
            PhoneNetwork::Elsewhere => Self::Elsewhere,
            PhoneNetwork::Unknown => Self::Unknown,
        }
    }
}

impl RawComputer {
    fn parse(self) -> Result<PhoneRelayComputer, PhoneRelayJsonError> {
        let milliseconds = Duration::from_millis;
        if self.checking && !matches!(self.state, RawState::Unknown) {
            return Err(PhoneRelayJsonError::Invalid("computers.state"));
        }
        let state = match (self.state, self.elapsed_ms, self.after_ms, self.waited_ms) {
            (RawState::Unknown, None, None, None) if self.checking => PhoneComputerState::Checking,
            (RawState::Awake, None, None, None) => PhoneComputerState::Awake,
            (RawState::Unknown, None, None, None) => PhoneComputerState::Unknown,
            (RawState::Asleep, None, None, None) => PhoneComputerState::Asleep,
            (RawState::Waking, Some(elapsed), None, None) => PhoneComputerState::Waking {
                elapsed: milliseconds(elapsed),
            },
            (RawState::Woke, None, Some(after), None) => PhoneComputerState::Woke {
                after: milliseconds(after),
            },
            (RawState::WakeFailed, None, None, Some(waited)) => PhoneComputerState::WakeFailed {
                waited: milliseconds(waited),
            },
            _ => return Err(PhoneRelayJsonError::Invalid("computers.state")),
        };
        Ok(PhoneRelayComputer {
            name: PhoneComputerName::new(&self.name)
                .ok_or(PhoneRelayJsonError::Invalid("computers.name"))?,
            kind: match self.kind {
                RawKind::Desktop => PhoneComputerKind::Desktop,
                RawKind::Laptop => PhoneComputerKind::Laptop,
            },
            state,
        })
    }
}

impl From<&PhoneRelayComputer> for RawComputer {
    fn from(computer: &PhoneRelayComputer) -> Self {
        let milliseconds = |duration: Duration| Some(whole_milliseconds(duration));
        let (state, elapsed_ms, after_ms, waited_ms) = match computer.state {
            PhoneComputerState::Awake => (RawState::Awake, None, None, None),
            PhoneComputerState::Checking | PhoneComputerState::Unknown => {
                (RawState::Unknown, None, None, None)
            }
            PhoneComputerState::Asleep => (RawState::Asleep, None, None, None),
            PhoneComputerState::Waking { elapsed } => {
                (RawState::Waking, milliseconds(elapsed), None, None)
            }
            PhoneComputerState::Woke { after } => (RawState::Woke, None, milliseconds(after), None),
            PhoneComputerState::WakeFailed { waited } => {
                (RawState::WakeFailed, None, None, milliseconds(waited))
            }
        };
        Self {
            name: computer.name.as_str().to_owned(),
            kind: match computer.kind {
                PhoneComputerKind::Desktop => RawKind::Desktop,
                PhoneComputerKind::Laptop => RawKind::Laptop,
            },
            state,
            checking: computer.state == PhoneComputerState::Checking,
            elapsed_ms,
            after_ms,
            waited_ms,
        }
    }
}

fn whole_milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn whole_seconds_at_least_one(duration: Duration) -> u32 {
    let seconds = duration
        .as_secs()
        .saturating_add(u64::from(duration.subsec_nanos() > 0));
    u32::try_from(seconds).unwrap_or(u32::MAX).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(second).unwrap()
    }

    fn certificates() -> PhoneRelayCertificates {
        PhoneRelayCertificates {
            listen: "100.64.0.9:7979".parse().unwrap(),
            certificates: WakeRelayCertificates::try_new(vec![
                WakeRelayCertificate::try_new(
                    CertificateSha256::new([0xab; 32]),
                    at(1_800_000_000),
                    at(1_801_000_000),
                )
                .unwrap(),
            ])
            .unwrap(),
        }
    }

    fn computer(name: &str, state: PhoneComputerState) -> PhoneRelayComputer {
        PhoneRelayComputer {
            name: PhoneComputerName::new(name).unwrap(),
            kind: PhoneComputerKind::Laptop,
            state,
        }
    }

    fn server_frame(json: &str) -> Result<PhoneRelayServerFrame, PhoneRelayJsonError> {
        phone_relay_server_frame_from_json(json.as_bytes())
    }

    fn invalid_field(json: &str) -> Option<&'static str> {
        match server_frame(json) {
            Err(PhoneRelayJsonError::Invalid(field)) => Some(field),
            _ => None,
        }
    }

    #[test]
    fn a_page_s_frames_read_back_as_written() {
        for (frame, json) in [
            (
                PhoneRelayClientFrame::Hello { protocol: 1 },
                r#"{"type":"hello","protocol":1}"#,
            ),
            (PhoneRelayClientFrame::Read, r#"{"type":"read"}"#),
            (
                PhoneRelayClientFrame::Wake {
                    computer: PhoneComputerName::new("tower").unwrap(),
                },
                r#"{"type":"wake","computer":"tower"}"#,
            ),
        ] {
            let written = phone_relay_client_frame_to_json(&frame).unwrap();
            assert_eq!(std::str::from_utf8(&written).unwrap(), json);
            assert_eq!(phone_relay_client_frame_from_json(&written).unwrap(), frame);
        }
        assert!(matches!(
            phone_relay_client_frame_from_json(br#"{"type":"hello","protocol":7,"from":"newer"}"#),
            Ok(PhoneRelayClientFrame::Hello { protocol: 7 })
        ));
        for refused in [
            &br#"{"type":"wake","computer":"  "}"#[..],
            br#"{"type":"sleep"}"#,
            br#"{"protocol":1}"#,
        ] {
            assert!(phone_relay_client_frame_from_json(refused).is_err());
        }
    }

    #[test]
    fn the_relay_s_frames_read_back_as_written() {
        let state = PhoneRelayState::try_new(
            PhoneNetwork::Elsewhere,
            vec![
                computer(
                    "tower",
                    PhoneComputerState::Waking {
                        elapsed: Duration::from_millis(1_250),
                    },
                ),
                computer(
                    "gus",
                    PhoneComputerState::Woke {
                        after: Duration::from_secs(31),
                    },
                ),
                computer(
                    "rig",
                    PhoneComputerState::WakeFailed {
                        waited: Duration::from_secs(180),
                    },
                ),
                computer("nas", PhoneComputerState::Asleep),
                computer("pi", PhoneComputerState::Unknown),
                computer("study", PhoneComputerState::Checking),
                computer("desk", PhoneComputerState::Awake),
            ],
        )
        .unwrap();
        for frame in [
            PhoneRelayServerFrame::Certificates(certificates()),
            PhoneRelayServerFrame::State(state),
            PhoneRelayServerFrame::Unsupported { protocol: 1 },
            PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::Sending),
            PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::Refused),
            PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::NotAsleep),
            PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::NoSuchComputer),
            PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::TooMany {
                retry_after: Duration::from_secs(12),
            }),
        ] {
            let written = phone_relay_server_frame_to_json(&frame).unwrap();
            assert_eq!(
                phone_relay_server_frame_from_json(&written).unwrap(),
                frame,
                "{}",
                String::from_utf8_lossy(&written)
            );
        }
    }

    #[test]
    fn frames_spell_their_fields_as_the_protocol_names_them() {
        let state = PhoneRelayServerFrame::State(
            PhoneRelayState::try_new(
                PhoneNetwork::Home,
                vec![computer(
                    "tower",
                    PhoneComputerState::Waking {
                        elapsed: Duration::from_millis(1_250),
                    },
                )],
            )
            .unwrap(),
        );
        assert_eq!(
            String::from_utf8(phone_relay_server_frame_to_json(&state).unwrap()).unwrap(),
            r#"{"type":"state","network":"home","computers":[{"name":"tower","kind":"laptop","state":"waking","elapsed_ms":1250}]}"#
        );
        let too_many = PhoneRelayServerFrame::WakeOutcome(PhoneWakeOutcome::TooMany {
            retry_after: Duration::from_millis(1_500),
        });
        assert_eq!(
            String::from_utf8(phone_relay_server_frame_to_json(&too_many).unwrap()).unwrap(),
            r#"{"type":"wake_outcome","outcome":"too_many","retry_after_seconds":2}"#
        );
    }

    #[test]
    fn the_certificate_list_body_is_the_certificates_frame_without_its_type() {
        let body = phone_relay_certificates_to_json(&certificates()).unwrap();
        assert_eq!(
            String::from_utf8(body.clone()).unwrap(),
            format!(
                r#"{{"address":"100.64.0.9:7979","certificates":[{{"sha256":"{}","not_before":1800000000,"not_after":1801000000}}]}}"#,
                "ab".repeat(32)
            )
        );
        assert_eq!(
            phone_relay_certificates_from_json(&body).unwrap(),
            certificates()
        );
        let uppercase = String::from_utf8(body).unwrap().replace("ab", "AB");
        assert_eq!(
            phone_relay_certificates_from_json(uppercase.as_bytes()).unwrap(),
            certificates()
        );
    }

    #[test]
    fn frames_that_break_the_protocol_s_rules_are_refused() {
        let state = |computer: &str| {
            format!(r#"{{"type":"state","network":"home","computers":[{computer}]}}"#)
        };
        let certificate = |sha256: &str, not_before: i64, not_after: i64| {
            format!(
                r#"{{"type":"certificates","address":"100.64.0.9:7979","certificates":[{{"sha256":"{sha256}","not_before":{not_before},"not_after":{not_after}}}]}}"#
            )
        };
        let hash = "ab".repeat(32);
        for (json, field) in [
            (
                state(r#"{"name":"tower","kind":"desktop","state":"awake","checking":true}"#),
                "computers.state",
            ),
            (
                state(r#"{"name":"tower","kind":"desktop","state":"waking"}"#),
                "computers.state",
            ),
            (
                state(r#"{"name":"tower","kind":"desktop","state":"awake","elapsed_ms":5}"#),
                "computers.state",
            ),
            (
                state(r#"{"name":"tower","kind":"desktop","state":"woke","elapsed_ms":5}"#),
                "computers.state",
            ),
            (
                state(r#"{"name":" ","kind":"desktop","state":"awake"}"#),
                "computers.name",
            ),
            (
                state(
                    r#"{"name":"tower","kind":"desktop","state":"awake"},{"name":"tower","kind":"laptop","state":"asleep"}"#,
                ),
                "computers.name",
            ),
            (
                certificate(&hash[..62], 1_800_000_000, 1_801_000_000),
                "certificates.sha256",
            ),
            (
                certificate(&format!("{}zz", &hash[..62]), 1_800_000_000, 1_801_000_000),
                "certificates.sha256",
            ),
            (
                certificate(&hash, 1_801_000_000, 1_800_000_000),
                "certificates.not_after",
            ),
            (
                certificate(&hash, 1_800_000_000, 1_800_000_000 + 15 * 24 * 60 * 60),
                "certificates.not_after",
            ),
            (
                certificate(&hash, 1_800_000_000, 1_801_000_000)
                    .replace("100.64.0.9:7979", "home-phone:7979"),
                "address",
            ),
            (
                r#"{"type":"wake_outcome","outcome":"too_many"}"#.to_owned(),
                "retry_after_seconds",
            ),
            (
                r#"{"type":"wake_outcome","outcome":"too_many","retry_after_seconds":0}"#
                    .to_owned(),
                "retry_after_seconds",
            ),
            (
                r#"{"type":"wake_outcome","outcome":"sending","retry_after_seconds":3}"#.to_owned(),
                "retry_after_seconds",
            ),
        ] {
            assert_eq!(invalid_field(&json), Some(field), "{json}");
        }
        for json in [
            r#"{"type":"state","network":"moon","computers":[]}"#,
            r#"{"type":"greeting"}"#,
            "not json",
        ] {
            assert!(
                matches!(server_frame(json), Err(PhoneRelayJsonError::Syntax(_))),
                "{json}"
            );
        }
    }

    #[test]
    fn a_relay_lists_its_certificates_with_keys_a_newer_relay_adds() {
        let body = format!(
            r#"{{"address":"100.64.0.9:7979","certificates":[{{"sha256":"{}","not_before":1800000000,"not_after":1801000000,"slot":4}}],"minted_ahead":52}}"#,
            "ab".repeat(32)
        );
        assert_eq!(
            phone_relay_certificates_from_json(body.as_bytes()).unwrap(),
            certificates()
        );
    }
}
