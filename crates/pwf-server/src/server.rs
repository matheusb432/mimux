//! Serves the tasks module's services: as routes for mimux-server's listener, and on pwf's local
//! socket with health and reflection for pwf's own clients.

use std::{future::Future, time::Duration};

use anyhow::Context as _;
use mimux_local_transport::LocalListener;
use pwf_wire::{FILE_DESCRIPTOR_SET, pb};
use tonic::{server::NamedService, transport::Server};
use tower_http::{
    LatencyUnit,
    trace::{DefaultMakeSpan, DefaultOnEos, DefaultOnFailure, DefaultOnResponse, TraceLayer},
};

use crate::{
    AppState,
    release::ReleaseService,
    services::{
        NoteGrpcService, ProjectGrpcService, SessionGrpcService, SettingsGrpcService,
        TaskGroupGrpcService, TaskGrpcService,
    },
};

const MAX_CONCURRENT_REQUESTS_PER_CONNECTION: usize = 16;
const MAX_REQUEST_DURATION: Duration = Duration::from_mins(30);
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
/// The gRPC services the module serves, without health and reflection.
pub const SERVICE_NAMES: [&str; 6] = [
    pb::project_service_server::ProjectServiceServer::<ProjectGrpcService>::NAME,
    pb::note_service_server::NoteServiceServer::<NoteGrpcService>::NAME,
    pb::task_service_server::TaskServiceServer::<TaskGrpcService>::NAME,
    pb::task_group_service_server::TaskGroupServiceServer::<TaskGroupGrpcService>::NAME,
    pb::session_service_server::SessionServiceServer::<SessionGrpcService>::NAME,
    pb::settings_service_server::SettingsServiceServer::<SettingsGrpcService>::NAME,
];

macro_rules! released_service {
    ($service:expr) => {
        ReleaseService::new(
            $service
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
        )
    };
}

/// The module's services with their message limits and pwf's release check.
pub(crate) fn application_routes(state: &AppState) -> tonic::service::Routes {
    tonic::service::Routes::new(released_service!(
        pb::project_service_server::ProjectServiceServer::new(ProjectGrpcService::new(
            state.clone()
        ))
    ))
    .add_service(released_service!(
        pb::note_service_server::NoteServiceServer::new(NoteGrpcService::new(state.clone()))
    ))
    .add_service(released_service!(
        pb::task_service_server::TaskServiceServer::new(TaskGrpcService::new(state.clone()))
    ))
    .add_service(released_service!(
        pb::task_group_service_server::TaskGroupServiceServer::new(TaskGroupGrpcService::new(
            state.clone()
        ))
    ))
    .add_service(released_service!(
        pb::session_service_server::SessionServiceServer::new(SessionGrpcService::new(
            state.clone()
        ))
    ))
    .add_service(released_service!(
        pb::settings_service_server::SettingsServiceServer::new(SettingsGrpcService::new(
            state.clone()
        ))
    ))
}

fn grpc_trace_layer() -> TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::GrpcErrorsAsFailures>,
    DefaultMakeSpan,
    (),
    DefaultOnResponse,
    (),
    DefaultOnEos,
    DefaultOnFailure,
> {
    TraceLayer::new_for_grpc()
        .make_span_with(
            DefaultMakeSpan::new()
                .level(tracing::Level::DEBUG)
                .include_headers(false),
        )
        .on_request(())
        .on_response(
            DefaultOnResponse::new()
                .level(tracing::Level::DEBUG)
                .latency_unit(LatencyUnit::Micros)
                .include_headers(false),
        )
        .on_body_chunk(())
        .on_eos(
            DefaultOnEos::new()
                .level(tracing::Level::DEBUG)
                .latency_unit(LatencyUnit::Micros),
        )
        .on_failure(
            DefaultOnFailure::new()
                .level(tracing::Level::WARN)
                .latency_unit(LatencyUnit::Micros),
        )
}

/// Where a module served by [`serve`] stands, which tests and supervisors observe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerState {
    Serving,
    NotServing,
    Stopped,
}

