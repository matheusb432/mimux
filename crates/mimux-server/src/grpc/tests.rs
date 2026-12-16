use std::{error::Error, path::PathBuf, sync::Arc, time::Duration};

use mimux_models::phone_card::{PhoneCardBudget, PhoneCardState};
use mimux_wire::pb::{
    AddProfileProjectsRequest, CloseProfileTerminalTabsRequest, CreateProfileRequest,
    CreateProjectRequest, DisableAutostartRequest, EnableAutostartRequest, ErrorDetail,
    ErrorReason, FileIconTheme, GetPhoneCardRequest, GetSystemSettingsRequest,
    GetUploadFileConstraintsRequest, GetUploadFileConstraintsResponse, HostSessionName,
    MoveProfileProjectRequest, OpenProfileTerminalTabRequest, ProjectMoveDirection,
    ReorderProjectTerminalTabsRequest, SetFileIconThemeRequest, SetTerminalTabTitleModeRequest,
    TerminalTabTitleMode, TurnOffPhoneCardRequest, TurnOnPhoneCardRequest,
    WatchProfileTerminalTabsRequest, file_service_client::FileServiceClient,
    phone_card_service_client::PhoneCardServiceClient,
    profile_service_client::ProfileServiceClient,
    profile_terminal_tab_service_client::ProfileTerminalTabServiceClient,
    project_service_client::ProjectServiceClient,
    system_settings_service_client::SystemSettingsServiceClient,
};
use prost::Message as _;
use prost_types::FileDescriptorProto;
use tokio::{sync::oneshot, task::JoinHandle};
use tokio_stream::StreamExt as _;
use tonic::{Code, Request, transport::Channel};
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
use crate::{
    phone_card::stand_in::{self, StandInAgents, StandInPublisher},
    state::{AppState, ConfiguredAutostartManager, StreamState},
};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const FILE_SERVICE_NAME: &str = "mimux.v1.FileService";
const SERVICE_NAMES: &[&str] = &[
    FILE_SERVICE_NAME,
    "mimux.v1.AppService",
    "mimux.v1.TerminalActionService",
    "mimux.v1.ConnectionService",
    "mimux.v1.PushNotificationService",
    "mimux.v1.ResourceMonitorService",
    "mimux.v1.PhoneCardService",
    "mimux.v1.ProfileService",
    "mimux.v1.ProfileTerminalTabService",
    "mimux.v1.ProjectService",
    "mimux.v1.SystemSettingsService",
    "mimux.v1.TaskTrackerService",
    "mimux.v1.TerminalSessionService",
    "mimux.v1.AgentService",
    "mimux.v1.UsageService",
    "mimux.v1.WorkspaceService",
];
const TEST_SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_millis(250);

async fn wait_for_shutdown(shutdown: oneshot::Receiver<()>) {
    let _ = shutdown.await;
}

struct TestServer {
    state: AppState,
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
            pool,
            mimux_models::MachineName::try_new("tower".to_owned())?,
            ConfiguredAutostartManager::None(mimux_infra::hermetic::NullAutostartManager),
            mimux_infra::web_push::WebPushGateway::new(None)?,
            StreamState::new(
                crate::build_picker_child(
                    "mimux-server",
                    None,
                    mimux_models::terminal::TerminalInstancePort::default(),
                ),
                PathBuf::from("/"),
            ),
            None,
            None,
            Arc::new(mimux_infra::hermetic::NullTerminalClient),
            mimux_models::TerminalShellLifecycle::Multiplexer(
                mimux_models::TerminalMultiplexer::Tmux,
            ),
            mimux_infra::fs::UploadStagingDirectory::open_cleared(
                data_home.path().join("uploads"),
            )?,
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let credential =
            mimux_infra::connections::host_credential(&data_home.path().join("mimux"))?;
        let origin =
            mimux_models::connections::ConnectionOrigin::parse(&format!("http://{address}"))?;
        let tailscale = mimux_infra::connections::tailscale::TailscaleCli::new(
            PathBuf::from("/unavailable/mimux"),
            address.port(),
        );
        let security = crate::connections::ConnectionSecurity::new(
            &credential,
            state.database.clone(),
            origin,
            None,
            tailscale,
        );
        let transport = crate::webtransport::TransportRuntime::bind(
            crate::webtransport::ListenerAddressChoice::Routed {
                proxy_stream_ip: None,
                loopback: std::net::Ipv4Addr::LOCALHOST.into(),
            },
            0,
        )
        .await?;
        let db = state.db.clone();
        let grpc_api = GrpcApi::build(
            state.clone(),
            crate::process_root::ModuleRoutes {
                git: None,
                tasks: None,
            },
        )
        .await?
        .with_connections(security, transport, state.local_machine.clone());
        let (router, _local_router, health) = grpc_api.into_parts();
        let (shutdown, shutdown_receiver) = oneshot::channel();
        let task = tokio::spawn(async move {
            let result = serve(
                listener,
                router,
                health,
                wait_for_shutdown(shutdown_receiver),
                TEST_SHUTDOWN_GRACE_PERIOD,
            )
            .await;
            db.shutdown().await?;
            result
        });
        let channel = tonic::transport::Endpoint::from_shared(format!("http://{address}"))?
            .connect()
            .await?;

