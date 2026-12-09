use std::time::{SystemTime, UNIX_EPOCH};

use mimux_application::{
    connections::{
        ConnectionError, DevicePasscodeState,
        exchange_pairing::{self, ExchangePairing},
        get_device_passcode,
        issue_pairing::{self, IssuePairing},
        list_client_events::{self, ListClientEvents},
        list_devices,
        record_client_events::{self, RecordClientEvents},
    },
    files::get_upload_file_constraints::{self, GetUploadFileConstraints},
};
use mimux_infra::connections::{
    UNLOCK_TOKEN_LIFETIME, credential_hash, device_passcode_matches, device_passcode_secrets,
    generate_credential, generate_pairing_credential, issue_unlock_token, pairing_credential_hash,
    tailscale::{SetTailscaleAccessError, TailscaleCliError},
};
use mimux_models::connections::{
    ConnectionAuthentication, ConnectionAuthenticationAccess, ConnectionLabel, ConnectionOrigin,
    DeviceLockState, PairedDeviceId, PairingCredential, PairingGrant, TailscaleUnavailableReason,
    WorkspaceGateway,
    client_event::{ClientEventKind, ClientEventPageSize, ClientEventReport, ClientEventTime},
    client_start::ClientStart,
    device_lock::{DevicePasscode, DeviceUnlock},
    wake_relay::WakeRelay,
};
use mimux_wire::{
    client_events::{decode_client_events_page_token, encode_client_events_page_token},
    pb::{self, ErrorDetail, ErrorReason, connection_service_server::ConnectionService},
};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use super::error_detail;
use crate::connections::{
    AccessLock, ConnectionAccess, ConnectionRequestOrigin, ConnectionSecurity,
    pairing_attempts::PairingClient,
};

pub(crate) mod pairing_watch;

#[derive(Clone)]
pub(crate) struct ConnectionApi {
    pub(crate) security: ConnectionSecurity,
    pub(crate) lan: std::sync::Arc<crate::connections::lan::LanRuntime>,
    pub(crate) transport: std::sync::Arc<crate::webtransport::TransportRuntime>,
    pub(crate) local_machine: mimux_models::MachineName,
    pub(crate) workspace: crate::workspace_replication::WorkspaceReplication,
    /// What follows the Tailscale Serve mapping each Tailscale request reads.
    pub(crate) tailscale_serve: crate::tailscale_serve::TailscaleServe,
    pub(crate) remote_hosts: crate::remote_hosts::RemoteHosts,
    pub(crate) sleep_holds: crate::sleep_hold::SleepHoldState,
    pub(crate) wake_relay_certificates: crate::wake_relay_certificates::WakeRelayCertificateList,
}

impl ConnectionApi {
    /// The configured wake relay, with the listen address and certificates it last reported.
    fn wake_relay(&self) -> Option<WakeRelay> {
        let address = self.remote_hosts.wake_relay()?.clone();
        let (listen, certificates) = self.wake_relay_certificates.current(jiff::Timestamp::now());
        Some(WakeRelay {
            address,
            listen,
            certificates,
        })
    }
}

#[tonic::async_trait]
impl ConnectionService for ConnectionApi {
    async fn open_stream_connection(
        &self,
        request: Request<pb::OpenStreamConnectionRequest>,
    ) -> Result<Response<pb::OpenStreamConnectionResponse>, Status> {
        let access = request
            .extensions()
            .get::<ConnectionAccess>()
            .cloned()
            .ok_or_else(|| Status::unauthenticated("Pair this browser to continue."))?;
        let origin = request
            .extensions()
            .get::<ConnectionRequestOrigin>()
            .cloned()
            .unwrap_or_else(|| ConnectionRequestOrigin {
                page: self.security.local_origin.clone(),
                server: self.security.local_origin.clone(),
            });
        self.transport
            .bootstrap(access, origin)
            .await
            .map(Response::new)
    }