/// Optional lifecycle observation for real-server tests.
#[derive(Debug, Clone, Default)]
pub struct ServerLifecycle {
    sender: Option<tokio::sync::watch::Sender<ServerState>>,
}

impl ServerLifecycle {
    #[must_use]
    pub fn channel() -> (Self, tokio::sync::watch::Receiver<ServerState>) {
        let (sender, receiver) = tokio::sync::watch::channel(ServerState::Stopped);
        (
            Self {
                sender: Some(sender),
            },
            receiver,
        )
    }

    fn publish(&self, state: ServerState) {
        if let Some(sender) = &self.sender {
            sender.send_replace(state);
        }
    }
}

/// Runs a module on `state` alone, its workers and pwf's local socket, until `shutdown`
/// completes, as the module's tests do; mimux-server composes [`crate::TasksModule`] instead.
///
/// # Errors
///
/// Returns an error when the gRPC server fails.
pub async fn serve_alone(
    listener: LocalListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
    shutdown_grace_period: Duration,
    state: AppState,
    lifecycle: ServerLifecycle,
) -> anyhow::Result<()> {
    let module = crate::TasksModule::from_state(
        state.clone(),
        pwf_infra::database::legacy_import::LegacyImport::Absent,
    );
    let streams = LongLivedStreams::from_state(&state);
    let shutdown_lifecycle = lifecycle.clone();
    lifecycle.publish(ServerState::Serving);
    let result = serve(
        listener,
        async move {
            shutdown.await;
            streams.close();
            shutdown_lifecycle.publish(ServerState::NotServing);
        },
        shutdown_grace_period,
        state,
    )
    .await;
    module.stop().await;
    lifecycle.publish(ServerState::Stopped);
    result
}

/// Serves the module's services with health and reflection on pwf's local socket until
/// `shutdown` completes, then drains them within `shutdown_grace_period`.
pub(crate) async fn serve(
    listener: LocalListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
    shutdown_grace_period: Duration,
    state: AppState,
) -> anyhow::Result<()> {
    let (incoming, _ownership) = listener.into_parts();
    let (health_reporter, health_server) = tonic_health::server::health_reporter();
    publish_health(&health_reporter, tonic_health::ServingStatus::Serving).await;
    let health_server = health_server
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
    let reflection_server = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(FILE_DESCRIPTOR_SET)
        .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET)
        .build_v1()
        .context("building the gRPC reflection service")?
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);

    let confirmation_streams = state.confirmation_streams.clone();
    let (shutdown_started_sender, shutdown_started_receiver) = tokio::sync::oneshot::channel();
    let shutdown = async move {
        shutdown.await;
        publish_health(&health_reporter, tonic_health::ServingStatus::NotServing).await;
        let _ = shutdown_started_sender.send(());
    };
    let grpc_server = Server::builder()
        .layer(grpc_trace_layer())
        .layer(crate::release::ReleaseLayer)
        .concurrency_limit_per_connection(MAX_CONCURRENT_REQUESTS_PER_CONNECTION)
        .load_shed(true)
        .timeout(MAX_REQUEST_DURATION)
        .add_routes(application_routes(&state))
        .add_service(health_server)
        .add_service(reflection_server)
        .serve_with_incoming_shutdown(incoming, shutdown);
    drain(
        grpc_server,
        shutdown_started_receiver,
        shutdown_grace_period,
        &confirmation_streams,
    )
    .await
    .context("gRPC server failure")
}