        Ok(Self {
            state,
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
    assert!(response.size_bytes_max > 0);
    assert_health_serving(server.channel.clone()).await?;
    assert_reflection_describes_application_services(server.channel.clone()).await?;
    assert_grpc_web_file_constraints(server.address).await?;

    server.stop().await
}

#[tokio::test]
async fn the_phone_card_turns_on_and_off_once_a_machine_holds_its_key() -> TestResult {
    let server = TestServer::start().await?;
    let mut phone_card = PhoneCardServiceClient::new(server.channel.clone());
    let refused = phone_card
        .turn_on_phone_card(TurnOnPhoneCardRequest {})
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition);
    let detail = ErrorDetail::decode(refused.details())?;
    assert_eq!(detail.reason(), ErrorReason::PhoneCardUnconfigured);
    let unconfigured = phone_card
        .turn_off_phone_card(TurnOffPhoneCardRequest {})
        .await?
        .into_inner()
        .state;
    assert_eq!(unconfigured, Some(PhoneCardState::Unconfigured.into()));

    let (publisher, mut requests) = StandInPublisher::new();
    let cancellation = tokio_util::sync::CancellationToken::new();
    let worker = tokio::spawn(server.state.phone_card.clone().run(
        publisher,
        StandInAgents::new(stand_in::local(Vec::new())),
        crate::agents::now,
        cancellation.clone(),
    ));
    let on = phone_card
        .turn_on_phone_card(TurnOnPhoneCardRequest {})
        .await?
        .into_inner()
        .state
        .ok_or("the response held no state")?;
    assert!(PhoneCardState::try_from(on)?.is_on());
    let read = phone_card
        .get_phone_card(GetPhoneCardRequest {})
        .await?
        .into_inner()
        .state;
    assert_eq!(read, Some(on));
    let off = phone_card
        .turn_off_phone_card(TurnOffPhoneCardRequest {})
        .await?
        .into_inner()
        .state
        .ok_or("the response held no state")?;
    let off_again = PhoneCardState::Off {
        last_failure: None,
        budget: Some(PhoneCardBudget::Unlimited),
    };
    assert_eq!(PhoneCardState::try_from(off)?, off_again);
    let started = requests.recv().await.ok_or("no request arrived")?;
    assert!(matches!(started, stand_in::Request::Start(_)));
    assert_eq!(requests.recv().await, Some(stand_in::Request::End));

    cancellation.cancel();
    worker.await?;
    server.stop().await
}

#[tokio::test]
async fn autostart_mutations_are_idempotent_and_visible_through_system_settings() -> TestResult {
    let server = TestServer::start().await?;
    let mut settings = SystemSettingsServiceClient::new(server.channel.clone());

    for _ in 0..2 {
        settings.enable_autostart(EnableAutostartRequest {}).await?;
    }
    let enabled = settings
        .get_system_settings(GetSystemSettingsRequest {})
        .await?
        .into_inner()
        .settings
        .ok_or("system settings response was empty")?;
    assert!(enabled.autostart_enabled);

    for _ in 0..2 {
        settings
            .disable_autostart(DisableAutostartRequest {})
            .await?;
    }
    let disabled = settings
        .get_system_settings(GetSystemSettingsRequest {})
        .await?
        .into_inner()
        .settings
        .ok_or("system settings response was empty")?;
    assert!(!disabled.autostart_enabled);

    server.stop().await
}

#[tokio::test]
async fn file_icon_theme_mutation_is_validated_and_visible_through_system_settings() -> TestResult {
    let server = TestServer::start().await?;
    let mut settings = SystemSettingsServiceClient::new(server.channel.clone());

    let initial = settings
        .get_system_settings(GetSystemSettingsRequest {})
        .await?
        .into_inner()
        .settings
        .ok_or("system settings response was empty")?;
    assert_eq!(
        initial.file_icon_theme,
        i32::from(FileIconTheme::CatppuccinLatte)
    );

    let saved = settings
        .set_file_icon_theme(SetFileIconThemeRequest {
            file_icon_theme: i32::from(FileIconTheme::Material),
        })
        .await?
        .into_inner()
        .settings
        .ok_or("system settings response was empty")?;
    assert_eq!(saved.file_icon_theme, i32::from(FileIconTheme::Material));

    let error = settings
        .set_file_icon_theme(SetFileIconThemeRequest {
            file_icon_theme: i32::from(FileIconTheme::Unspecified),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::InvalidArgument);

    server.stop().await
}

#[tokio::test]
async fn sleep_settings_change_independently_and_reach_watchers() -> TestResult {
    use mimux_wire::pb::{KeepAwake, SetKeepAwakeRequest, set_keep_awake_request::Source};

    let server = TestServer::start().await?;
    let mut settings = SystemSettingsServiceClient::new(server.channel.clone());
    let mut updates = super::system_settings::watch(&server.state).await?;
    let mut next_modes = async || -> TestResult<(i32, i32)> {
        let update = tokio::time::timeout(Duration::from_secs(5), updates.next())
            .await?
            .ok_or("settings stream ended")??
            .settings
            .ok_or("settings update was empty")?;
        Ok((update.keep_awake, update.keep_awake_on_battery))
    };
    let both = i32::from(KeepAwake::AgentsAndTerminals);
    let terminals = i32::from(KeepAwake::Terminals);
    let off = i32::from(KeepAwake::Off);
    assert_eq!(next_modes().await?, (both, terminals));
    for source in [
        None,
        Some(Source::KeepAwake(0)),
        Some(Source::KeepAwakeOnBattery(99)),
    ] {
        let error = settings
            .set_keep_awake(SetKeepAwakeRequest { source })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    settings
        .set_keep_awake(SetKeepAwakeRequest {
            source: Some(Source::KeepAwake(off)),
        })
        .await?;
    assert_eq!(next_modes().await?, (off, terminals));
    settings
        .set_keep_awake(SetKeepAwakeRequest {
            source: Some(Source::KeepAwakeOnBattery(both)),
        })
        .await?;
    assert_eq!(next_modes().await?, (off, both));
    server.stop().await
}

#[tokio::test]
async fn saved_terminal_tab_title_modes_reach_settings_watchers() -> TestResult {
    let server = TestServer::start().await?;
    let mut settings = SystemSettingsServiceClient::new(server.channel.clone());
    let mut updates = super::system_settings::watch(&server.state).await?;
    let mut next_mode = async || -> TestResult<i32> {
        let update = tokio::time::timeout(Duration::from_secs(5), updates.next())
            .await?
            .ok_or("settings stream ended")??;
        Ok(update
            .settings
            .ok_or("settings update was empty")?
            .terminal_tab_title_mode)
    };
    assert_eq!(next_mode().await?, i32::from(TerminalTabTitleMode::Name));

    let saved = settings
        .set_terminal_tab_title_mode(SetTerminalTabTitleModeRequest {
            terminal_tab_title_mode: i32::from(TerminalTabTitleMode::NameAndTerminal),
        })
        .await?
        .into_inner()
        .settings
        .ok_or("system settings response was empty")?;
    let name_and_terminal = i32::from(TerminalTabTitleMode::NameAndTerminal);
    assert_eq!(saved.terminal_tab_title_mode, name_and_terminal);
    assert_eq!(next_mode().await?, name_and_terminal);

    let error = settings
        .set_terminal_tab_title_mode(SetTerminalTabTitleModeRequest {
            terminal_tab_title_mode: i32::from(TerminalTabTitleMode::Unspecified),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::InvalidArgument);

    server.stop().await
}

#[tokio::test]
async fn profile_terminal_tabs_stream_initial_and_mutated_snapshots() -> TestResult {
    let server = TestServer::start().await?;
    create_project(&server.channel, "MUX", "mimux").await?;
    let profile_id = ProfileServiceClient::new(server.channel.clone())
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await?
        .into_inner()
        .profile_id;
    ProfileServiceClient::new(server.channel.clone())
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["MUX".to_owned()],
        })
        .await?;
    let another_profile_id = ProfileServiceClient::new(server.channel.clone())
        .create_profile(CreateProfileRequest {
            profile_name: "personal".to_owned(),
        })
        .await?
        .into_inner()
        .profile_id;
    ProfileServiceClient::new(server.channel.clone())
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id: another_profile_id,
            project_ids: vec!["MUX".to_owned()],
        })
        .await?;