    async fn get_tailscale_access(
        &self,
        _: Request<pb::GetTailscaleAccessRequest>,
    ) -> Result<Response<pb::GetTailscaleAccessResponse>, Status> {
        let report = self.security.tailscale_status().await;
        self.tailscale_serve.note(&report).await;
        Ok(Response::new(pb::GetTailscaleAccessResponse {
            access: Some(report.access.into()),
        }))
    }
    async fn enable_tailscale_access(
        &self,
        _: Request<pb::EnableTailscaleAccessRequest>,
    ) -> Result<Response<pb::EnableTailscaleAccessResponse>, Status> {
        let report = self
            .security
            .set_tailscale_access(true)
            .await
            .map_err(|error| tailscale_status(&error))?;
        self.tailscale_serve.note(&report).await;
        Ok(Response::new(pb::EnableTailscaleAccessResponse {
            access: Some(report.access.into()),
        }))
    }
    async fn disable_tailscale_access(
        &self,
        _: Request<pb::DisableTailscaleAccessRequest>,
    ) -> Result<Response<pb::DisableTailscaleAccessResponse>, Status> {
        let report = self
            .security
            .set_tailscale_access(false)
            .await
            .map_err(|error| tailscale_status(&error))?;
        self.tailscale_serve.note(&report).await;
        Ok(Response::new(pb::DisableTailscaleAccessResponse {
            access: Some(report.access.into()),
        }))
    }

    async fn get_connection_status(
        &self,
        _: Request<pb::GetConnectionStatusRequest>,
    ) -> Result<Response<pb::GetConnectionStatusResponse>, Status> {
        Ok(Response::new(pb::GetConnectionStatusResponse {
            local_origin: self.security.local_origin.as_str().to_owned(),
            lan: Some(self.lan.status().await.into()),
        }))
    }
    async fn enable_lan_access(
        &self,
        request: Request<pb::EnableLanAccessRequest>,
    ) -> Result<Response<pb::EnableLanAccessResponse>, Status> {
        let port = request
            .into_inner()
            .port
            .map(|port| {
                u16::try_from(port)
                    .ok()
                    .filter(|port| *port > 0)
                    .ok_or_else(|| {
                        connection_error(
                            Code::InvalidArgument,
                            "Use a LAN port between 1 and 65535.",
                            ErrorReason::InvalidArgument,
                        )
                    })
            })
            .transpose()?;
        self.lan.enable(port).await?;
        Ok(Response::new(pb::EnableLanAccessResponse {}))
    }
    async fn disable_lan_access(
        &self,
        _: Request<pb::DisableLanAccessRequest>,
    ) -> Result<Response<pb::DisableLanAccessResponse>, Status> {
        self.lan.disable().await?;
        Ok(Response::new(pb::DisableLanAccessResponse {}))
    }

    async fn get_connection_authentication(
        &self,
        request: Request<pb::GetConnectionAuthenticationRequest>,
    ) -> Result<Response<pb::GetConnectionAuthenticationResponse>, Status> {
        let access = match request.extensions().get::<ConnectionAccess>() {
            Some(ConnectionAccess {
                device: Some(device),
                lock: AccessLock::Locked,
                ..
            }) => ConnectionAuthenticationAccess::Locked {
                device: device.id.clone(),
                machine: self.local_machine.clone(),
                wake_relay: self.wake_relay(),
            },
            Some(access) => ConnectionAuthenticationAccess::Authenticated {
                device: access.device.as_ref().map(|device| device.id.clone()),
                machine: Some(self.local_machine.clone()),
                workspace_peers: self
                    .workspace
                    .gateways()
                    .into_iter()
                    .map(|(machine, origin)| WorkspaceGateway {
                        wake: self.remote_hosts.wake_of(machine.as_remote_host()),
                        machine,
                        origin,
                    })
                    .collect(),
                sleep_holds: self.sleep_holds.current(),
                wake_relay: self.wake_relay(),
                lock: Some(match access.lock {
                    AccessLock::Unlocked => DeviceLockState::Unlocked,
                    AccessLock::NotRequired { cleared_at } => {
                        DeviceLockState::NotRequired { cleared_at }
                    }
                    // Only a device's access is locked; the host's never is.
                    AccessLock::Locked => DeviceLockState::NotRequired { cleared_at: None },
                }),
            },
            None => ConnectionAuthenticationAccess::Unauthenticated,
        };
        Ok(Response::new(
            ConnectionAuthentication {
                access,
                wire_contract: Some(mimux_wire::WIRE_CONTRACT.to_owned()),
                upload_size_bytes_max: Some(
                    get_upload_file_constraints::execute(GetUploadFileConstraints).size_bytes_max,
                ),
                server_build: crate::build_identity(),
            }
            .into(),
        ))
    }

