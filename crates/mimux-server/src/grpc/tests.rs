use std::{error::Error, path::PathBuf, sync::Arc, time::Duration};

use mimux_wire::v1::{
    GetUploadFileConstraintsRequest, GetUploadFileConstraintsResponse,
    file_service_client::FileServiceClient,
};
use prost::Message as _;
use prost_types::FileDescriptorProto;
use tokio::{sync::oneshot, task::JoinHandle};
use tokio_stream::StreamExt as _;
use tonic::{Request, transport::Channel};
use tonic_health::{
    ServingStatus,
    pb::{HealthCheckRequest, health_client::HealthClient},
};
use tonic_reflection::pb::v1::{
    ServerReflectionRequest, ServerReflectionResponse,
    server_reflection_client::ServerReflectionClient, server_reflection_request::MessageRequest,
    server_reflection_response::MessageResponse,
};

use super::{GrpcApi, serve};
use crate::state::{AppState, ConfiguredProjectMuxClient, StreamState};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const FILE_SERVICE_NAME: &str = "mimux.v1.FileService";
const SERVICE_NAMES: [&str; 5] = [
    FILE_SERVICE_NAME,
    "mimux.v1.CommandPaletteService",
    "mimux.v1.ProfileService",
    "mimux.v1.ProjectService",
    "mimux.v1.TerminalSessionService",
];
const TEST_SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_millis(250);

struct TestServer {
    address: std::net::SocketAddr,
    channel: Channel,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<anyhow::Result<()>>,
    _data_home: tempfile::TempDir,
}