    let mut client = ProfileTerminalTabServiceClient::new(server.channel.clone());
    let mut updates = super::profile_terminal_tabs::watch(
        &server.state,
        WatchProfileTerminalTabsRequest {
            held_fingerprint: None,
            profile_id,
        },
    )
    .await?;
    let mut another_updates = super::profile_terminal_tabs::watch(
        &server.state,
        WatchProfileTerminalTabsRequest {
            held_fingerprint: None,
            profile_id: another_profile_id,
        },
    )
    .await?;
    let initial = next_tabs(&mut updates).await?;
    let no_tabs = Vec::<mimux_wire::pb::ProfileTerminalTab>::new();
    assert_eq!(initial.tabs, no_tabs);
    assert_eq!(next_tabs(&mut another_updates).await?.tabs, no_tabs);

    client
        .open_profile_terminal_tab(open_local_tab(profile_id, "mimux"))
        .await?;
    let opened = next_tabs(&mut updates).await?;
    assert_eq!(opened.tabs.len(), 1);
    assert_eq!(opened.tabs[0].project_id, "MUX");
    assert_eq!(opened.tabs[0].session_name, "mimux");
    assert_eq!(next_tabs(&mut another_updates).await?.tabs, opened.tabs);

    client
        .open_profile_terminal_tab(open_local_tab(profile_id, "mimux-1"))
        .await?;
    let second = next_tabs(&mut updates).await?;
    assert_eq!(
        second
            .tabs
            .iter()
            .map(|tab| tab.session_name.as_str())
            .collect::<Vec<_>>(),
        ["mimux", "mimux-1"]
    );
    assert_eq!(next_tabs(&mut another_updates).await?.tabs, second.tabs);