    async fn issue_pairing_credential(
        &self,
        request: Request<pb::IssuePairingCredentialRequest>,
    ) -> Result<Response<pb::IssuePairingCredentialResponse>, Status> {
        // A device with a passcode could pair a fresh device of its own without one.
        if request
            .extensions()
            .get::<ConnectionAccess>()
            .is_some_and(|access| access.lock == AccessLock::Unlocked)
        {
            return Err(connection_error(
                Code::PermissionDenied,
                "A device with a passcode cannot pair other devices.",
                ErrorReason::DevicePasscodeRefusesPairing,
            ));
        }
        if request.get_ref().passcode.is_some() {
            super::require_host(
                &request,
                "Only this computer pairs a device with a passcode.",
            )?;
        }
        let request = request.into_inner();
        let passcode = request.passcode.map(parse_passcode).transpose()?;
        let origin = ConnectionOrigin::parse(&request.origin).map_err(|_| {
            connection_error(
                Code::InvalidArgument,
                "The pairing origin is invalid.",
                ErrorReason::InvalidArgument,
            )
        })?;
        if origin != self.security.local_origin && !self.lan.permits_origin(&origin).await {
            let tailscale = self.security.tailscale_status().await;
            self.tailscale_serve.note(&tailscale).await;
            if !matches!(tailscale.access, mimux_models::connections::TailscaleAccess::Enabled(ref allowed) if allowed.as_origin() == &origin)
            {
                return Err(connection_error(
                    Code::FailedPrecondition,
                    "The requested connection address is unavailable.",
                    ErrorReason::ConnectionAddressUnavailable,
                ));
            }
        }
        let passcode = match passcode {
            Some(passcode) => Some(passcode_secrets(passcode).await?),
            None => None,
        };
        let credential = generate_pairing_credential()
            .map_err(|_| unexpected("A pairing credential could not be generated."))?;
        let expires_at = issue_pairing::execute(
            IssuePairing {
                credential_hash: pairing_credential_hash(&credential),
                origin: origin.clone(),
                passcode,
                now_seconds: now_seconds()?,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| connection_status(&error))?;
        self.security.pairing_changes.send_replace(());
        Ok(Response::new(
            PairingGrant {
                origin,
                credential,
                expires_at_unix_seconds: expires_at,
            }
            .into(),
        ))
    }

    async fn pair_device(
        &self,
        request: Request<pb::PairDeviceRequest>,
    ) -> Result<Response<pb::PairDeviceResponse>, Status> {
        // The local socket's requests name no client: only this computer reaches it.
        let client = request
            .extensions()
            .get::<PairingClient>()
            .copied()
            .unwrap_or(PairingClient::ThisComputer);
        self.security.admit_pairing(client).await?;
        let origin = request
            .extensions()
            .get::<ConnectionRequestOrigin>()
            .ok_or_else(|| {
                connection_error(
                    Code::PermissionDenied,
                    "Pairing requires its matching browser origin.",
                    ErrorReason::PairingOriginRequired,
                )
            })?
            .clone();
        let request = request.into_inner();
        let credential_in_response = request.credential_in_response;
        let credential = PairingCredential::parse(request.credential)
            .map_err(|_| connection_status(&ConnectionError::InvalidPairing))?;
        let label = ConnectionLabel::parse(request.label).map_err(|_| {
            connection_error(
                Code::InvalidArgument,
                "Use a device name with 1 to 80 characters.",
                ErrorReason::InvalidArgument,
            )
        })?;
        let served_page = origin.page == origin.server;
        let device_credential = generate_credential()
            .map_err(|_| unexpected("A device credential could not be generated."))?;
        let id_credential =
            generate_credential().map_err(|_| unexpected("A device ID could not be generated."))?;
        let device_id = exchange_pairing::execute(
            ExchangePairing {
                credential_hash: pairing_credential_hash(&credential),
                grant_origin: origin.server.clone(),
                device_origin: origin.page,
                device_id: PairedDeviceId::from_credential(&id_credential),
                device_hash: credential_hash(&device_credential),
                label,
                now_seconds: now_seconds()?,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| connection_status(&error))?;
        self.security.pairing_changes.send_replace(());
        let mut response = Response::new(pb::PairDeviceResponse {
            device_id: device_id.as_str().to_owned(),
            device_credential: if credential_in_response {
                device_credential.expose().to_owned()
            } else {
                String::new()
            },
        });
        // A page of another box's origin keeps only the credential, since Safari keeps a cookie
        // this box sets for it briefly; a page this box served also keeps the cookie, which admits
        // it when the credential it sends no longer does.
        if credential_in_response && !served_page {
            return Ok(response);
        }
        let secure = if origin.server.is_secure() {
            "; Secure"
        } else {
            ""
        };
        let cookie = format!(
            "mimux_session={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=34560000{secure}",
            device_credential.expose()
        );
        response.metadata_mut().insert(
            "set-cookie",
            cookie
                .parse()
                .map_err(|_| unexpected("The device cookie could not be encoded."))?,
        );
        Ok(response)
    }

    async fn get_pairing_status(
        &self,
        request: Request<pb::GetPairingStatusRequest>,
    ) -> Result<Response<pb::GetPairingStatusResponse>, Status> {
        use mimux_application::connections::get_pairing::{self, GetPairing};

        let credential =
            PairingCredential::parse(request.into_inner().credential).map_err(|_| {
                connection_error(
                    Code::InvalidArgument,
                    "The pairing code is invalid.",
                    ErrorReason::InvalidArgument,
                )
            })?;
        let state = get_pairing::execute(
            GetPairing {
                credential_hash: pairing_credential_hash(&credential),
                now_seconds: now_seconds()?,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| connection_status(&error))?;
        Ok(Response::new(pb::GetPairingStatusResponse {
            status: Some(state.into()),
        }))
    }

    async fn list_paired_devices(
        &self,
        _: Request<pb::ListPairedDevicesRequest>,
    ) -> Result<Response<pb::ListPairedDevicesResponse>, Status> {
        let devices = list_devices::execute(list_devices::ListDevices, &self.security.database)
            .await
            .map_err(|error| connection_status(&error))?
            .into_iter()
            .map(|device| pb::PairedDevice {
                device_id: device.id.as_str().to_owned(),
                label: device.label.as_str().to_owned(),
                origin: device.origin.as_str().to_owned(),
                created_at_unix_seconds: device.created_at,
                passcode_required: device.passcode_required,
            })
            .collect();
        Ok(Response::new(pb::ListPairedDevicesResponse { devices }))
    }

    async fn revoke_paired_device(
        &self,
        request: Request<pb::RevokePairedDeviceRequest>,
    ) -> Result<Response<pb::RevokePairedDeviceResponse>, Status> {
        let device_id = parse_device_id(request.into_inner().device_id)?;
        self.security.revoke(device_id).await?;
        Ok(Response::new(pb::RevokePairedDeviceResponse {}))
    }

    async fn report_client_start(
        &self,
        request: Request<pb::ReportClientStartRequest>,
    ) -> Result<Response<pb::ReportClientStartResponse>, Status> {
        let device = request_device(&request);
        let start = ClientStart::try_from(request.into_inner())
            .map_err(|error| super::invalid_argument(error.field()))?;
        tracing::info!(
            device = device.as_ref().map(PairedDeviceId::as_str),
            navigation = ?start.navigation,
            previous_page_end = ?start.previous_page_end,
            restart_reason = ?start.restart_reason,
            "client page started"
        );
        Ok(Response::new(pb::ReportClientStartResponse {}))
    }

    async fn report_client_events(
        &self,
        request: Request<pb::ReportClientEventsRequest>,
    ) -> Result<Response<pb::ReportClientEventsResponse>, Status> {
        let device = request_device(&request);
        let report = ClientEventReport::try_from(request.into_inner()).map_err(|error| {
            tracing::debug!(field = error.field(), "client event report refused");
            super::invalid_argument("events")
        })?;
        for event in report.events() {
            if let ClientEventKind::Panic { message } = &event.kind {
                tracing::warn!(
                    device = device.as_ref().map(PairedDeviceId::as_str),
                    occurred_at = %event.occurred_at,
                    message = message.as_str(),
                    "client page panicked"
                );
            }
        }
        let received_at = ClientEventTime::from_unix_millis(now_millis()?);
        let recorded = record_client_events::execute(
            RecordClientEvents {
                device: device.clone(),
                report,
                received_at,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "recording client events failed");
            unexpected("The client events could not be recorded.")
        })?;
        tracing::debug!(
            device = device.as_ref().map(PairedDeviceId::as_str),
            recorded,
            "client events recorded"
        );
        Ok(Response::new(pb::ReportClientEventsResponse {}))
    }

    async fn list_client_events(
        &self,
        request: Request<pb::ListClientEventsRequest>,
    ) -> Result<Response<pb::ListClientEventsResponse>, Status> {
        let request = request.into_inner();
        let page_size = match request.page_size {
            0 => ClientEventPageSize::DEFAULT,
            size => ClientEventPageSize::try_new(size)
                .map_err(|_| super::invalid_argument("page_size"))?,
        };
        let after = request
            .page_token
            .as_deref()
            .map(decode_client_events_page_token)
            .transpose()
            .map_err(|error| super::invalid_argument(error.field()))?;
        let device = request
            .device_id
            .map(PairedDeviceId::parse)
            .transpose()
            .map_err(|_| super::invalid_argument("device_id"))?;
        let page = list_client_events::execute(
            ListClientEvents {
                device,
                since: request.since_unix_ms.map(ClientEventTime::from_unix_millis),
                page_size,
                after,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| {
            tracing::warn!(%error, "listing client events failed");
            unexpected("The client events could not be read.")
        })?;
        Ok(Response::new(pb::ListClientEventsResponse {
            events: page
                .events
                .iter()
                .map(pb::StoredClientEvent::from)
                .collect(),
            next_page_token: page
                .next
                .map_or_default(|cursor| encode_client_events_page_token(&cursor)),
            unreadable: page.unreadable,
        }))
    }

    async fn unlock_device(
        &self,
        request: Request<pb::UnlockDeviceRequest>,
    ) -> Result<Response<pb::UnlockDeviceResponse>, Status> {
        let Some(device) = request_device(&request) else {
            return Err(Status::failed_precondition(
                "This computer's own access has no passcode to unlock.",
            ));
        };
        let passcode = parse_passcode(request.into_inner().passcode)?;
        let DevicePasscodeState::Set(secrets) =
            get_device_passcode::execute(&device, &self.security.database)
                .await
                .map_err(|error| connection_status(&error))?
        else {
            return Err(connection_error(
                Code::FailedPrecondition,
                "This computer holds no passcode for this device yet.",
                ErrorReason::DevicePasscodeNotSet,
            ));
        };
        let attempt =
            self.security
                .unlock_attempts
                .begin(&device)
                .await
                .map_err(|retry_after| {
                    let retry_after_seconds = u32::try_from(retry_after.as_secs())
                        .unwrap_or(u32::MAX)
                        .saturating_add(u32::from(retry_after.subsec_nanos() > 0))
                        .max(1);
                    detailed_status(
                        Code::ResourceExhausted,
                        format!(
                            "Too many wrong passcodes. Try again in {} minutes.",
                            retry_after_seconds.div_ceil(60)
                        ),
                        &ErrorDetail {
                            retry_after_seconds: Some(retry_after_seconds),
                            ..error_detail(ErrorReason::DeviceUnlockAttemptsExhausted)
                        },
                    )
                })?;
        let unlock_key = secrets.unlock_key;
        let matches =
            tokio::task::spawn_blocking(move || device_passcode_matches(&passcode, &secrets))
                .await
                .map_err(|_| unexpected("The passcode could not be checked."))?
                .map_err(|error| {
                    tracing::warn!(error = format!("{error:#}"), "checking a passcode failed");
                    unexpected("The passcode could not be checked.")
                })?;
        if !matches {
            return Err(connection_error(
                Code::PermissionDenied,
                "That passcode is wrong.",
                ErrorReason::DevicePasscodeWrong,
            ));
        }
        attempt.succeeded();
        let expires_at = now_seconds()?
            .checked_add(UNLOCK_TOKEN_LIFETIME.as_secs())
            .and_then(|seconds| jiff::Timestamp::from_second(seconds).ok())
            .ok_or_else(|| connection_status(&ConnectionError::Clock))?;
        let token = issue_unlock_token(&device, &unlock_key, expires_at).map_err(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "issuing an unlock token failed"
            );
            unexpected("The device could not be unlocked.")
        })?;
        Ok(Response::new(DeviceUnlock { token, expires_at }.into()))
    }

    async fn set_paired_device_passcode(
        &self,
        request: Request<pb::SetPairedDevicePasscodeRequest>,
    ) -> Result<Response<pb::SetPairedDevicePasscodeResponse>, Status> {
        super::require_host(&request, "Only this computer sets a device's passcode.")?;
        let request = request.into_inner();
        let device = parse_device_id(request.device_id)?;
        let secrets = passcode_secrets(parse_passcode(request.passcode)?).await?;
        self.security
            .change_device_passcode(device, Some(secrets), now_seconds()?)
            .await
            .map_err(|error| connection_status(&error))?;
        Ok(Response::new(pb::SetPairedDevicePasscodeResponse {}))
    }

    async fn clear_paired_device_passcode(
        &self,
        request: Request<pb::ClearPairedDevicePasscodeRequest>,
    ) -> Result<Response<pb::ClearPairedDevicePasscodeResponse>, Status> {
        super::require_host(&request, "Only this computer clears a device's passcode.")?;
        let device = parse_device_id(request.into_inner().device_id)?;
        self.security
            .change_device_passcode(device, None, now_seconds()?)
            .await
            .map_err(|error| connection_status(&error))?;
        Ok(Response::new(pb::ClearPairedDevicePasscodeResponse {}))
    }
}

fn parse_passcode(value: String) -> Result<DevicePasscode, Status> {
    DevicePasscode::parse(value).map_err(|_| {
        connection_error(
            Code::InvalidArgument,
            format!(
                "Use a passcode of {} to {} digits.",
                DevicePasscode::DIGITS_MIN,
                DevicePasscode::DIGITS_MAX
            ),
            ErrorReason::InvalidArgument,
        )
    })
}

fn parse_device_id(value: String) -> Result<PairedDeviceId, Status> {
    PairedDeviceId::parse(value).map_err(|_| {
        connection_error(
            Code::InvalidArgument,
            "The device ID is invalid.",
            ErrorReason::InvalidArgument,
        )
    })
}

/// Hashes `passcode` off the asynchronous workers, since Argon2 takes tens of milliseconds.
async fn passcode_secrets(
    passcode: DevicePasscode,
) -> Result<mimux_models::workspace::PairedDevicePasscodeSecretsValue, Status> {
    tokio::task::spawn_blocking(move || device_passcode_secrets(&passcode))
        .await
        .map_err(|_| unexpected("The passcode could not be hashed."))?
        .map_err(|error| {
            tracing::warn!(error = format!("{error:#}"), "hashing a passcode failed");
            unexpected("The passcode could not be hashed.")
        })
}

/// The paired device whose credential `request` carried.
fn request_device<T>(request: &Request<T>) -> Option<PairedDeviceId> {
    request
        .extensions()
        .get::<ConnectionAccess>()
        .and_then(|access| access.device.as_ref())
        .map(|device| device.id.clone())
}

fn now_millis() -> Result<i64, Status> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|value| i64::try_from(value.as_millis()).ok())
        .ok_or_else(|| connection_status(&ConnectionError::Clock))
}