/// Waits for the gRPC server to stop, and then for the confirmation streams' tasks, with one grace
/// period for both once shutdown starts.
async fn drain<Failure>(
    grpc_server: impl Future<Output = Result<(), Failure>>,
    shutdown_started: tokio::sync::oneshot::Receiver<()>,
    shutdown_grace_period: Duration,
    confirmation_streams: &crate::services::ConfirmationStreams,
) -> Result<(), Failure> {
    tokio::pin!(grpc_server);
    let (result, deadline) = tokio::select! {
        result = &mut grpc_server => (result, tokio::time::Instant::now() + shutdown_grace_period),
        _ = shutdown_started => {
            let deadline = tokio::time::Instant::now() + shutdown_grace_period;
            let result = tokio::time::timeout_at(deadline, &mut grpc_server)
                .await
                .unwrap_or_else(|_| {
                    tracing::warn!(
                        shutdown_grace_period = ?shutdown_grace_period,
                        "gRPC connections exceeded the shutdown grace period"
                    );
                    Ok(())
                });
            (result, deadline)
        }
    };
    confirmation_streams.close();
    if tokio::time::timeout_at(deadline, confirmation_streams.finished())
        .await
        .is_err()
    {
        tracing::warn!(
            shutdown_grace_period = ?shutdown_grace_period,
            "confirmation stream tasks exceeded the shutdown grace period"
        );
    }
    result
}

/// Owners of streams that stay open until the module ends them at shutdown.
#[derive(Clone)]
pub(crate) struct LongLivedStreams {
    confirmations: crate::services::ConfirmationStreams,
    task_changes: crate::task_changes::TaskChangeHub,
    task_claims: std::sync::Arc<pwf_application::task::task_claims::TaskClaims>,
}

impl LongLivedStreams {
    pub(crate) fn from_state(state: &AppState) -> Self {
        Self {
            confirmations: state.confirmation_streams.clone(),
            task_changes: state.task_change_hub.clone(),
            task_claims: state.task_claims.clone(),
        }
    }

    pub(crate) fn close(&self) {
        self.confirmations.close();
        self.task_changes.close();
        self.task_claims.stop();
    }
}

/// The module's schedules, which stop with it.
pub(crate) struct BackgroundWorkers {
    shutdown: tokio::sync::watch::Sender<bool>,
    snapshots: tokio::task::JoinHandle<()>,
    task_files: tokio::task::JoinHandle<()>,
    catalogue: tokio::task::JoinHandle<()>,
}

impl BackgroundWorkers {
    pub(crate) fn spawn(state: AppState) -> Self {
        let (shutdown, receiver) = tokio::sync::watch::channel(false);
        let task_files = tokio::spawn(crate::task_file_changes::run(
            state.clone(),
            crate::task_file_changes::RESYNC_INTERVAL,
            shutdown.subscribe(),
        ));
        let catalogue = tokio::spawn(follow_catalogue(state.clone(), shutdown.subscribe()));
        let snapshots = tokio::spawn(crate::project_snapshots::run(
            state,
            crate::project_snapshots::REFRESH_INTERVAL,
            receiver,
        ));
        Self {
            shutdown,
            snapshots,
            task_files,
            catalogue,
        }
    }

    pub(crate) async fn stop(self) {
        self.shutdown.send_replace(true);
        if let Err(error) = self.snapshots.await {
            tracing::error!(%error, "joining project snapshot worker during shutdown");
        }
        if let Err(error) = self.task_files.await {
            tracing::error!(%error, "joining task-file change worker during shutdown");
        }
        if let Err(error) = self.catalogue.await {
            tracing::error!(%error, "joining project catalogue follower during shutdown");
        }
    }
}

/// Rereads the task directories after each change to the project catalogue, such as a project
/// paused or moved through mimux, so the task-file worker watches the projects pwf shows.
async fn follow_catalogue(state: AppState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let mut changes = state.projects.catalogue().changes_subscribe();
    loop {
        tokio::select! {
            received = changes.changed() => {
                if received.is_err() {
                    return;
                }
                state.task_directories_changed.notify_one();
            }
            _ = shutdown.wait_for(|stopping| *stopping) => return,
        }
    }
}

async fn publish_health(
    reporter: &tonic_health::server::HealthReporter,
    status: tonic_health::ServingStatus,
) {
    for service_name in SERVICE_NAMES {
        reporter.set_service_status(service_name, status).await;
    }
    reporter.set_service_status("", status).await;
}
