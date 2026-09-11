use std::{collections::HashMap, sync::Arc, time::Instant};

use axum::{
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use mimux_application::connections::{authenticate, revoke_device};
use mimux_infra::connections::credential_hash;
use mimux_models::connections::{ConnectionCredential, ConnectionOrigin, PairedDeviceId};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct ConnectionSecurity {
    host_hash: [u8; 32],
    admission: Arc<tokio::sync::Semaphore>,
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) local_origin: ConnectionOrigin,
    pub(crate) tailscale: mimux_infra::connections::tailscale::TailscaleCli,
    devices: Arc<Mutex<HashMap<PairedDeviceId, CancellationToken>>>,
    attempts: Arc<Mutex<(Instant, u32)>>,
    pub(crate) pairing_changes: tokio::sync::watch::Sender<()>,
    pub(crate) pairing_watchers: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone)]
pub(crate) struct ConnectionAccess {
    pub(crate) device: Option<PairedDeviceId>,
    pub(crate) cancellation: ConnectionCancellation,
}

#[derive(Clone, Default)]
pub(crate) struct ConnectionCancellation {
    device: CancellationToken,
    pub(crate) listener: CancellationToken,
}

impl ConnectionCancellation {
    pub(crate) async fn cancelled(&self) {
        tokio::select! {
            () = self.device.cancelled() => {},
            () = self.listener.cancelled() => {},
        }
    }
}

#[derive(Clone)]
pub(crate) struct ListenerCancellation(pub(crate) CancellationToken);

#[derive(Clone)]
pub(crate) struct ConnectionRequestOrigin(pub(crate) ConnectionOrigin);

impl ConnectionSecurity {
    pub(crate) fn new(
        credential: &ConnectionCredential,
        database: sqlx::SqlitePool,
        local_origin: ConnectionOrigin,
        tailscale: mimux_infra::connections::tailscale::TailscaleCli,
    ) -> Self {
        Self {
            host_hash: credential_hash(credential),
            admission: Arc::new(tokio::sync::Semaphore::new(16)),
            database,
            local_origin,
            tailscale,
            devices: Arc::default(),
            attempts: Arc::new(Mutex::new((Instant::now(), 0))),
            pairing_changes: tokio::sync::watch::channel(()).0,
            pairing_watchers: Arc::new(tokio::sync::Semaphore::new(8)),
        }
    }

    async fn authenticate(
        &self,
        headers: &axum::http::HeaderMap,
        origin: Option<&ConnectionRequestOrigin>,
    ) -> Result<Option<ConnectionAccess>, tonic::Status> {
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|cookies| {
                cookies
                    .split(';')
                    .map(str::trim)
                    .find_map(|cookie| cookie.strip_prefix("mimux_session="))
            });
        let Some(credential) = bearer
            .or(cookie)
            .and_then(|value| ConnectionCredential::parse(value.to_owned()).ok())
        else {
            return Ok(None);
        };
        let hash = credential_hash(&credential);
        if bearer.is_some() && hash == self.host_hash {
            return Ok(Some(ConnectionAccess {
                device: None,
                cancellation: ConnectionCancellation::default(),
            }));
        }
        let mut devices = self.devices.lock().await;
        let Some(device) = authenticate::execute(hash, &self.database)
            .await
            .map_err(|error| crate::grpc::connections::connection_status(&error))?
        else {
            return Ok(None);
        };
        if bearer.is_none() && origin.is_none_or(|origin| origin.0 != device.origin) {
            return Ok(None);
        }
        let cancellation = devices.entry(device.id.clone()).or_default().clone();
        Ok(Some(ConnectionAccess {
            device: Some(device.id),
            cancellation: ConnectionCancellation {
                device: cancellation,
                listener: CancellationToken::new(),
            },
        }))
    }

    pub(crate) async fn revoke(&self, device: PairedDeviceId) -> Result<(), tonic::Status> {
        let mut devices = self.devices.lock().await;
        revoke_device::execute(device.clone(), &self.database)
            .await
            .map_err(|error| crate::grpc::connections::connection_status(&error))?;
        if let Some(cancellation) = devices.remove(&device) {
            cancellation.cancel();
        }
        Ok(())
    }

    pub(crate) async fn admit_pairing(&self) -> Result<(), tonic::Status> {
        let mut attempts = self.attempts.lock().await;
        if attempts.0.elapsed().as_secs() >= 60 {
            *attempts = (Instant::now(), 0);
        }
        if attempts.1 >= 5 {
            return Err(tonic::Status::resource_exhausted(
                "Too many pairing attempts. Try again in one minute.",
            ));
        }
        attempts.1 += 1;
        Ok(())
    }
}

pub(crate) async fn protect(
    State(security): State<ConnectionSecurity>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let protected = path.starts_with("/ws")
        || path.starts_with("/api/")
        || path.starts_with("/mimux.")
        || path.starts_with("/grpc.");
    if !protected {
        return next.run(request).await;
    }
    let Ok(_admission) = security.admission.try_acquire() else {
        return tonic::Status::resource_exhausted("Too many concurrent requests. Retry shortly.")
            .into_http();
    };
    let public = matches!(
        path,
        "/mimux.v1.ConnectionService/GetConnectionAuthentication"
            | "/mimux.v1.ConnectionService/PairDevice"
    );
    let websocket = path.starts_with("/ws");
    let authority = request
        .uri()
        .authority()
        .map(axum::http::uri::Authority::as_str)
        .or_else(|| {
            request
                .headers()
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
        });
    if let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| ConnectionOrigin::parse(value).ok())
        .filter(|origin| Some(origin.authority()) == authority)
    {
        request
            .extensions_mut()
            .insert(ConnectionRequestOrigin(origin));
    }
    let access = match security
        .authenticate(
            request.headers(),
            request.extensions().get::<ConnectionRequestOrigin>(),
        )
        .await
    {
        Ok(access) => access,
        Err(status) => return status.into_http(),
    };
    let mut cancellation = None;
    match access {
        Some(mut access) => {
            if let Some(listener) = request.extensions().get::<ListenerCancellation>() {
                access.cancellation.listener = listener.0.clone();
            }
            cancellation = Some(access.cancellation.clone());
            request.extensions_mut().insert(access);
        }
        None if !public => {
            return if websocket {
                (StatusCode::UNAUTHORIZED, "Pair this browser to continue.").into_response()
            } else {
                tonic::Status::unauthenticated("Pair this browser to continue.").into_http()
            };
        }
        None => {}
    }
    let cancel_response = request.uri().path().contains("/Watch");
    let response = next.run(request).await;
    if let Some(cancellation) = cancellation.filter(|_| cancel_response) {
        use futures_util::StreamExt as _;
        let (parts, body) = response.into_parts();
        let frames = http_body_util::BodyStream::new(body)
            .take_until(async move { cancellation.cancelled().await });
        return Response::from_parts(
            parts,
            axum::body::Body::new(http_body_util::StreamBody::new(frames)),
        );
    }
    response
}

pub mod command;
pub(crate) mod lan;