impl TestServer {
    async fn start() -> TestResult<Self> {
        let data_home = tempfile::tempdir()?;
        let database_path = mimux_infra::db::database_path_in(data_home.path());
        let migration_pool = mimux_infra::db::build_migration_pool(&database_path).await?;
        mimux_infra::db::migrate_database(&database_path, &migration_pool).await?;
        migration_pool.close().await;
        let pool = mimux_infra::db::build_runtime_pool(&database_path).await?;
        mimux_infra::db::check_database_ready(&pool).await?;
        let state = AppState::new(
            mimux_infra::SqliteStore::new(pool),
            StreamState::new(
                crate::build_picker_child("mimux-server", None),
                PathBuf::from("/"),
            ),
            ConfiguredProjectMuxClient::None(mimux_infra::hermetic::NullProjectMuxClient),
            Arc::new(mimux_infra::hermetic::NullTerminalClient),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let grpc_api = GrpcApi::build(state).await?;
        let (router, health) = grpc_api.into_parts();
        let (shutdown, shutdown_receiver) = oneshot::channel();
        let task = tokio::spawn(async move {
            serve(
                listener,
                router,
                health,
                async move {
                    let _ = shutdown_receiver.await;
                },
                TEST_SHUTDOWN_GRACE_PERIOD,
            )
            .await
        });
        let channel = tonic::transport::Endpoint::from_shared(format!("http://{address}"))?
            .connect()
            .await?;

        Ok(Self {
            address,
            channel,
            shutdown,
            task,
            _data_home: data_home,
        })
    }

    async fn stop(self) -> TestResult {
        self.shutdown
            .send(())
            .map_err(|()| "test server stopped before shutdown")?;
        self.task.await??;
        Ok(())
    }
}

#[tokio::test]
async fn serves_application_health_reflection_and_grpc_web() -> TestResult {
    let server = TestServer::start().await?;

    let response = FileServiceClient::new(server.channel.clone())
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await?
        .into_inner();
    assert!(!response.extensions_allowed.is_empty());
    assert!(response.size_bytes_max > 0);
    assert_health_serving(server.channel.clone()).await?;
    assert_reflection_describes_application_services(server.channel.clone()).await?;
    assert_grpc_web_file_constraints(server.address).await?;

    server.stop().await
}

async fn assert_grpc_web_file_constraints(address: std::net::SocketAddr) -> TestResult {
    let request = GetUploadFileConstraintsRequest {}.encode_to_vec();
    let mut body = Vec::with_capacity(request.len() + 5);
    body.push(0);
    body.extend(u32::try_from(request.len())?.to_be_bytes());
    body.extend(request);

    let response = reqwest::Client::new()
        .post(format!(
            "http://{address}/mimux.v1.FileService/GetUploadFileConstraints"
        ))
        .header("content-type", "application/grpc-web+proto")
        .header("accept", "application/grpc-web+proto")
        .header("x-grpc-web", "1")
        .body(body)
        .send()
        .await?;
    assert!(response.status().is_success());
    let body = response.bytes().await?;
    if body.len() < 5 || body[0] != 0 {
        return Err("gRPC-Web response omitted its data frame".into());
    }
    let message_len = usize::try_from(u32::from_be_bytes(body[1..5].try_into()?))?;
    let message_end = 5usize
        .checked_add(message_len)
        .ok_or("gRPC-Web response length overflowed")?;
    let message = body
        .get(5..message_end)
        .ok_or("gRPC-Web response data frame was truncated")?;
    let response = GetUploadFileConstraintsResponse::decode(message)?;
    assert!(!response.extensions_allowed.is_empty());
    assert!(response.size_bytes_max > 0);
    Ok(())
}

#[tokio::test]
async fn shutdown_reports_not_serving_and_stops_with_open_health_watches() -> TestResult {
    let server = TestServer::start().await?;
    let mut service_health = HealthClient::new(server.channel.clone())
        .watch(HealthCheckRequest {
            service: FILE_SERVICE_NAME.to_owned(),
        })
        .await?
        .into_inner();
    let mut server_health = HealthClient::new(server.channel.clone())
        .watch(HealthCheckRequest {
            service: String::new(),
        })
        .await?
        .into_inner();

    assert_health_update(&mut service_health, ServingStatus::Serving).await?;
    assert_health_update(&mut server_health, ServingStatus::Serving).await?;
    server
        .shutdown
        .send(())
        .map_err(|()| "test server stopped before shutdown")?;
    assert_health_update(&mut service_health, ServingStatus::NotServing).await?;
    assert_health_update(&mut server_health, ServingStatus::NotServing).await?;

    let server_result = tokio::time::timeout(Duration::from_secs(1), server.task)
        .await
        .map_err(|_| "test server exceeded its shutdown grace period")?;
    server_result??;
    Ok(())
}

async fn assert_health_serving(channel: Channel) -> TestResult {
    for service in std::iter::once("").chain(SERVICE_NAMES) {
        let response = HealthClient::new(channel.clone())
            .check(HealthCheckRequest {
                service: service.to_owned(),
            })
            .await?
            .into_inner();

        assert_eq!(response.status, ServingStatus::Serving as i32);
    }
    Ok(())
}

async fn assert_health_update(
    updates: &mut tonic::Streaming<tonic_health::pb::HealthCheckResponse>,
    expected: ServingStatus,
) -> TestResult {
    let response = tokio::time::timeout(Duration::from_secs(1), updates.message())
        .await
        .map_err(|_| "health update timed out")??
        .ok_or("health watch ended before the expected update")?;

    assert_eq!(response.status, expected as i32);
    Ok(())
}

async fn assert_reflection_describes_application_services(channel: Channel) -> TestResult {
    let requests = tokio_stream::iter([
        ServerReflectionRequest {
            host: String::new(),
            message_request: Some(MessageRequest::ListServices(String::new())),
        },
        ServerReflectionRequest {
            host: String::new(),
            message_request: Some(MessageRequest::FileContainingSymbol(
                FILE_SERVICE_NAME.to_owned(),
            )),
        },
    ]);
    let mut responses = ServerReflectionClient::new(channel)
        .server_reflection_info(Request::new(requests))
        .await?
        .into_inner();
    let services = match next_reflection_response(&mut responses).await? {
        Some(MessageResponse::ListServicesResponse(response)) => response.service,
        _ => return Err("reflection returned an unexpected response".into()),
    };
    for expected in SERVICE_NAMES {
        assert!(services.iter().any(|service| service.name == expected));
    }

    let encoded_descriptors = match next_reflection_response(&mut responses).await? {
        Some(MessageResponse::FileDescriptorResponse(response)) => response.file_descriptor_proto,
        _ => return Err("reflection returned an unexpected descriptor response".into()),
    };
    let descriptors = encoded_descriptors
        .iter()
        .map(|descriptor| FileDescriptorProto::decode(descriptor.as_slice()))
        .collect::<Result<Vec<_>, _>>()?;
    let service = descriptors
        .iter()
        .flat_map(|descriptor| &descriptor.service)
        .find(|service| service.name.as_deref() == Some("FileService"))
        .ok_or("reflected descriptors omitted FileService")?;
    assert_eq!(
        service
            .method
            .iter()
            .map(|method| method.name.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("GetFileListing"),
            Some("ReadFile"),
            Some("GetUploadFileConstraints"),
            Some("UploadFile"),
        ]
    );
    Ok(())
}

async fn next_reflection_response(
    responses: &mut tonic::Streaming<ServerReflectionResponse>,
) -> TestResult<Option<MessageResponse>> {
    Ok(responses
        .next()
        .await
        .ok_or("reflection stream returned no response")??
        .message_response)
}
