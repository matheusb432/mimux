use std::{
    fmt::Display,
    future::{Future, IntoFuture as _},
    time::Duration,
};

use anyhow::Context as _;
use axum::{
    BoxError, Router, error_handling::HandleErrorLayer, http::StatusCode, serve::ListenerExt as _,
};
use mimux_models::{ProfileId, UploadFileBytes};
use mimux_wire::{
    FILE_DESCRIPTOR_SET,
    pb::{
        ErrorDetail, ErrorReason, agent_service_server::AgentServiceServer,
        app_service_server::AppServiceServer, connection_service_server::ConnectionServiceServer,
        file_service_server::FileServiceServer, phone_card_service_server::PhoneCardServiceServer,
        profile_service_server::ProfileServiceServer,
        profile_terminal_tab_service_server::ProfileTerminalTabServiceServer,
        project_service_server::ProjectServiceServer,
        push_notification_service_server::PushNotificationServiceServer,
        resource_monitor_service_server::ResourceMonitorServiceServer,
        system_settings_service_server::SystemSettingsServiceServer,
        task_tracker_service_server::TaskTrackerServiceServer,
        terminal_action_service_server::TerminalActionServiceServer,
        terminal_session_service_server::TerminalSessionServiceServer,
        usage_service_server::UsageServiceServer, workspace_service_server::WorkspaceServiceServer,
    },
};
use prost::Message as _;
use tonic::{Code, Status, server::NamedService, service::LayerExt as _};
use tonic_health::server::HealthReporter;
use tower::ServiceBuilder;

use crate::state::AppState;

mod agents;
mod apps;
pub(crate) mod connections;
mod files;
mod host_forward;
mod phone_card;
pub(crate) mod profile_terminal_tabs;
mod profiles;
mod projects;
mod push_notifications;
mod resource_monitors;
pub(crate) mod system_settings;
mod task_tracker;
mod terminal_actions;
mod terminal_sessions;
mod unavailable_hosts;
mod usage;
mod workspace;

use agents::AgentApi;
use apps::AppApi;
use files::FileApi;
use phone_card::PhoneCardApi;
use profile_terminal_tabs::ProfileTerminalTabApi;
use profiles::ProfileApi;
use projects::ProjectApi;
use push_notifications::PushNotificationApi;
use resource_monitors::ResourceMonitorApi;
use system_settings::SystemSettingsApi;
use task_tracker::TaskTrackerApi;
use terminal_actions::TerminalActionApi;
use terminal_sessions::TerminalSessionApi;
use usage::UsageApi;

/// Each listener admits requests apart from the other, so the module clients on the local socket
/// leave the loopback listener's clients their own admission.
const MAX_CONCURRENT_REQUESTS: usize = 16;
/// The git module's streams outlive a request, as gtl's status watchers do, so its routes admit
/// requests apart from the application's.
const GIT_MODULE_CONCURRENT_REQUESTS_MAX: usize = 64;
/// The tasks module's own admission: pwf's MCP servers and change watchers hold long-lived streams.
const TASKS_MODULE_CONCURRENT_REQUESTS_MAX: usize = 64;
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const _: () = assert!(
    mimux_wire::client_events::CLIENT_EVENTS_REPORT_BYTES_MAX < MAX_REQUEST_MESSAGE_SIZE,
    "a full client event report must fit the request limit"
);
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const MAX_FILE_MESSAGE_SIZE: usize = UploadFileBytes::SIZE_BYTES_MAX + 1024 * 1024;

pub(crate) struct GrpcApi {
    /// What the loopback listener serves, behind its bearer authentication and with gRPC-Web.
    router: Router,
    /// What the local socket serves to this user's own clients.
    local_router: Router,
    health_reporter: HealthReporter,
    state: AppState,
    /// The services of the modules that started beside the application.
    module_services: Vec<&'static str>,
}