fn now_seconds() -> Result<i64, Status> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|value| i64::try_from(value.as_secs()).ok())
        .ok_or_else(|| connection_status(&ConnectionError::Clock))
}

/// Builds a connection failure whose `reason` lets clients branch without reading `message`.
pub(crate) fn connection_error(
    code: Code,
    message: impl Into<String>,
    reason: ErrorReason,
) -> Status {
    detailed_status(code, message, &error_detail(reason))
}

fn detailed_status(code: Code, message: impl Into<String>, detail: &ErrorDetail) -> Status {
    Status::with_details(code, message, detail.encode_to_vec().into())
}

fn unexpected(message: &'static str) -> Status {
    connection_error(Code::Internal, message, ErrorReason::Unexpected)
}

pub(crate) fn connection_status(error: &ConnectionError) -> Status {
    let (code, reason) = match error {
        ConnectionError::InvalidPairing => (Code::Unauthenticated, ErrorReason::PairingInvalid),
        ConnectionError::Capacity => (Code::ResourceExhausted, ErrorReason::PairingCapacityReached),
        ConnectionError::DeviceNotFound => (Code::NotFound, ErrorReason::NotFound),
        ConnectionError::InvalidStoredValue(_) | ConnectionError::InvalidStoredPasscode => {
            (Code::DataLoss, ErrorReason::Unexpected)
        }
        ConnectionError::Database(_) | ConnectionError::Clock => {
            (Code::Internal, ErrorReason::Unexpected)
        }
    };
    if matches!(code, Code::Internal | Code::DataLoss) {
        tracing::warn!(%error, grpc_code = ?code, "connection operation failed");
    }
    connection_error(code, error.to_string(), reason)
}