    client
        .close_profile_terminal_tabs(CloseProfileTerminalTabsRequest {
            profile_id,
            sessions: vec![mimux_wire::pb::HostSessionName::from(&local_session(
                "mimux-1",
            ))],
        })
        .await?;
    let closed = next_tabs(&mut updates).await?;
    assert_eq!(closed.tabs.len(), 1);
    assert_eq!(closed.tabs[0].session_name, "mimux");
    assert_eq!(next_tabs(&mut another_updates).await?.tabs, closed.tabs);

    let status = client
        .open_profile_terminal_tab(open_local_tab(profile_id, "scratch"))
        .await
        .unwrap_err();
    assert_eq!(status.code(), tonic::Code::FailedPrecondition);
    let detail = ErrorDetail::decode(status.details())?;
    assert_eq!(
        ErrorReason::try_from(detail.reason)?,
        ErrorReason::ProfileTerminalSessionNotManaged
    );

    server.stop().await
}

fn local_session(name: &str) -> mimux_models::HostSession {
    mimux_models::HostSession::local(mimux_models::SessionName::try_new(name.to_owned()).unwrap())
}

fn open_local_tab(profile_id: i64, session_name: &str) -> OpenProfileTerminalTabRequest {
    OpenProfileTerminalTabRequest {
        profile_id,
        session_name: session_name.to_owned(),
        host: None,
        insert_after: None,
    }
}

