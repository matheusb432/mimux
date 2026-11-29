use mimux_models::{
    MachineName,
    connections::{
        ConnectionAuthentication, ConnectionAuthenticationAccess, ConnectionLabel,
        ConnectionOrigin, HttpsConnectionOrigin, LanAccessIssue, LanStatus, PairedDeviceId,
        PairingCredential, PairingGrant, PairingState, TailscaleAccess, TailscaleUnavailable,
        TailscaleUnavailableReason, WorkspaceGateway, build_identity::BuildIdentity,
        wake_relay::WakeRelayAddress,
    },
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

impl From<ConnectionAuthentication> for pb::GetConnectionAuthenticationResponse {
    fn from(authentication: ConnectionAuthentication) -> Self {
        let (authenticated, device_id, machine_name, workspace_peers, sleep_holds, wake_relay) =
            match authentication.access {
                ConnectionAuthenticationAccess::Unauthenticated => {
                    (false, None, None, Vec::new(), None, None)
                }
                ConnectionAuthenticationAccess::Authenticated {
                    device,
                    machine,
                    workspace_peers,
                    sleep_holds,
                    wake_relay,
                } => (
                    true,
                    device.map(|device| device.as_str().to_owned()),
                    machine.map(|machine| machine.to_string()),
                    workspace_peers
                        .into_iter()
                        .map(|peer| pb::WorkspaceGateway {
                            machine_name: peer.machine.to_string(),
                            origin: peer.origin.map(|origin| origin.as_str().to_owned()),
                            wake: pb::RemoteHostWake::from(peer.wake).into(),
                        })
                        .collect(),
                    crate::sleep_hold::encode_sleep_holds(sleep_holds),
                    wake_relay.map(|relay| relay.as_str().to_owned()),
                ),
            };
        Self {
            authenticated,
            device_id,
            wire_contract: authentication.wire_contract.unwrap_or_default(),
            upload_size_bytes_max: authentication.upload_size_bytes_max,
            machine_name,
            workspace_peers,
            server_build: authentication.server_build.map(|build| pb::BuildIdentity {
                commit: build.commit().as_str().to_owned(),
                committed_at_unix_seconds: build.committed_at().as_second(),
            }),
            sleep_holds,
            wake_relay,
        }
    }
}

/// A server names no device, machine, workspace peer, or wake relay to a caller it has not
/// authenticated.
impl TryFrom<pb::GetConnectionAuthenticationResponse> for ConnectionAuthentication {
    type Error = DecodeModelError;

    fn try_from(response: pb::GetConnectionAuthenticationResponse) -> Result<Self, Self::Error> {
        let access = if response.authenticated {
            ConnectionAuthenticationAccess::Authenticated {
                device: response
                    .device_id
                    .map(PairedDeviceId::parse)
                    .transpose()
                    .map_err(|_| DecodeModelError::InvalidField("authentication.device_id"))?,
                machine: response
                    .machine_name
                    .map(MachineName::try_new)
                    .transpose()
                    .map_err(|_| DecodeModelError::InvalidField("authentication.machine_name"))?,
                workspace_peers: response
                    .workspace_peers
                    .into_iter()
                    .map(decode_workspace_gateway)
                    .collect::<Result<_, _>>()?,
                sleep_holds: crate::sleep_hold::decode_sleep_holds(response.sleep_holds)
                    .map_err(|_| DecodeModelError::InvalidField("authentication.sleep_holds"))?,
                wake_relay: response
                    .wake_relay
                    .as_deref()
                    .map(WakeRelayAddress::parse)
                    .transpose()
                    .map_err(|_| DecodeModelError::InvalidField("authentication.wake_relay"))?,
            }
        } else if response.device_id.is_some() {
            return Err(DecodeModelError::InvalidField("authentication.device_id"));
        } else if response.machine_name.is_some() {
            return Err(DecodeModelError::InvalidField(
                "authentication.machine_name",
            ));
        } else if !response.workspace_peers.is_empty() {
            return Err(DecodeModelError::InvalidField(
                "authentication.workspace_peers",
            ));
        } else if response.sleep_holds.is_some() {
            return Err(DecodeModelError::InvalidField("authentication.sleep_holds"));
        } else if response.wake_relay.is_some() {
            return Err(DecodeModelError::InvalidField("authentication.wake_relay"));
        } else {
            ConnectionAuthenticationAccess::Unauthenticated
        };
        Ok(Self {
            access,
            wire_contract: Some(response.wire_contract).filter(|contract| !contract.is_empty()),
            upload_size_bytes_max: response.upload_size_bytes_max,
            server_build: response
                .server_build
                .map(|build| BuildIdentity::parse(&build.commit, build.committed_at_unix_seconds))
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("authentication.server_build"))?,
        })
    }
}

