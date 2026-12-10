use std::{
    future::IntoFuture as _,
    net::SocketAddr,
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};

use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    middleware::Next,
    response::Response,
};
use mimux_application::connections::{get_lan_configuration, save_lan_configuration};
use mimux_models::connections::{ConnectionOrigin, LanAccessIssue, LanConfiguration, LanStatus};
use mimux_wire::pb::ErrorReason;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use tonic::Code;

use super::{
    ListenerCancellation,
    lan_hosts::{self, LanHosts},
    pairing_attempts::PairingClient,
};
use crate::grpc::connections::connection_error;

#[cfg(all(test, target_os = "linux"))]
mod tests;

pub(crate) struct LanRuntime {
    database: sqlx::SqlitePool,
    application: OnceLock<Weak<Router>>,
    /// Binds its stream listener on the LAN addresses while the LAN listener serves.
    transport: Arc<crate::webtransport::TransportRuntime>,
    state: Mutex<LanState>,
}

struct LanState {
    configuration: LanConfiguration,
    running: Option<RunningLan>,
    issue: Option<LanAccessIssue>,
}

struct RunningLan {
    cancellation: CancellationToken,
    server: tokio::task::JoinHandle<()>,
}

impl LanRuntime {
    pub(crate) async fn new(
        database: sqlx::SqlitePool,
        transport: Arc<crate::webtransport::TransportRuntime>,
    ) -> anyhow::Result<Arc<Self>> {
        let configuration = get_lan_configuration::execute(&database).await?;
        Ok(Arc::new(Self {
            database,
            application: OnceLock::new(),
            transport,
            state: Mutex::new(LanState {
                configuration,
                running: None,
                issue: None,
            }),
        }))
    }

    pub(crate) async fn initialize(&self, application: &Arc<Router>) -> anyhow::Result<()> {
        self.application
            .set(Arc::downgrade(application))
            .map_err(|_| anyhow::anyhow!("LAN application is already initialized"))?;
        let restore = self.state.lock().await.configuration.enabled;
        if restore && let Err(error) = self.enable(None).await {
            tracing::warn!(%error, "restoring LAN access failed");
        }
        Ok(())
    }

