use mimux_models::connections::{
    ConnectionLabel, ConnectionOrigin, LanAccessIssue, LanStatus, PairedDeviceId,
    PairingCredential, PairingGrant, PairingState, TailscaleAccess, TailscaleUnavailable,
    TailscaleUnavailableReason,
};

use super::DecodeModelError;
use crate::pb;

impl From<LanStatus> for pb::LanAccess {
    fn from(status: LanStatus) -> Self {
        Self {
            enabled: status.enabled,
            configured_enabled: status.configured_enabled,
            port: u32::from(status.port),
            ip_origins: status
                .ip_origins
                .iter()
                .map(|origin| origin.as_str().to_owned())
                .collect(),
            issue: status.issue.map(|issue| {
                i32::from(match issue {
                    LanAccessIssue::PortUnavailable => pb::LanAccessIssue::PortUnavailable,
                    LanAccessIssue::RestartSettingUnsaved => {
                        pb::LanAccessIssue::RestartSettingUnsaved
                    }
                })
            }),
        }
    }
}

impl TryFrom<pb::LanAccess> for LanStatus {
    type Error = DecodeModelError;

    fn try_from(access: pb::LanAccess) -> Result<Self, Self::Error> {
        let issue = access
            .issue
            .map(|issue| {
                match pb::LanAccessIssue::try_from(issue)
                    .map_err(|_| DecodeModelError::UnknownEnum("lan.issue"))?
                {
                    pb::LanAccessIssue::PortUnavailable => Ok(LanAccessIssue::PortUnavailable),
                    pb::LanAccessIssue::RestartSettingUnsaved => {
                        Ok(LanAccessIssue::RestartSettingUnsaved)
                    }
                    pb::LanAccessIssue::Unspecified => {
                        Err(DecodeModelError::InvalidField("lan.issue"))
                    }
                }
            })
            .transpose()?;
        Ok(Self {
            enabled: access.enabled,
            configured_enabled: access.configured_enabled,
            port: u16::try_from(access.port)
                .map_err(|_| DecodeModelError::InvalidField("lan.port"))?,
            ip_origins: access
                .ip_origins
                .iter()
                .map(|origin| ConnectionOrigin::parse(origin))
                .collect::<Result<_, _>>()
                .map_err(|_| DecodeModelError::InvalidField("lan.ip_origins"))?,
            issue,
        })
    }
}

impl From<PairingGrant> for pb::IssuePairingCredentialResponse {
    fn from(grant: PairingGrant) -> Self {
        Self {
            expires_at_unix_seconds: grant.expires_at_unix_seconds,
            origin: grant.origin.as_str().to_owned(),
            credential: grant.credential.expose().to_owned(),
        }
    }
}

impl TryFrom<pb::IssuePairingCredentialResponse> for PairingGrant {
    type Error = DecodeModelError;

    fn try_from(response: pb::IssuePairingCredentialResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            origin: ConnectionOrigin::parse(&response.origin)
                .map_err(|_| DecodeModelError::InvalidField("pairing_grant.origin"))?,
            credential: PairingCredential::parse(response.credential)
                .map_err(|_| DecodeModelError::InvalidField("pairing_grant.credential"))?,
            expires_at_unix_seconds: response.expires_at_unix_seconds,
        })
    }
}

impl From<PairingState> for pb::PairingStatus {
    fn from(state: PairingState) -> Self {
        use pb::pairing_status::State;
        Self {
            state: Some(match state {
                PairingState::Pending {
                    expires_at_unix_seconds,
                } => State::ExpiresAtUnixSeconds(expires_at_unix_seconds),
                PairingState::Paired { device_id, label } => State::Paired(pb::PairingCompletion {
                    device_id: device_id.as_str().to_owned(),
                    label: label.as_str().to_owned(),
                }),
                PairingState::Expired => State::Expired(true),
                PairingState::Unavailable => State::Unavailable(true),
            }),
        }
    }
}