#[tokio::test]
async fn profile_terminal_tabs_stream_follows_project_reordering() -> TestResult {
    let server = TestServer::start().await?;
    create_project(&server.channel, "ONE", "one").await?;
    create_project(&server.channel, "TWO", "two").await?;
    let mut profiles = ProfileServiceClient::new(server.channel.clone());
    let profile_id = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await?
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["ONE".to_owned(), "TWO".to_owned()],
        })
        .await?;
    let mut tabs = ProfileTerminalTabServiceClient::new(server.channel.clone());
    for session_name in ["one", "two"] {
        tabs.open_profile_terminal_tab(OpenProfileTerminalTabRequest {
            profile_id,
            session_name: session_name.to_owned(),
            host: None,
            insert_after: None,
        })
        .await?;
    }
    let mut updates = super::profile_terminal_tabs::watch(
        &server.state,
        WatchProfileTerminalTabsRequest {
            held_fingerprint: None,
            profile_id,
        },
    )
    .await?;
    let session_names = |tabs: &mimux_wire::pb::ProfileTerminalTabs| {
        tabs.tabs
            .iter()
            .map(|tab| tab.session_name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        session_names(&next_tabs(&mut updates).await?),
        ["one", "two"]
    );

    profiles
        .move_profile_project(MoveProfileProjectRequest {
            profile_id,
            project_id: "TWO".to_owned(),
            position: 1,
            direction: ProjectMoveDirection::Up.into(),
            adjacent_project_id: "ONE".to_owned(),
        })
        .await?;
    assert_eq!(
        session_names(&next_tabs(&mut updates).await?),
        ["two", "one"]
    );

    server.stop().await
}

#[tokio::test]
async fn profile_terminal_tabs_stream_follows_anchored_opens_and_tab_reorders() -> TestResult {
    let server = TestServer::start().await?;
    create_project(&server.channel, "ONE", "one").await?;
    let mut profiles = ProfileServiceClient::new(server.channel.clone());
    let profile_id = profiles
        .create_profile(CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await?
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["ONE".to_owned()],
        })
        .await?;
    let mut tabs = ProfileTerminalTabServiceClient::new(server.channel.clone());
    for session_name in ["one", "one-1", "one-2"] {
        tabs.open_profile_terminal_tab(open_local_tab(profile_id, session_name))
            .await?;
    }
    let mut updates = super::profile_terminal_tabs::watch(
        &server.state,
        WatchProfileTerminalTabsRequest {
            held_fingerprint: None,
            profile_id,
        },
    )
    .await?;
    let session_names = |tabs: &mimux_wire::pb::ProfileTerminalTabs| {
        tabs.tabs
            .iter()
            .map(|tab| tab.session_name.clone())
            .collect::<Vec<_>>()
    };
    let names = |sessions: &[&str]| {
        sessions
            .iter()
            .map(|name| HostSessionName::from(&local_session(name)))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        session_names(&next_tabs(&mut updates).await?),
        ["one", "one-1", "one-2"]
    );

    tabs.open_profile_terminal_tab(OpenProfileTerminalTabRequest {
        insert_after: Some(HostSessionName::from(&local_session("one"))),
        ..open_local_tab(profile_id, "one-3")
    })
    .await?;
    assert_eq!(
        session_names(&next_tabs(&mut updates).await?),
        ["one", "one-3", "one-1", "one-2"]
    );

    let reorder = ReorderProjectTerminalTabsRequest {
        project_id: "ONE".to_owned(),
        sessions: names(&["one-2", "one", "one-3", "one-1"]),
        sessions_observed: names(&["one", "one-3", "one-1", "one-2"]),
    };
    tabs.reorder_project_terminal_tabs(reorder.clone()).await?;
    assert_eq!(
        session_names(&next_tabs(&mut updates).await?),
        ["one-2", "one", "one-3", "one-1"]
    );

    let stale = tabs
        .reorder_project_terminal_tabs(ReorderProjectTerminalTabsRequest {
            sessions: names(&["one-1", "one", "one-3", "one-2"]),
            ..reorder
        })
        .await
        .unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    assert_eq!(
        ErrorReason::try_from(ErrorDetail::decode(stale.details())?.reason)?,
        ErrorReason::ProjectTerminalTabOrderConflict
    );

    let unknown = tabs
        .reorder_project_terminal_tabs(ReorderProjectTerminalTabsRequest {
            project_id: "TWO".to_owned(),
            sessions: Vec::new(),
            sessions_observed: Vec::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Code::NotFound);
    let differing = tabs
        .reorder_project_terminal_tabs(ReorderProjectTerminalTabsRequest {
            project_id: "ONE".to_owned(),
            sessions: names(&["one"]),
            sessions_observed: names(&["one-1"]),
        })
        .await
        .unwrap_err();
    assert_eq!(differing.code(), Code::InvalidArgument);

    server.stop().await
}