    pub(crate) async fn enable(&self, port: Option<u16>) -> Result<(), tonic::Status> {
        let mut state = self.state.lock().await;
        if state
            .running
            .as_ref()
            .is_some_and(|running| running.server.is_finished())
        {
            state.running = None;
        }
        if state.running.is_some() {
            return if port.is_none_or(|port| port == state.configuration.port) {
                Ok(())
            } else {
                Err(connection_error(
                    Code::FailedPrecondition,
                    "Disable LAN access before changing its port.",
                    ErrorReason::LanEnabledOnAnotherPort,
                ))
            };
        }
        let application = self
            .application
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| {
                connection_error(
                    Code::Unavailable,
                    "Connection setup is starting.",
                    ErrorReason::Busy,
                )
            })?;
        let port = port.unwrap_or(state.configuration.port);
        let listener =
            match tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await {
                Ok(listener) => listener,
                Err(error) => {
                    tracing::warn!(%error, port, "binding LAN listener failed");
                    state.issue = Some(LanAccessIssue::PortUnavailable);
                    return Err(connection_error(
                        Code::Unavailable,
                        format!("LAN port {port} is unavailable. Choose another port and retry."),
                        ErrorReason::LanPortUnavailable,
                    ));
                }
            };
        let port = listener
            .local_addr()
            .map_err(|_| {
                connection_error(
                    Code::Internal,
                    "The LAN listener address is unavailable.",
                    ErrorReason::Unexpected,
                )
            })?
            .port();
        let mut configuration = state.configuration.clone();
        configuration.enabled = true;
        configuration.port = port;
        save_lan_configuration::execute(configuration.clone(), &self.database)
            .await
            .map_err(|error| crate::grpc::connections::connection_status(&error))?;
        let cancellation = CancellationToken::new();
        let router = behind_lan_admission(&application, port, cancellation.clone());
        let stopping = cancellation.clone();
        let transport = Arc::clone(&self.transport);
        let server = tokio::spawn(async move {
            let serving = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(stopping.clone().cancelled_owned())
            .into_future();
            tokio::pin!(serving);
            let result = tokio::select! {
                result = &mut serving => Some(result),
                () = stopping.cancelled() => tokio::time::timeout(Duration::from_secs(2), &mut serving).await.ok(),
            };
            if let Some(Err(error)) = result {
                tracing::warn!(%error, "LAN listener stopped");
            }
            // Disabling and shutdown close the stream listener themselves once this task ends.
            if !stopping.is_cancelled() {
                transport.note_lan_access(false).await;
            }
        });
        state.configuration = configuration;
        state.running = Some(RunningLan {
            cancellation,
            server,
        });
        state.issue = None;
        self.transport.note_lan_access(true).await;
        Ok(())
    }

    pub(crate) async fn disable(&self) -> Result<(), tonic::Status> {
        let mut state = self.state.lock().await;
        if let Some(running) = state.running.take() {
            running.stop().await;
            self.transport.note_lan_access(false).await;
        }
        let mut configuration = state.configuration.clone();
        configuration.enabled = false;
        if let Err(error) =
            save_lan_configuration::execute(configuration.clone(), &self.database).await
        {
            state.issue = Some(LanAccessIssue::RestartSettingUnsaved);
            return Err(crate::grpc::connections::connection_status(&error));
        }
        state.configuration = configuration;
        state.issue = None;
        Ok(())
    }

    pub(crate) async fn shutdown(&self) {
        if let Some(running) = self.state.lock().await.running.take() {
            running.stop().await;
            self.transport.note_lan_access(false).await;
        }
    }

    pub(crate) async fn status(&self) -> LanStatus {
        let state = self.state.lock().await;
        let configuration = &state.configuration;
        let enabled = state
            .running
            .as_ref()
            .is_some_and(|running| !running.server.is_finished());
        let ip_origins = if enabled {
            lan_hosts::lan_ip_origins(configuration.port)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        LanStatus {
            enabled,
            configured_enabled: configuration.enabled,
            port: configuration.port,
            ip_origins,
            issue: state.issue,
        }
    }

    pub(crate) async fn permits_origin(&self, origin: &ConnectionOrigin) -> bool {
        let status = self.status().await;
        status.enabled && status.ip_origins.contains(origin)
    }
}

impl RunningLan {
    async fn stop(mut self) {
        self.cancellation.cancel();
        if tokio::time::timeout(Duration::from_secs(3), &mut self.server)
            .await
            .is_err()
        {
            self.server.abort();
            let _ = (&mut self.server).await;
        }
    }
}

impl Drop for RunningLan {
    fn drop(&mut self) {
        self.cancellation.cancel();
        self.server.abort();
    }
}

/// `application` as the LAN listener at `port` serves it: [`admit_lan`] admits each request, then
/// [the LAN host check](lan_hosts::admit_lan_host).
fn behind_lan_admission(
    application: &Router,
    port: u16,
    cancellation: CancellationToken,
) -> Router {
    application
        .clone()
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(LanHosts::new(port)),
            lan_hosts::admit_lan_host,
        ))
        .layer(axum::middleware::from_fn_with_state(
            cancellation,
            admit_lan,
        ))
}

/// Refuses a request on the LAN listener from a peer outside private IPv4 networks and loopback,
/// and tells each request it passes on which client its pairing attempts count against.
async fn admit_lan(
    State(cancellation): State<CancellationToken>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let permitted =
        matches!(peer.ip(), std::net::IpAddr::V4(ip) if ip.is_private() || ip.is_loopback());
    if cancellation.is_cancelled() || !permitted {
        return tonic::Status::unavailable("LAN access is unavailable.").into_http();
    }
    request
        .extensions_mut()
        .insert(ListenerCancellation(cancellation));
    request
        .extensions_mut()
        .insert(PairingClient::from_device_address(peer.ip()));
    next.run(request).await
}