impl TryFrom<pb::PairingStatus> for PairingState {
    type Error = DecodeModelError;

    fn try_from(status: pb::PairingStatus) -> Result<Self, Self::Error> {
        use pb::pairing_status::State;
        match status
            .state
            .ok_or(DecodeModelError::MissingField("pairing.state"))?
        {
            State::ExpiresAtUnixSeconds(expires_at_unix_seconds) => Ok(Self::Pending {
                expires_at_unix_seconds,
            }),
            State::Paired(completion) => Ok(Self::Paired {
                device_id: PairedDeviceId::parse(completion.device_id)
                    .map_err(|_| DecodeModelError::InvalidField("pairing.paired.device_id"))?,
                label: ConnectionLabel::parse(&completion.label)
                    .map_err(|_| DecodeModelError::InvalidField("pairing.paired.label"))?,
            }),
            State::Expired(true) => Ok(Self::Expired),
            State::Unavailable(true) => Ok(Self::Unavailable),
            State::Expired(false) => Err(DecodeModelError::InvalidField("pairing.expired")),
            State::Unavailable(false) => Err(DecodeModelError::InvalidField("pairing.unavailable")),
        }
    }
}

impl From<TailscaleUnavailableReason> for pb::TailscaleUnavailableReason {
    fn from(reason: TailscaleUnavailableReason) -> Self {
        match reason {
            TailscaleUnavailableReason::NotInstalled => Self::NotInstalled,
            TailscaleUnavailableReason::NotConnected => Self::NotConnected,
            TailscaleUnavailableReason::NodeMissing => Self::NodeMissing,
            TailscaleUnavailableReason::DnsUnavailable => Self::DnsUnavailable,
            TailscaleUnavailableReason::HttpsUnavailable => Self::HttpsUnavailable,
            TailscaleUnavailableReason::VersionUnsupported => Self::VersionUnsupported,
            TailscaleUnavailableReason::CommandFailed => Self::CommandFailed,
            TailscaleUnavailableReason::CommandTimedOut => Self::CommandTimedOut,
            TailscaleUnavailableReason::CliIncompatible => Self::CliIncompatible,
        }
    }
}

impl TryFrom<pb::TailscaleUnavailableReason> for TailscaleUnavailableReason {
    type Error = DecodeModelError;

    fn try_from(reason: pb::TailscaleUnavailableReason) -> Result<Self, Self::Error> {
        Ok(match reason {
            pb::TailscaleUnavailableReason::NotInstalled => Self::NotInstalled,
            pb::TailscaleUnavailableReason::NotConnected => Self::NotConnected,
            pb::TailscaleUnavailableReason::NodeMissing => Self::NodeMissing,
            pb::TailscaleUnavailableReason::DnsUnavailable => Self::DnsUnavailable,
            pb::TailscaleUnavailableReason::HttpsUnavailable => Self::HttpsUnavailable,
            pb::TailscaleUnavailableReason::VersionUnsupported => Self::VersionUnsupported,
            pb::TailscaleUnavailableReason::CommandFailed => Self::CommandFailed,
            pb::TailscaleUnavailableReason::CommandTimedOut => Self::CommandTimedOut,
            pb::TailscaleUnavailableReason::CliIncompatible => Self::CliIncompatible,
            pb::TailscaleUnavailableReason::Unspecified => {
                return Err(DecodeModelError::InvalidField(
                    "tailscale.unavailable.reason",
                ));
            }
        })
    }
}

impl From<TailscaleAccess> for pb::TailscaleAccess {
    fn from(access: TailscaleAccess) -> Self {
        use pb::tailscale_access::State;
        Self {
            state: Some(match access {
                TailscaleAccess::Enabled(origin) => State::HttpsOrigin(origin.as_str().to_owned()),
                TailscaleAccess::Available => State::Available(true),
                TailscaleAccess::Conflict(message) => State::Conflict(message),
                TailscaleAccess::Unavailable(error) => {
                    State::Unavailable(pb::TailscaleUnavailable {
                        reason: i32::from(pb::TailscaleUnavailableReason::from(error.reason)),
                        message: error.message,
                    })
                }
            }),
        }
    }
}