fn decode_workspace_gateway(
    gateway: pb::WorkspaceGateway,
) -> Result<WorkspaceGateway, DecodeModelError> {
    Ok(WorkspaceGateway {
        wake: gateway.wake().into(),
        machine: MachineName::try_new(gateway.machine_name)
            .map_err(|_| DecodeModelError::InvalidField("workspace_peers.machine_name"))?,
        origin: gateway
            .origin
            .map(|origin| HttpsConnectionOrigin::try_new(&origin))
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("workspace_peers.origin"))?,
    })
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
                label: ConnectionLabel::parse(completion.label)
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
                let origin = HttpsConnectionOrigin::try_new(&raw)
                    .map_err(|_| DecodeModelError::InvalidField("tailscale.https_origin"))?;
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
    fn authentication_names_the_machine_only_to_an_authenticated_caller() {
        let authenticated = ConnectionAuthentication {
            access: ConnectionAuthenticationAccess::Authenticated {
                device: Some(PairedDeviceId::parse("0123456789abcdef".repeat(2)).unwrap()),
                machine: Some(MachineName::try_new("tower".to_owned()).unwrap()),
                workspace_peers: vec![
                    WorkspaceGateway {
                        machine: MachineName::try_new("gus".to_owned()).unwrap(),
                        origin: Some(
                            HttpsConnectionOrigin::try_new("https://gus.example.ts.net").unwrap(),
                        ),
                        wake: mimux_models::RemoteHostWake::Ready,
                    },
                    WorkspaceGateway {
                        machine: MachineName::try_new("rig".to_owned()).unwrap(),
                        origin: None,
                        wake: mimux_models::RemoteHostWake::Refused(
                            mimux_models::RemoteHostWakeRefusal::OtherNetwork,
                        ),
                    },
                ],
                sleep_holds: mimux_models::sleep_hold::SleepHolds::default(),
                wake_relay: Some(WakeRelayAddress::parse("http://home-phone:7979/").unwrap()),
            },
            wire_contract: Some("contract".to_owned()),
            upload_size_bytes_max: Some(1024),
            server_build: Some(BuildIdentity::parse("582a071f", 1_795_000_000).unwrap()),
        };
        let response = pb::GetConnectionAuthenticationResponse::from(authenticated.clone());
        assert_eq!(response.machine_name.as_deref(), Some("tower"));
        assert_eq!(
            ConnectionAuthentication::try_from(response.clone()).unwrap(),
            authenticated
        );

        let older = pb::GetConnectionAuthenticationResponse {
            authenticated: true,
            ..pb::GetConnectionAuthenticationResponse::default()
        };
        assert_eq!(
            ConnectionAuthentication::try_from(older).unwrap(),
            ConnectionAuthentication {
                access: ConnectionAuthenticationAccess::Authenticated {
                    device: None,
                    machine: None,
                    workspace_peers: Vec::new(),
                    sleep_holds: mimux_models::sleep_hold::SleepHolds::default(),
                    wake_relay: None,
                },
                wire_contract: None,
                upload_size_bytes_max: None,
                server_build: None,
            }
        );

        let misnamed = pb::GetConnectionAuthenticationResponse {
            machine_name: Some("host:22".to_owned()),
            ..response.clone()
        };
        assert_eq!(
            ConnectionAuthentication::try_from(misnamed),
            Err(DecodeModelError::InvalidField(
                "authentication.machine_name"
            ))
        );
        let peer_without_https = pb::GetConnectionAuthenticationResponse {
            workspace_peers: vec![pb::WorkspaceGateway {
                machine_name: "gus".to_owned(),
                origin: Some("http://gus.example.ts.net".to_owned()),
                ..pb::WorkspaceGateway::default()
            }],
            ..response.clone()
        };
        assert_eq!(
            ConnectionAuthentication::try_from(peer_without_https),
            Err(DecodeModelError::InvalidField("workspace_peers.origin"))
        );
        let build_without_commit = pb::GetConnectionAuthenticationResponse {
            server_build: Some(pb::BuildIdentity {
                commit: String::new(),
                committed_at_unix_seconds: 1_795_000_000,
            }),
            ..response.clone()
        };
        assert_eq!(
            ConnectionAuthentication::try_from(build_without_commit),
            Err(DecodeModelError::InvalidField(
                "authentication.server_build"
            ))
        );
        let unauthenticated_with_machine = pb::GetConnectionAuthenticationResponse {
            authenticated: false,
            device_id: None,
            workspace_peers: Vec::new(),
            ..response
        };
        assert_eq!(
            ConnectionAuthentication::try_from(unauthenticated_with_machine),
            Err(DecodeModelError::InvalidField(
                "authentication.machine_name"
            ))
        );
    }

    #[test]
    fn authentication_names_a_wake_relay_a_link_can_open_only_to_an_authenticated_caller() {
        let authenticated = pb::GetConnectionAuthenticationResponse {
            authenticated: true,
            wake_relay: Some("http://home-phone:7979/".to_owned()),
            ..pb::GetConnectionAuthenticationResponse::default()
        };
        assert!(matches!(
            ConnectionAuthentication::try_from(authenticated.clone()).unwrap().access,
            ConnectionAuthenticationAccess::Authenticated {
                wake_relay: Some(relay),
                ..
            } if relay.as_str() == "http://home-phone:7979/"
        ));
        for response in [
            pb::GetConnectionAuthenticationResponse {
                wake_relay: Some("http://user:secret@home-phone:7979/".to_owned()),
                ..authenticated.clone()
            },
            pb::GetConnectionAuthenticationResponse {
                authenticated: false,
                ..authenticated
            },
        ] {
            assert_eq!(
                ConnectionAuthentication::try_from(response),
                Err(DecodeModelError::InvalidField("authentication.wake_relay"))
            );
        }
    }

    #[test]
    fn authentication_tells_the_serving_machines_sleep_holds_only_to_an_authenticated_caller() {
        let holds = mimux_models::sleep_hold::SleepHolds {
            agents_working: None,
            terminal_in_use_until: Some(jiff::Timestamp::from_second(1_795_000_020).unwrap()),
        };
        let authenticated = ConnectionAuthentication {
            access: ConnectionAuthenticationAccess::Authenticated {
                device: None,
                machine: None,
                workspace_peers: Vec::new(),
                sleep_holds: holds,
                wake_relay: None,
            },
            wire_contract: None,
            upload_size_bytes_max: None,
            server_build: None,
        };
        let response = pb::GetConnectionAuthenticationResponse::from(authenticated.clone());
        assert_eq!(
            ConnectionAuthentication::try_from(response.clone()).unwrap(),
            authenticated
        );
        let unauthenticated_with_holds = pb::GetConnectionAuthenticationResponse {
            authenticated: false,
            ..response
        };
        assert_eq!(
            ConnectionAuthentication::try_from(unauthenticated_with_holds),
            Err(DecodeModelError::InvalidField("authentication.sleep_holds"))
        );
    }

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