impl GrpcApi {
    /// Builds same-origin native gRPC and gRPC-Web routes for the loopback listener and native
    /// gRPC routes for the local socket, with each module's that started.
    pub(crate) async fn build(
        state: AppState,
        modules: crate::process_root::ModuleRoutes,
    ) -> anyhow::Result<Self> {
        let workspace_state = state.clone();
        let agent_server = AgentServiceServer::new(AgentApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let app_server = AppServiceServer::new(AppApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let file_server = FileServiceServer::new(FileApi::new(state.clone()))
            .max_decoding_message_size(MAX_FILE_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_FILE_MESSAGE_SIZE);
        let command_palette_server =
            TerminalActionServiceServer::new(TerminalActionApi::new(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let phone_card_server = phone_card_server(state.clone());
        let profile_server = ProfileServiceServer::new(ProfileApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let profile_terminal_tab_server =
            ProfileTerminalTabServiceServer::new(ProfileTerminalTabApi::new(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let project_server = ProjectServiceServer::new(ProjectApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let push_notification_server =
            PushNotificationServiceServer::new(PushNotificationApi::new(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let resource_monitor_server =
            ResourceMonitorServiceServer::new(ResourceMonitorApi::new(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let system_settings_server =
            SystemSettingsServiceServer::new(SystemSettingsApi::new(state.clone()))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let task_tracker_server = TaskTrackerServiceServer::new(TaskTrackerApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let usage_server = UsageServiceServer::new(UsageApi::new(state.clone()))
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let terminal_session_server =
            TerminalSessionServiceServer::new(TerminalSessionApi::new(state))
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);

        let (health_reporter, health_server) = tonic_health::server::health_reporter();
        report_serving(&health_reporter).await;
        let health_server = health_server
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let reflection_server = reflection_builder(modules.git.is_some(), modules.tasks.is_some())
            .build_v1()
            .context("building the gRPC reflection service")?
            .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);

        let services =
            tonic::service::Routes::new(tonic_web::GrpcWebLayer::new().named_layer(file_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(agent_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(app_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(command_palette_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(phone_card_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(profile_server))
                .add_service(
                    tonic_web::GrpcWebLayer::new().named_layer(profile_terminal_tab_server),
                )
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(project_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(push_notification_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(resource_monitor_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(system_settings_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(task_tracker_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(terminal_session_server))
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(usage_server));
        let router = admitted(
            services
                .clone()
                .add_service(tonic_web::GrpcWebLayer::new().named_layer(health_server.clone()))
                .add_service(reflection_server.clone()),
            MAX_CONCURRENT_REQUESTS,
        );
        let local_services = services.add_service(reflection_server);
        // pwf's clients refuse an answer without pwf's release, its health answers included.
        let local_services = if modules.tasks.is_some() {
            local_services.add_service(pwf_server::ReleaseService::new(health_server))
        } else {
            local_services.add_service(health_server)
        };
        let local_router = admitted(local_services, MAX_CONCURRENT_REQUESTS);

        let mut api = Self {
            router,
            local_router,
            health_reporter,
            state: workspace_state,
            module_services: Vec::new(),
        };
        api.add_modules(modules).await;
        Ok(api)
    }

    async fn add_modules(&mut self, modules: crate::process_root::ModuleRoutes) {
        if let Some(routes) = modules.git {
            self.add_module(
                routes,
                &gtl_server::SERVICE_NAMES,
                GIT_MODULE_CONCURRENT_REQUESTS_MAX,
            )
            .await;
        }
        if let Some(routes) = modules.tasks {
            self.add_module(
                routes,
                &pwf_server::SERVICE_NAMES,
                TASKS_MODULE_CONCURRENT_REQUESTS_MAX,
            )
            .await;
        }
    }

    /// Reports a module's services as serving and serves them with gRPC-Web, admitted apart from
    /// the application's.
    async fn add_module(
        &mut self,
        routes: tonic::service::Routes,
        service_names: &[&'static str],
        concurrent_requests_max: usize,
    ) {
        for service_name in service_names {
            self.health_reporter
                .set_service_status(service_name, tonic_health::ServingStatus::Serving)
                .await;
        }
        let loopback =
            admitted(routes.clone(), concurrent_requests_max).layer(tonic_web::GrpcWebLayer::new());
        self.router = std::mem::take(&mut self.router).merge(loopback);
        self.local_router =
            std::mem::take(&mut self.local_router).merge(admitted(routes, concurrent_requests_max));
        self.module_services.extend_from_slice(service_names);
    }

    pub(crate) fn with_connections(
        mut self,
        security: crate::connections::ConnectionSecurity,
        lan: std::sync::Arc<crate::connections::lan::LanRuntime>,
        transport: std::sync::Arc<crate::webtransport::TransportRuntime>,
        local_machine: mimux_models::MachineName,
    ) -> Self {
        let workspace = WorkspaceServiceServer::new(workspace::WorkspaceApi::new(
            self.state.clone(),
            security.clone(),
        ))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let workspace =
            tonic::service::Routes::new(tonic_web::GrpcWebLayer::new().named_layer(workspace))
                .into_axum_router()
                .reset_fallback();
        self.router = self.router.merge(workspace.clone());
        self.local_router = self.local_router.merge(workspace);
        let service = ConnectionServiceServer::new(connections::ConnectionApi {
            security,
            lan,
            tailscale_serve: crate::tailscale_serve::TailscaleServe::new(
                self.state.workspace.clone(),
                transport.clone(),
            ),
            transport,
            local_machine,
            workspace: self.state.workspace.clone(),
            remote_hosts: self.state.remote_hosts.clone(),
            sleep_holds: self.state.sleep_holds.clone(),
            wake_relay_certificates: self.state.wake_relay_certificates.clone(),
        })
        .max_decoding_message_size(4096)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let connections =
            tonic::service::Routes::new(tonic_web::GrpcWebLayer::new().named_layer(service))
                .into_axum_router()
                .reset_fallback();
        self.router = self.router.merge(connections.clone());
        self.local_router = self.local_router.merge(connections);
        self
    }

    /// The loopback listener's router, the local socket's, and the health both report through.
    pub(crate) fn into_parts(self) -> (Router, Router, GrpcHealth) {
        (
            // The default predicate compresses browser gRPC-Web bodies and leaves native gRPC
            // framing alone.
            self.router
                .layer(tower_http::compression::CompressionLayer::new()),
            // The socket's file permissions admit only this user, whose requests act as the host.
            self.local_router
                .layer(axum::Extension(crate::connections::ConnectionAccess::host())),
            GrpcHealth {
                reporter: self.health_reporter,
                module_services: self.module_services,
            },
        )
    }
}

#[derive(Clone)]
pub(crate) struct GrpcHealth {
    reporter: HealthReporter,
    module_services: Vec<&'static str>,
}

impl GrpcHealth {
    pub(crate) async fn mark_not_serving(&self) {
        for service_name in APPLICATION_SERVICE_NAMES
            .iter()
            .chain(&self.module_services)
        {
            self.reporter
                .set_service_status(service_name, tonic_health::ServingStatus::NotServing)
                .await;
        }
        self.reporter
            .set_service_status("", tonic_health::ServingStatus::NotServing)
            .await;
    }
}

/// Routes `routes` with at most `concurrent_requests_max` requests at once, shedding the rest as
/// unavailable.
fn admitted(routes: tonic::service::Routes, concurrent_requests_max: usize) -> Router {
    routes.into_axum_router().reset_fallback().layer(
        ServiceBuilder::new()
            .layer(HandleErrorLayer::new(|_: BoxError| async {
                StatusCode::SERVICE_UNAVAILABLE
            }))
            .load_shed()
            .concurrency_limit(concurrent_requests_max),
    )
}

/// Reflection over the application's services, and each module's that started.
fn reflection_builder(
    git_module: bool,
    tasks_module: bool,
) -> tonic_reflection::server::Builder<'static> {
    let mut builder = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(FILE_DESCRIPTOR_SET)
        .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET);
    if git_module {
        builder = builder.register_encoded_file_descriptor_set(gtl_wire::FILE_DESCRIPTOR_SET);
    }
    if tasks_module {
        builder = builder.register_encoded_file_descriptor_set(pwf_wire::FILE_DESCRIPTOR_SET);
    }
    builder
}

fn phone_card_server(state: AppState) -> PhoneCardServiceServer<PhoneCardApi> {
    PhoneCardServiceServer::new(PhoneCardApi::new(state))
        .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
        .max_encoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
}

/// The application's services, which health reports beside those of the modules that started.
const APPLICATION_SERVICE_NAMES: [&str; 16] = [
    <AgentServiceServer<AgentApi> as NamedService>::NAME,
    <AppServiceServer<AppApi> as NamedService>::NAME,
    <ConnectionServiceServer<connections::ConnectionApi> as NamedService>::NAME,
    <FileServiceServer<FileApi> as NamedService>::NAME,
    <PhoneCardServiceServer<PhoneCardApi> as NamedService>::NAME,
    <ProfileServiceServer<ProfileApi> as NamedService>::NAME,
    <ProfileTerminalTabServiceServer<ProfileTerminalTabApi> as NamedService>::NAME,
    <ProjectServiceServer<ProjectApi> as NamedService>::NAME,
    <PushNotificationServiceServer<PushNotificationApi> as NamedService>::NAME,
    <ResourceMonitorServiceServer<ResourceMonitorApi> as NamedService>::NAME,
    <SystemSettingsServiceServer<SystemSettingsApi> as NamedService>::NAME,
    <TaskTrackerServiceServer<TaskTrackerApi> as NamedService>::NAME,
    <TerminalActionServiceServer<TerminalActionApi> as NamedService>::NAME,
    <TerminalSessionServiceServer<TerminalSessionApi> as NamedService>::NAME,
    <UsageServiceServer<UsageApi> as NamedService>::NAME,
    <WorkspaceServiceServer<workspace::WorkspaceApi> as NamedService>::NAME,
];

/// Reports the server and every application service as serving.
async fn report_serving(reporter: &HealthReporter) {
    for service_name in APPLICATION_SERVICE_NAMES {
        reporter
            .set_service_status(service_name, tonic_health::ServingStatus::Serving)
            .await;
    }
    reporter
        .set_service_status("", tonic_health::ServingStatus::Serving)
        .await;
}

/// Refuses a request that a paired device's credential made rather than this computer's own,
/// saying `denial`.
pub(super) fn require_host<T>(
    request: &tonic::Request<T>,
    denial: &'static str,
) -> Result<(), Status> {
    match request
        .extensions()
        .get::<crate::connections::ConnectionAccess>()
    {
        Some(access) if access.device.is_none() => Ok(()),
        _ => Err(Status::permission_denied(denial)),
    }
}

pub(super) fn error_detail(reason: ErrorReason) -> ErrorDetail {
    ErrorDetail {
        reason: reason.into(),
        ..Default::default()
    }
}

pub(super) fn status(code: Code, message: &'static str, detail: impl Into<ErrorDetail>) -> Status {
    let detail = detail.into();
    Status::with_details(code, message, detail.encode_to_vec().into())
}

/// Refuses a request on a configured host the monitor holds as not answering, naming it.
pub(super) fn host_unavailable_status(unavailable: mimux_models::RemoteHostUnavailable) -> Status {
    host_unavailable_status_with(unavailable, ErrorDetail::default())
}

/// Refuses a request as [`host_unavailable_status`] does, with `detail`'s other fields.
pub(super) fn host_unavailable_status_with(
    unavailable: mimux_models::RemoteHostUnavailable,
    detail: ErrorDetail,
) -> Status {
    let message = format!("{} is not answering", unavailable.host());
    let detail = ErrorDetail {
        reason: ErrorReason::HostUnavailable.into(),
        host_unavailable: Some(unavailable.into()),
        ..detail
    };
    Status::with_details(Code::Unavailable, message, detail.encode_to_vec().into())
}

/// Logs `error` in its alternate form, which for an `anyhow::Error` or an [`ErrorChain`] names
/// every cause beneath it, and answers with `message` and `detail`.
pub(super) fn logged_status(
    context: &str,
    error: &impl Display,
    code: Code,
    message: &'static str,
    detail: ErrorDetail,
) -> Status {
    tracing::warn!(context, error = %format_args!("{error:#}"), "gRPC request failed");
    status(code, message, detail)
}

/// Bounds the causes an [`ErrorChain`] follows, which no error nests this deep.
const ERROR_CHAIN_CAUSES_MAX: usize = 16;

/// Shows an error with every cause beneath it, such as a multiplexer's refusal under a failed
/// creation, as `anyhow` shows its chain.
pub(super) struct ErrorChain<'error>(pub &'error (dyn std::error::Error + 'static));

impl Display for ErrorChain<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut causes = std::iter::successors(Some(self.0), |error| error.source())
            .take(ERROR_CHAIN_CAUSES_MAX);
        if let Some(error) = causes.next() {
            write!(formatter, "{error}")?;
        }
        causes.try_for_each(|cause| write!(formatter, ": {cause}"))
    }
}

/// Refuses creating a project's session on `machine`, which has no checkout of the project at
/// its catalog `directory`.
pub(super) fn project_checkout_missing_status(
    project_id: mimux_models::ProjectId,
    directory: &mimux_models::ProjectPath,
    machine: &mimux_models::RemoteHost,
) -> Status {
    let message = format!("project {project_id} has no checkout at {directory} on {machine}");
    let detail = ErrorDetail {
        project_id: Some(project_id.into_inner()),
        path: Some(directory.to_string()),
        host: Some(machine.to_string()),
        ..error_detail(ErrorReason::ProjectCheckoutMissing)
    };
    Status::with_details(
        Code::FailedPrecondition,
        message,
        detail.encode_to_vec().into(),
    )
}

pub(super) async fn acquire_database_connection(
    database: &sqlx::SqlitePool,
) -> Result<sqlx::pool::PoolConnection<sqlx::Sqlite>, Status> {
    database.acquire().await.map_err(|error| {
        logged_status(
            "acquiring application database connection failed",
            &error,
            Code::Internal,
            "application database is unavailable",
            error_detail(ErrorReason::Unexpected),
        )
    })
}

pub(super) fn invalid_argument(field: &'static str) -> Status {
    let message = match field {
        "profile_id" => "profile ID is invalid",
        "profile_name" | "changes.name" | "preconditions.name" => "profile name is invalid",
        "project_id" => "project ID is invalid",
        "project_ids" => "project IDs are invalid",
        "adjacent_project_id" => "adjacent project ID is invalid",
        "direction" => "project move direction is invalid",
        "file_filter" => "profile file filter is invalid",
        "icon" => "project icon is invalid",
        "color_override" => "project color override is invalid",
        "file_ignore_mode" => "project file ignore mode is invalid",
        "changes" => "project update selects no valid changes",
        "push_notifications" => "project push notification setting is invalid",
        "session_name" => "terminal session name is invalid",
        "session_names" => "terminal session names are invalid",
        "terminal_shell_lifecycle" => "terminal shell lifecycle is invalid",
        "terminal_action_id" => "terminal action ID is invalid",
        "acknowledged_warnings" => "acknowledged project update warnings are invalid",
        "endpoint" => "push subscription endpoint is invalid",
        "app_origin" => "push subscription app origin is invalid",
        "p256dh" | "auth" => "push subscription keys are invalid",
        "app_id" => "app ID is invalid",
        "link" => "app link is invalid",
        "page_token" => "page token is invalid",
        "page_size" => "page size is invalid",
        "events" => "client event report is invalid",
        "device_id" => "device ID is invalid",
        "thread" | "conversation_id" => "agent thread is invalid",
        "monitor_id" => "resource monitor ID is invalid",
        "label" => "resource monitor label is invalid",
        "top_count" => "report top count is invalid",
        "shorthand" => "task shorthand is blank, too long, or holds a NUL character",
        "request_id" => "request ID is invalid",
        _ => "request field is invalid",
    };
    status(
        Code::InvalidArgument,
        message,
        error_detail(ErrorReason::InvalidArgument),
    )
}

pub(super) fn decode_profile_id(value: i64) -> Result<ProfileId, Status> {
    ProfileId::try_new(value).map_err(|_| invalid_argument("profile_id"))
}

pub(super) fn profile_not_found(profile_id: ProfileId) -> Status {
    status(
        Code::NotFound,
        "profile was not found",
        ErrorDetail {
            profile_id: Some(*profile_id.as_ref()),
            ..error_detail(ErrorReason::ProfileNotFound)
        },
    )
}

/// Serves the complete Axum application and bounds shutdown after gRPC health drains begin.
pub(crate) async fn serve(
    listener: tokio::net::TcpListener,
    application: Router,
    health: GrpcHealth,
    shutdown: impl Future<Output = ()> + Send + 'static,
    shutdown_grace_period: Duration,
) -> anyhow::Result<()> {
    let local_address = listener
        .local_addr()
        .context("reading the server listen address")?;
    anyhow::ensure!(
        crate::is_loopback(local_address.ip()),
        "server listener must use a loopback address"
    );
    let listener = listener.tap_io(|tcp_stream| {
        if let Err(error) = tcp_stream.set_nodelay(true) {
            tracing::warn!(%error, "failed to set TCP_NODELAY on an incoming connection");
        }
    });
    let (shutdown_started_sender, shutdown_started_receiver) = tokio::sync::oneshot::channel();
    let graceful_shutdown = async move {
        shutdown.await;
        health.mark_not_serving().await;
        let _ = shutdown_started_sender.send(());
    };
    let server = axum::serve(listener, application)
        .with_graceful_shutdown(graceful_shutdown)
        .into_future();
    tokio::pin!(server);

    let result = tokio::select! {
        result = &mut server => result,
        _ = shutdown_started_receiver => {
            let Ok(result) = tokio::time::timeout(shutdown_grace_period, &mut server).await else {
                return Ok(());
            };
            result
        }
    };

    result.context("server failure")
}

#[cfg(test)]
mod tests;
