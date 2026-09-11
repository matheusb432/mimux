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
use mimux_infra::connections::lan_addresses;
use mimux_models::connections::{ConnectionOrigin, LanConfiguration};
use mimux_wire::pb;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use super::ListenerCancellation;

pub(crate) struct LanRuntime {
    database: sqlx::SqlitePool,
    application: OnceLock<Weak<Router>>,
    state: Mutex<LanState>,
}

struct LanState {
    configuration: LanConfiguration,
    running: Option<RunningLan>,
    error: Option<String>,
}

struct RunningLan {
    cancellation: CancellationToken,
    server: tokio::task::JoinHandle<()>,
}

impl LanRuntime {
    pub(crate) async fn new(database: sqlx::SqlitePool) -> anyhow::Result<Arc<Self>> {
        let configuration = get_lan_configuration::execute(&database).await?;
        Ok(Arc::new(Self {
            database,
            application: OnceLock::new(),
            state: Mutex::new(LanState {
                configuration,
                running: None,
                error: None,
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
        if state.running.is_some() {
            return if port.is_none_or(|port| port == state.configuration.port) {
                Ok(())
            } else {
                Err(tonic::Status::failed_precondition(
                    "Disable LAN access before changing its port.",
                ))
            };
        }
        let application = self
            .application
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| tonic::Status::unavailable("Connection setup is starting."))?;
        let port = port.unwrap_or(state.configuration.port);
        let listener =
            match tokio::net::TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await {
                Ok(listener) => listener,
                Err(error) => {
                    tracing::warn!(%error, port, "binding LAN listener failed");
                    let message =
                        format!("LAN port {port} is unavailable. Choose another port and retry.");
                    state.error = Some(message.clone());
                    return Err(tonic::Status::unavailable(message));
                }
            };
        let port = listener
            .local_addr()
            .map_err(|_| tonic::Status::internal("The LAN listener address is unavailable."))?
            .port();
        let mut configuration = state.configuration.clone();
        configuration.enabled = true;
        configuration.port = port;
        save_lan_configuration::execute(configuration.clone(), &self.database)
            .await
            .map_err(|error| crate::grpc::connections::connection_status(&error))?;
        let cancellation = CancellationToken::new();
        let router = (*application)
            .clone()
            .layer(axum::middleware::from_fn_with_state(
                cancellation.clone(),
                admit_lan,
            ));
        let stopping = cancellation.clone();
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
        });
        state.configuration = configuration;
        state.running = Some(RunningLan {
            cancellation,
            server,
        });
        state.error = None;
        Ok(())
    }

    pub(crate) async fn disable(&self) -> Result<(), tonic::Status> {
        let mut state = self.state.lock().await;
        if let Some(running) = state.running.take() {
            running.stop().await;
        }
        let mut configuration = state.configuration.clone();
        configuration.enabled = false;
        if let Err(error) =
            save_lan_configuration::execute(configuration.clone(), &self.database).await
        {
            state.error = Some(
                "LAN stopped, but its restart setting could not be saved. Retry disabling LAN."
                    .to_owned(),
            );
            return Err(crate::grpc::connections::connection_status(&error));
        }
        state.configuration = configuration;
        state.error = None;
        Ok(())
    }

    pub(crate) async fn shutdown(&self) {
        if let Some(running) = self.state.lock().await.running.take() {
            running.stop().await;
        }
    }

    pub(crate) async fn status(&self) -> pb::LanAccess {
        let state = self.state.lock().await;
        let configuration = &state.configuration;
        let mut response = pb::LanAccess {
            enabled: state
                .running
                .as_ref()
                .is_some_and(|running| !running.server.is_finished()),
            configured_enabled: configuration.enabled,
            port: u32::from(configuration.port),
            error: state.error.clone(),
            ..Default::default()
        };
        if response.enabled {
            response.ip_origins = lan_addresses::addresses()
                .unwrap_or_default()
                .into_iter()
                .map(|ip| format!("http://{ip}:{}", configuration.port))
                .collect();
        }
        response
    }

    pub(crate) async fn permits_origin(&self, origin: &ConnectionOrigin) -> bool {
        let status = self.status().await;
        status.enabled
            && status
                .ip_origins
                .iter()
                .any(|candidate| candidate == origin.as_str())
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
    next.run(request).await
}