async fn create_project(channel: &Channel, project_id: &str, session_name: &str) -> TestResult {
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            project: Some(
                (&mimux_models::NewProject::new(
                    mimux_models::ProjectId::try_new(project_id.to_owned())?,
                    mimux_models::ProjectName::try_new(session_name.to_owned())?,
                    mimux_models::ProjectPath::try_new(format!("/srv/{session_name}").into())?,
                    mimux_models::ProjectMuxSessionName::try_new(session_name.to_owned())?,
                ))
                    .into(),
            ),
            profile_id: None,
        })
        .await?;
    Ok(())
}

async fn next_tabs(
    updates: &mut super::profile_terminal_tabs::TabStream,
) -> TestResult<mimux_wire::pb::ProfileTerminalTabs> {
    tokio::time::timeout(Duration::from_secs(1), updates.next())
        .await
        .map_err(|_| "profile terminal tab update timed out")?
        .ok_or("profile terminal tab stream ended")??
        .tabs
        .ok_or_else(|| "profile terminal tab response was empty".into())
}

fn grpc_web_file_constraints_request(
    address: std::net::SocketAddr,
) -> TestResult<reqwest::RequestBuilder> {
    let request = GetUploadFileConstraintsRequest {}.encode_to_vec();
    let mut body = Vec::with_capacity(request.len() + 5);
    body.push(0);
    body.extend(u32::try_from(request.len())?.to_be_bytes());
    body.extend(request);

    Ok(reqwest::Client::new()
        .post(format!(
            "http://{address}/mimux.v1.FileService/GetUploadFileConstraints"
        ))
        .header("content-type", "application/grpc-web+proto")
        .header("accept", "application/grpc-web+proto")
        .header("x-grpc-web", "1")
        .body(body))
}

async fn assert_grpc_web_file_constraints(address: std::net::SocketAddr) -> TestResult {
    let response = grpc_web_file_constraints_request(address)?.send().await?;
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
    assert!(response.size_bytes_max > 0);
    Ok(())
}

#[tokio::test]
async fn compresses_grpc_web_responses_for_browsers_that_accept_it() -> TestResult {
    let server = TestServer::start().await?;

    let response = grpc_web_file_constraints_request(server.address)?
        .header("accept-encoding", "gzip")
        .send()
        .await?;
    assert!(response.status().is_success());
    assert_eq!(
        response
            .headers()
            .get("content-encoding")
            .map(reqwest::header::HeaderValue::as_bytes),
        Some(b"gzip".as_slice())
    );

    server.stop().await
}

#[tokio::test]
async fn shutdown_reports_not_serving_and_stops_with_open_health_watches() -> TestResult {
    let server = TestServer::start().await?;
    let mut service_healths = Vec::new();
    for service in SERVICE_NAMES {
        service_healths.push(
            HealthClient::new(server.channel.clone())
                .watch(HealthCheckRequest {
                    service: (*service).to_owned(),
                })
                .await?
                .into_inner(),
        );
    }
    let mut server_health = HealthClient::new(server.channel.clone())
        .watch(HealthCheckRequest {
            service: String::new(),
        })
        .await?
        .into_inner();

    for service_health in &mut service_healths {
        assert_health_update(service_health, ServingStatus::Serving).await?;
    }
    assert_health_update(&mut server_health, ServingStatus::Serving).await?;
    server
        .shutdown
        .send(())
        .map_err(|()| "test server stopped before shutdown")?;
    for service_health in &mut service_healths {
        assert_health_update(service_health, ServingStatus::NotServing).await?;
    }
    assert_health_update(&mut server_health, ServingStatus::NotServing).await?;

    let server_result = tokio::time::timeout(Duration::from_secs(1), server.task)
        .await
        .map_err(|_| "test server exceeded its shutdown grace period")?;
    server_result??;
    Ok(())
}

async fn assert_health_serving(channel: Channel) -> TestResult {
    for service in std::iter::once("").chain(SERVICE_NAMES.iter().copied()) {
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
    for &expected in SERVICE_NAMES {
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
            Some("GetProfileFileScope"),
            Some("ListDirectory"),
            Some("SearchFiles"),
            Some("ReadFile"),
            Some("GetUploadFileConstraints"),
            Some("UploadFile"),
            Some("UploadProjectFile"),
            Some("CreateUploadSession"),
            Some("AppendUploadChunk"),
            Some("GetUploadSession"),
            Some("CommitUploadSession"),
            Some("DeleteUploadSession"),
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