fn tailscale_status(error: &SetTailscaleAccessError) -> Status {
    let (code, unavailable_reason) = match error {
        SetTailscaleAccessError::Conflict { .. } => (Code::FailedPrecondition, None),
        SetTailscaleAccessError::Unavailable(error) => (
            if error.reason == TailscaleUnavailableReason::CommandTimedOut {
                Code::Unavailable
            } else {
                Code::FailedPrecondition
            },
            Some(error.reason),
        ),
        SetTailscaleAccessError::Cli(error) => (
            match error {
                TailscaleCliError::Incompatible(_)
                | TailscaleCliError::Rejected {
                    exit_code: Some(2), ..
                } => Code::FailedPrecondition,
                TailscaleCliError::TimedOut => Code::Unavailable,
                TailscaleCliError::Process(_) | TailscaleCliError::Rejected { .. } => {
                    Code::Internal
                }
            },
            Some(error.reason()),
        ),
    };
    tracing::warn!(error = ?error, grpc_code = ?code, "changing Tailscale access failed");
    let detail = match unavailable_reason {
        None => error_detail(ErrorReason::TailscaleConflict),
        Some(reason) => ErrorDetail {
            tailscale_unavailable_reason: Some(i32::from(pb::TailscaleUnavailableReason::from(
                reason,
            ))),
            ..error_detail(ErrorReason::TailscaleUnavailable)
        },
    };
    detailed_status(code, error.to_string(), &detail)
}