impl TryFrom<pb::TailscaleAccess> for TailscaleAccess {
    type Error = DecodeModelError;

    fn try_from(access: pb::TailscaleAccess) -> Result<Self, Self::Error> {
        use pb::tailscale_access::State;
        match access
            .state
            .ok_or(DecodeModelError::MissingField("tailscale.state"))?
        {
            State::HttpsOrigin(raw) => {
                let origin = ConnectionOrigin::parse(&raw)
                    .map_err(|_| DecodeModelError::InvalidField("tailscale.https_origin"))?;
                if !origin.is_secure() {
                    return Err(DecodeModelError::InvalidField("tailscale.https_origin"));
                }
                Ok(Self::Enabled(origin))
            }
            State::Available(true) => Ok(Self::Available),
            State::Available(false) => Err(DecodeModelError::InvalidField("tailscale.available")),
            State::Conflict(message) => Ok(Self::Conflict(message)),
            State::Unavailable(error) => {
                let reason = pb::TailscaleUnavailableReason::try_from(error.reason)
                    .map_err(|_| DecodeModelError::UnknownEnum("tailscale.unavailable.reason"))?
                    .try_into()?;
                Ok(Self::Unavailable(TailscaleUnavailable {
                    reason,
                    message: error.message,
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lan_status_rejects_invalid_ports_origins_and_issues() {
        let valid = pb::LanAccess {
            enabled: true,
            port: 7682,
            ip_origins: vec!["http://192.168.1.20:7682".to_owned()],
            issue: Some(i32::from(pb::LanAccessIssue::PortUnavailable)),
            ..pb::LanAccess::default()
        };
        assert_eq!(
            LanStatus::try_from(valid.clone()).unwrap().issue,
            Some(LanAccessIssue::PortUnavailable)
        );
        for invalid in [
            pb::LanAccess {
                port: 70_000,
                ..valid.clone()
            },
            pb::LanAccess {
                ip_origins: vec!["192.168.1.20".to_owned()],
                ..valid.clone()
            },
            pb::LanAccess {
                issue: Some(0),
                ..valid.clone()
            },
            pb::LanAccess {
                issue: Some(999),
                ..valid
            },
        ] {
            assert!(LanStatus::try_from(invalid).is_err());
        }
    }

    #[test]
    fn pairing_status_rejects_missing_false_and_invalid_completion_states() {
        use pb::pairing_status::State;
        for state in [
            None,
            Some(State::Expired(false)),
            Some(State::Unavailable(false)),
            Some(State::Paired(pb::PairingCompletion {
                device_id: "not an id".to_owned(),
                label: "Phone".to_owned(),
            })),
            Some(State::Paired(pb::PairingCompletion {
                device_id: "a".repeat(32),
                label: String::new(),
            })),
        ] {
            assert!(PairingState::try_from(pb::PairingStatus { state }).is_err());
        }
    }

    #[test]
    fn rejects_missing_and_invalid_status_instead_of_guessing_from_messages() {
        use pb::tailscale_access::State;
        for state in [
            None,
            Some(State::Available(false)),
            Some(State::HttpsOrigin("http://host.test".to_owned())),
            Some(State::HttpsOrigin("not an origin".to_owned())),
            Some(State::Unavailable(pb::TailscaleUnavailable {
                reason: 0,
                message: "Tailscale not installed".to_owned(),
            })),
            Some(State::Unavailable(pb::TailscaleUnavailable {
                reason: 999,
                message: "Tailscale not installed".to_owned(),
            })),
        ] {
            assert!(TailscaleAccess::try_from(pb::TailscaleAccess { state }).is_err());
        }
    }
}
