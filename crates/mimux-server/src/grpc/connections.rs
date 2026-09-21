use std::time::{SystemTime, UNIX_EPOCH};

use mimux_application::connections::{
    ConnectionError,
    exchange_pairing::{self, ExchangePairing},
    issue_pairing::{self, IssuePairing},
    list_devices,
};
use mimux_infra::connections::{
    credential_hash, generate_credential, generate_pairing_credential, pairing_credential_hash,
};
use mimux_models::connections::{
    ConnectionLabel, ConnectionOrigin, PairedDeviceId, PairingCredential,
};
use mimux_wire::pb::{self, connection_service_server::ConnectionService};
use tonic::{Request, Response, Status};

use crate::connections::{ConnectionAccess, ConnectionRequestOrigin, ConnectionSecurity};

pub(crate) mod pairing_watch;

#[derive(Clone)]
pub(crate) struct ConnectionApi {
    pub(crate) security: ConnectionSecurity,
    pub(crate) lan: std::sync::Arc<crate::connections::lan::LanRuntime>,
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
            .map_or_else(
                || self.security.local_origin.clone(),
                |origin| origin.0.clone(),
            );
        let transport = self
            .security
            .transport
            .get()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| Status::unavailable("Streaming is starting."))?;
        transport.bootstrap(access, origin).await.map(Response::new)
    }

    async fn get_tailscale_access(
        &self,
        _: Request<pb::GetTailscaleAccessRequest>,
    ) -> Result<Response<pb::GetTailscaleAccessResponse>, Status> {
        use mimux_models::connections::TailscaleAccess;
        use pb::get_tailscale_access_response::State;
        let state = match self.security.tailscale.status().await {
            TailscaleAccess::Enabled(origin) => State::HttpsOrigin(origin.as_str().to_owned()),
            TailscaleAccess::Available => State::Available(true),
            TailscaleAccess::Conflict(reason) => State::Conflict(reason),
            TailscaleAccess::Unavailable(reason) => State::Unavailable(reason),
        };
        Ok(Response::new(pb::GetTailscaleAccessResponse {
            state: Some(state),
        }))
    }
    async fn enable_tailscale_access(
        &self,
        _: Request<pb::EnableTailscaleAccessRequest>,
    ) -> Result<Response<pb::EnableTailscaleAccessResponse>, Status> {
        self.security
            .tailscale
            .set_enabled(true)
            .await
            .map_err(|error| tailscale_status(&error))?;
        Ok(Response::new(pb::EnableTailscaleAccessResponse {}))
    }
    async fn disable_tailscale_access(
        &self,
        _: Request<pb::DisableTailscaleAccessRequest>,
    ) -> Result<Response<pb::DisableTailscaleAccessResponse>, Status> {
        self.security
            .tailscale
            .set_enabled(false)
            .await
            .map_err(|error| tailscale_status(&error))?;
        Ok(Response::new(pb::DisableTailscaleAccessResponse {}))
    }

    async fn get_connection_status(
        &self,
        _: Request<pb::GetConnectionStatusRequest>,
    ) -> Result<Response<pb::GetConnectionStatusResponse>, Status> {
        Ok(Response::new(pb::GetConnectionStatusResponse {
            local_origin: self.security.local_origin.as_str().to_owned(),
            lan: Some(self.lan.status().await),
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
                    .ok_or_else(|| Status::invalid_argument("Use a LAN port between 1 and 65535."))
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
        let access = request.extensions().get::<ConnectionAccess>();
        Ok(Response::new(pb::GetConnectionAuthenticationResponse {
            authenticated: access.is_some(),
            device_id: access
                .and_then(|access| access.device.as_ref().map(|id| id.as_str().to_owned())),
        }))
    }

    async fn issue_pairing_credential(
        &self,
        request: Request<pb::IssuePairingCredentialRequest>,
    ) -> Result<Response<pb::IssuePairingCredentialResponse>, Status> {
        let origin = ConnectionOrigin::parse(&request.into_inner().origin)
            .map_err(|_| Status::invalid_argument("The pairing origin is invalid."))?;
        if origin != self.security.local_origin && !self.lan.permits_origin(&origin).await {
            let tailscale = self.security.tailscale.status().await;
            if !matches!(tailscale, mimux_models::connections::TailscaleAccess::Enabled(ref allowed) if allowed == &origin)
            {
                return Err(Status::failed_precondition(
                    "The requested connection address is unavailable.",
                ));
            }
        }
        let credential = generate_pairing_credential()
            .map_err(|_| Status::internal("A pairing credential could not be generated."))?;
        let expires_at = issue_pairing::execute(
            IssuePairing {
                credential_hash: pairing_credential_hash(&credential),
                origin: origin.clone(),
                now_seconds: now_seconds()?,
            },
            &self.security.database,
        )
        .await
        .map_err(|error| connection_status(&error))?;
        self.security.pairing_changes.send_replace(());
        Ok(Response::new(pb::IssuePairingCredentialResponse {
            url: format!("{}/#pair={}", origin.as_str(), credential.expose()),
            expires_at_unix_seconds: expires_at,
        }))
    }

    async fn pair_device(
        &self,
        request: Request<pb::PairDeviceRequest>,
    ) -> Result<Response<pb::PairDeviceResponse>, Status> {
        self.security.admit_pairing().await?;
        let origin = request
            .extensions()
            .get::<ConnectionRequestOrigin>()
            .ok_or_else(|| {
                Status::permission_denied("Pairing requires its matching browser origin.")
            })?
            .0
            .clone();
        let request = request.into_inner();
        let credential = PairingCredential::parse(request.credential)
            .map_err(|_| connection_status(&ConnectionError::InvalidPairing))?;
        let label = ConnectionLabel::parse(&request.label)
            .map_err(|_| Status::invalid_argument("Use a device name with 1 to 80 characters."))?;
        let device_credential = generate_credential()
            .map_err(|_| Status::internal("A device credential could not be generated."))?;
        let id_credential = generate_credential()
            .map_err(|_| Status::internal("A device ID could not be generated."))?;
        let device_id = exchange_pairing::execute(
            ExchangePairing {
                credential_hash: pairing_credential_hash(&credential),
                origin: origin.clone(),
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
        });
        let secure = if origin.is_secure() { "; Secure" } else { "" };
        let cookie = format!(
            "mimux_session={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=34560000{secure}",
            device_credential.expose()
        );
        response.metadata_mut().insert(
            "set-cookie",
            cookie
                .parse()
                .map_err(|_| Status::internal("The device cookie could not be encoded."))?,
        );
        Ok(response)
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
            })
            .collect();
        Ok(Response::new(pb::ListPairedDevicesResponse { devices }))
    }

    async fn revoke_paired_device(
        &self,
        request: Request<pb::RevokePairedDeviceRequest>,
    ) -> Result<Response<pb::RevokePairedDeviceResponse>, Status> {
        let device_id = PairedDeviceId::parse(request.into_inner().device_id)
            .map_err(|_| Status::invalid_argument("The device ID is invalid."))?;
        self.security.revoke(device_id).await?;
        Ok(Response::new(pb::RevokePairedDeviceResponse {}))
    }
}

fn now_seconds() -> Result<i64, Status> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|value| i64::try_from(value.as_secs()).ok())
        .ok_or_else(|| connection_status(&ConnectionError::Clock))
}

pub(crate) fn connection_status(error: &ConnectionError) -> Status {
    match error {
        ConnectionError::InvalidPairing => Status::unauthenticated(error.to_string()),
        ConnectionError::Capacity => Status::resource_exhausted(error.to_string()),
        ConnectionError::InvalidStoredValue(_) => Status::data_loss(error.to_string()),
        ConnectionError::Database(_) | ConnectionError::Clock => {
            tracing::warn!(%error, "connection operation failed");
            Status::internal(error.to_string())
        }
    }
}

fn tailscale_status(error: &anyhow::Error) -> Status {
    tracing::warn!(%error, "changing Tailscale access failed");
    Status::failed_precondition(error.to_string())
}
