use std::{
    collections::BTreeSet,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::Context as _;
use pwf_client::{
    ClientError,
    confirmation::{Confirmation, ConfirmationPrompt},
    pb::{
        self, Agent, ProjectStatusFilter, SessionEffort, delete_note_result,
        note_service_client::NoteServiceClient, session_service_client::SessionServiceClient,
        settings_service_client::SettingsServiceClient, task_service_client::TaskServiceClient,
    },
    task::{TaskDagEdge, TaskDagNode},
};
use pwf_server::ServerState;
use pwf_wire::pb::{activate_task_result, delete_task_result, dispatched_session};
use server::TestServer;
use tokio::sync::mpsc;
use tokio_stream::{StreamExt as _, wrappers::ReceiverStream};
use tonic::{Code, Request, Status, transport::Channel};
use tonic_health::{
    ServingStatus,
    pb::{HealthCheckRequest, health_client::HealthClient},
};
use tonic_reflection::pb::v1::{
    ServerReflectionRequest, server_reflection_client::ServerReflectionClient,
    server_reflection_request::MessageRequest, server_reflection_response::MessageResponse,
};

use super::server;

const TEST_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn connecting_does_not_require_a_health_rpc() -> anyhow::Result<()> {
    use mimux_local_transport::{LocalEndpoint, LocalListener};
    let directory = tempfile::tempdir()?;
    let endpoint = LocalEndpoint::from_root(directory.path().join("runtime"))?;
    let listener = LocalListener::bind(&endpoint, TEST_TIMEOUT).await?;
    let (incoming, _ownership) = listener.into_parts();
    let (reporter, health) = tonic_health::server::health_reporter();
    reporter
        .set_service_status("", ServingStatus::NotServing)
        .await;
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(
        tonic::transport::Server::builder()
            .add_service(health)
            .serve_with_incoming_shutdown(incoming, async {
                let _ = stopped.await;
            }),
    );
    let client = pwf_client::PwfClient::connect(&endpoint).await?;
    assert!(!client.health().await?.serving);
    let error = client
        .project()
        .list_projects(pb::ListProjectsRequest::default())
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::Unimplemented);
    let _ = shutdown.send(());
    tokio::time::timeout(TEST_TIMEOUT, server).await???;
    Ok(())
}

#[tokio::test]
async fn release_metadata_rejects_unmatched_mutations_before_execution() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    for version in [None, Some("999.0.0")] {
        let mut request = Request::new(pb::AddNoteRequest {
            project_id: "FOO".into(),
            title: "must not be created".into(),
            content: "rejected before mutation".into(),
            ..Default::default()
        });
        if let Some(version) = version {
            request
                .metadata_mut()
                .insert("pwf-client-version", version.parse()?);
        }
        let status = NoteServiceClient::new(server.channel().await?)
            .add_note(request)
            .await
            .unwrap_err();
        assert_eq!(status.code(), Code::FailedPrecondition);
        assert_eq!(
            status
                .metadata()
                .get("pwf-server-version")
                .context("missing server version")?,
            env!("CARGO_PKG_VERSION")
        );
    }
    let notes = server
        .client
        .note()
        .list_notes(pb::ListNotesRequest {
            project_id: "FOO".into(),
            limit_kind: pb::NoteListLimitKind::Unlimited as i32,
            limit: 0,
        })
        .await?;
    assert_eq!(notes.notes, Vec::<pb::ListedNote>::new());
    let healthy = HealthClient::new(server.channel().await?)
        .check(HealthCheckRequest {
            service: String::new(),
        })
        .await?;
    assert_eq!(
        healthy
            .metadata()
            .get("pwf-server-version")
            .context("health has no server version")?,
        env!("CARGO_PKG_VERSION")
    );
    server.finish().await
}

#[tokio::test]
async fn v1_search_provider_settings_reload_without_reading_credentials() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let key_file = server
        .root
        .path()
        .join("absent-openai-key")
        .display()
        .to_string();
    let mut client =
        SettingsServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    for (source, expected) in [
        (
            "[search]\nmodel = 'test-model'\n".to_owned(),
            pb::get_user_settings_response::Search::SearchModel("test-model".into()),
        ),
        (
            format!("[search]\nprovider = 'openai-decisions'\napi_key_file = '{key_file}'\n"),
            pb::get_user_settings_response::Search::SearchOpenaiApiKeyFile(key_file),
        ),
    ] {
        std::fs::write(server.root.path().join("config.toml"), source)?;
        let response = client
            .get_user_settings(pb::GetUserSettingsRequest {})
            .await?
            .into_inner();
        assert_eq!(response.search, Some(expected));
    }
    server.finish().await
}

#[tokio::test]
async fn v1_get_user_settings_returns_validated_scoped_colors() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    std::fs::write(
        server.root.path().join("running.toml"),
        "color = '#123456'\n",
    )?;
    std::fs::write(
        server.root.path().join("config.toml"),
        "default_list_page_size = 20\ndefault_query_limit = 3\ntask_body_lines_max = 15\ndatetime_format = \"%Y-%m-%d %H:%M %:z\"\n[colors.task]\nactive = \"#ff8700\"\n[colors.project]\npaused = \"#010203\"\n[colors.note]\nverified = \"#040506\"\n",
    )?;
    std::fs::write(
        server.root.path().join("titles.toml"),
        "[task]\nseparator = \" \"\n",
    )?;

    std::fs::write(
        server.root.path().join("session.toml"),
        "agent = 'claude:alt'\nmodel = 'opus'\neffort = 'xhigh'\n[model_efforts]\nfable = 'high'\n[snippets]\ng = 'grill me.'\n[accounts.claude]\nalt = 'claude-alt'\n[accounts.codex]\nwork = '/opt/bin/codex-work'\n",
    )?;
    let response =
        SettingsServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest)
            .get_user_settings(Request::new(pb::GetUserSettingsRequest {}))
            .await?;
    assert_eq!(
        response
            .metadata()
            .get("pwf-server-version")
            .context("missing response version")?,
        env!("CARGO_PKG_VERSION")
    );
    let response = response.into_inner();
    assert_eq!(
        response.session,
        Some(pb::SessionSettings {
            snippets: std::collections::HashMap::from([("g".to_string(), "grill me.".to_string())]),
            agent: pb::Agent::Claude as i32,
            model: Some("opus".to_string()),
            effort: pb::SessionEffort::Xhigh as i32,
            model_efforts: std::collections::HashMap::from([(
                "fable".to_string(),
                pb::SessionEffort::High as i32
            )]),
            account: Some("alt".to_string()),
            accounts: Some(pb::AgentAccounts {
                claude: std::collections::HashMap::from([(
                    "alt".to_string(),
                    "claude-alt".to_string()
                )]),
                codex: std::collections::HashMap::from([(
                    "work".to_string(),
                    "/opt/bin/codex-work".to_string()
                )]),
            }),
        })
    );
    assert_eq!(response.task_title_separator.as_deref(), Some(" "));
    assert_eq!(response.datetime_format, "%Y-%m-%d %H:%M %:z");
    assert_eq!(response.default_list_page_size, 20);
    assert_eq!(response.default_query_limit, Some(3));
    assert_eq!(response.task_body_lines_max, Some(15));
    let colors = response
        .task_status_colors
        .context("settings response is missing task status colors")?;

    for (actual, expected) in [
        (colors.running, [18, 52, 86]),
        (colors.active, [255, 135, 0]),
        (colors.done, [163, 230, 53]),
        (colors.backlog, [234, 179, 8]),
        (colors.cancelled, [255, 107, 138]),
    ] {
        assert_eq!(
            actual.map(|color| [color.red, color.green, color.blue]),
            Some(expected)
        );
    }
    assert_eq!(
        response
            .project_status_colors
            .context("missing project colors")?
            .paused,
        Some(pb::RgbColor {
            red: 1,
            green: 2,
            blue: 3
        })
    );
    assert_eq!(
        response
            .note_status_colors
            .context("missing note colors")?
            .verified,
        Some(pb::RgbColor {
            red: 4,
            green: 5,
            blue: 6
        })
    );
    server.finish().await
}

#[tokio::test]
async fn v1_get_user_settings_rejects_invalid_companion_config() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    for (filename, source) in [
        ("titles.toml", "[task]\nseparator = \"\\n\"\n"),
        ("session.toml", "model = 'default'\n"),
    ] {
        let path = server.root.path().join(filename);
        std::fs::write(&path, source)?;
        let status = SettingsServiceClient::with_interceptor(
            server.channel().await?,
            server::ReleaseRequest,
        )
        .get_user_settings(Request::new(pb::GetUserSettingsRequest {}))
        .await
        .unwrap_err();
        assert_eq!(status.code(), Code::FailedPrecondition);
        assert!(
            status.message().contains(&*path.to_string_lossy()),
            "{status}"
        );
        std::fs::remove_file(path)?;
    }
    server.finish().await
}

#[tokio::test]
async fn v1_get_user_settings_rejects_invalid_config_with_its_path_and_cause() -> anyhow::Result<()>
{
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let config_path = server.root.path().join("config.toml");
    std::fs::write(&config_path, "[colors.task]\nactive = \"#fff\"\n")?;

    let status =
        SettingsServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest)
            .get_user_settings(Request::new(pb::GetUserSettingsRequest {}))
            .await
            .unwrap_err();

    assert_eq!(status.code(), Code::FailedPrecondition);
    assert!(
        status
            .message()
            .contains(&config_path.display().to_string()),
        "{status}"
    );
    assert!(status.message().contains("`colors.task.active` is invalid"));
    assert!(status.message().contains("#RRGGBB"));
    Ok(())
}

#[tokio::test]
async fn task_body_sections_follow_project_presets_and_shape_created_bodies() -> anyhow::Result<()>
{
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    let config_path = server.root.path().join("config.toml");
    let sections = |response: pb::GetTaskBodySectionsResponse| {
        response
            .sections
            .into_iter()
            .map(|section| {
                (
                    section.marker,
                    section.header,
                    section.heading_level,
                    section.item_style,
                )
            })
            .collect::<Vec<_>>()
    };
    let global = server
        .client
        .task()
        .get_task_body_sections(pb::GetTaskBodySectionsRequest { project_id: None })
        .await?;
    assert_eq!(global.preset, "default");
    assert_eq!(
        sections(global)
            .into_iter()
            .map(|(marker, ..)| marker)
            .collect::<Vec<_>>(),
        ["/g", "/c", "/n", "/d"]
    );

    std::fs::write(&config_path, "[task_body.projects]\nfoo = \"alt\"\n")?;
    let project = server
        .client
        .task()
        .get_task_body_sections(pb::GetTaskBodySectionsRequest {
            project_id: Some("foo".to_string()),
        })
        .await?;
    assert_eq!(project.preset, "alt");
    assert_eq!(
        sections(project),
        [
            (
                "/g".to_string(),
                "Goals".to_string(),
                1,
                pb::TaskBodyItemStyle::Bullet as i32
            ),
            (
                "/c".to_string(),
                "Context".to_string(),
                2,
                pb::TaskBodyItemStyle::Paragraph as i32
            ),
        ]
    );
    let created = server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".to_string(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "alt task /g first goal /c first context / second context".to_string(),
            )),
            ..Default::default()
        })
        .await?;
    let task = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id: created.id })
        .await?;
    assert_eq!(
        task.body.as_ref().trim(),
        "# Goals\n\n- first goal\n\n## Context\n\nfirst context\n\nsecond context"
    );

    for (project_id, expected) in [("MISS", Code::NotFound), ("foo-bar", Code::InvalidArgument)] {
        let error = server
            .client
            .task()
            .get_task_body_sections(pb::GetTaskBodySectionsRequest {
                project_id: Some(project_id.to_string()),
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
    }
    std::fs::write(&config_path, "[task_body]\npreset = \"missing\"\n")?;
    let error = server
        .client
        .task()
        .get_task_body_sections(pb::GetTaskBodySectionsRequest { project_id: None })
        .await
        .unwrap_err();
    let status = rpc_status(error)?;
    assert_eq!(status.code(), Code::FailedPrecondition);
    assert!(status.message().contains("missing"), "{status:?}");
    server.finish().await
}

#[tokio::test]
async fn task_shorthand_renders_as_creation_would_without_creating_a_task() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    std::fs::write(
        server.root.path().join("config.toml"),
        "[task_body.projects]\nfoo = \"alt\"\n",
    )?;
    let tasks = server.client.task();
    let render = |project_id: &str, shorthand: &str| {
        tasks.render_task_shorthand(pb::RenderTaskShorthandRequest {
            project_id: project_id.to_string(),
            shorthand: shorthand.to_string(),
        })
    };
    let shorthand = "  alt task /g first goal /c first context / second context  ";
    let rendered = render("foo", shorthand).await?;
    assert_eq!(rendered.title, "alt task");
    assert_eq!(
        rendered.body,
        "# Goals\n\n- first goal\n\n## Context\n\nfirst context\n\nsecond context"
    );
    assert_eq!(render("FOO", "title only").await?.body, "");

    let created = server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".to_string(),
            content: Some(pb::create_task_request::Content::Shorthand(
                shorthand.to_string(),
            )),
            ..Default::default()
        })
        .await?;
    assert_eq!(created.id, "FOO-0002", "rendering reserved no task ID");
    let task = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id: created.id })
        .await?;
    assert_eq!(task.title.as_ref(), rendered.title);
    assert_eq!(task.body.as_ref().trim(), rendered.body);

    for (project_id, shorthand, expected) in [
        ("MISS", "task", Code::NotFound),
        ("foo-bar", "task", Code::InvalidArgument),
        ("FOO", "/g goal without a title", Code::InvalidArgument),
        ("FOO", "   ", Code::InvalidArgument),
    ] {
        let error = render(project_id, shorthand).await.unwrap_err();
        assert_eq!(
            rpc_status(error)?.code(),
            expected,
            "{project_id} {shorthand:?}"
        );
    }
    server.finish().await
}

#[tokio::test]
async fn list_defaults_apply_to_rpc_filters_order_and_pagination() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let absent = server.add_project_and_task().await?;
    let low = server
        .add_task_with_priority("alpha", Some(pb::PriorityTier::Low))
        .await?;
    let highest = server
        .add_task_with_priority("zeta", Some(pb::PriorityTier::Highest))
        .await?;
    let config_path = server.root.path().join("config.toml");
    std::fs::write(
        &config_path,
        "default_priority = \"highest\"\ndefault_sort_order = \"priority\"\n",
    )?;
    let settings = server.client.settings().get_user_settings().await?;
    assert_eq!(settings.default_priority, pb::PriorityTier::Highest as i32);
    assert_eq!(
        settings.default_sort_order,
        Some(pb::OrderSpec {
            field: pb::OrderField::Priority as i32,
            direction: pb::OrderDirection::Desc as i32,
        })
    );
    let mut request = task_list_request(None, Some(pb::PriorityTier::Highest));
    request.page_size = 1;
    let first = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(first.tasks[0].id, highest);
    request.page_token = first.next_page_token;
    assert!(request.page_token.is_some());
    let second = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(second.tasks[0].id, absent);
    assert_eq!(
        second.tasks[0].priority,
        Some(pb::PriorityTier::Highest as i32)
    );
    assert_eq!(second.next_page_token, None);
    assert_eq!(task_record(&server, &absent).await?.priority, None);

    std::fs::write(
        &config_path,
        "default_priority = \"low\"\ndefault_sort_order = \"priority\"\n",
    )?;
    let changed = server.client.task().list_tasks(request).await.unwrap_err();
    assert_eq!(rpc_status(changed)?.code(), Code::InvalidArgument);
    let fresh = server
        .client
        .task()
        .list_tasks(task_list_request(None, Some(pb::PriorityTier::Highest)))
        .await?;
    assert_eq!(fresh.tasks.len(), 1);
    assert_eq!(fresh.tasks[0].id, highest);

    for (field, expected) in [
        (
            pb::OrderField::Title,
            vec![low.clone(), absent.clone(), highest.clone()],
        ),
        (
            pb::OrderField::Priority,
            vec![low.clone(), absent.clone(), highest.clone()],
        ),
        (
            pb::OrderField::Effort,
            vec![highest.clone(), low.clone(), absent.clone()],
        ),
    ] {
        let mut request = task_list_request(None, None);
        request.order = Some(pb::OrderSpec {
            field: field as i32,
            direction: pb::OrderDirection::Asc as i32,
        });
        let response = server.client.task().list_tasks(request).await?;
        assert_eq!(
            response
                .tasks
                .into_iter()
                .map(|task| task.id)
                .collect::<Vec<_>>(),
            expected
        );
    }
    server.finish().await
}

#[tokio::test]
async fn list_rejects_invalid_sort_fields_directions_and_configuration() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    let config_path = server.root.path().join("config.toml");
    for order in [
        pb::OrderSpec {
            field: 999,
            direction: 1,
        },
        pb::OrderSpec {
            field: 1,
            direction: 999,
        },
    ] {
        let mut request = task_list_request(None, None);
        request.order = Some(order);
        let error = server.client.task().list_tasks(request).await.unwrap_err();
        assert_eq!(rpc_status(error)?.code(), Code::InvalidArgument);
    }
    std::fs::write(&config_path, "default_sort_order = \"wrong\"\n")?;
    let invalid = server
        .client
        .task()
        .list_tasks(task_list_request(None, None))
        .await
        .unwrap_err();
    let invalid = rpc_status(invalid)?;
    assert_eq!(invalid.code(), Code::FailedPrecondition);
    assert!(invalid.message().contains("default_sort_order"));
    server.finish().await
}

impl TestServer {
    async fn add_project_and_task(&self) -> anyhow::Result<String> {
        let project_path = self.root.path().join("project");
        let vault_path = self.root.path().join("notes");
        let tasks_path = vault_path.join("foo-bar");
        std::fs::create_dir_all(&project_path)?;
        std::fs::create_dir_all(&tasks_path)?;
        std::fs::create_dir_all(vault_path.join(".obsidian"))?;
        std::fs::write(
            tasks_path.join("foo-bar.md"),
            "---\nid: foo\ntitle: foo-bar\n---\n",
        )?;

        let project = self
            .client
            .project()
            .add_project(pb::AddProjectRequest {
                fields: Some(pb::ProjectFields {
                    snapshot_enabled: false,
                    obsidian_vault: None,
                    id: "FOO".to_string(),
                    title: "foo-bar".to_string(),
                    source_kind: Some("directory".to_string()),
                    source_value: Some(project_path.to_string_lossy().into_owned()),
                    tasks_kind: "directory".to_string(),
                    tasks_path: tasks_path.to_string_lossy().into_owned(),
                }),
            })
            .await?;
        assert_eq!(project.id, "FOO");

        let task_id = self.add_task("transport task").await?;
        assert_eq!(task_id, "FOO-0001");
        Ok(task_id)
    }

    async fn add_task(&self, title: &str) -> anyhow::Result<String> {
        Ok(self.add_task_with_priority(title, None).await?)
    }

    async fn add_task_with_priority(
        &self,
        title: &str,
        priority: Option<pb::PriorityTier>,
    ) -> Result<String, ClientError> {
        let task = self
            .client
            .task()
            .create_task(pb::CreateTaskRequest {
                request_id: None,
                project_id: "FOO".to_string(),
                content: Some(pb::create_task_request::Content::Shorthand(format!(
                    "{title} / exercise the real server"
                ))),
                blocked_by: Vec::new(),
                effort: None,
                tags: Vec::new(),
                priority: priority.map(|priority| priority as i32),
                group: None,
                fold_choice: None,
            })
            .await?;
        Ok(task.id)
    }

    async fn open_remove_confirmation(
        &self,
        task_id: &str,
    ) -> anyhow::Result<(
        mpsc::Sender<pb::DeleteTaskRequest>,
        tonic::Streaming<pb::DeleteTaskResponse>,
    )> {
        let (sender, receiver) = mpsc::channel(2);
        sender
            .send(pb::DeleteTaskRequest {
                value: Some(pb::delete_task_request::Value::Start(pb::DeleteTaskStart {
                    id: task_id.to_string(),
                })),
            })
            .await?;
        let response =
            TaskServiceClient::with_interceptor(self.channel().await?, server::ReleaseRequest)
                .delete_task(Request::new(ReceiverStream::new(receiver)))
                .await?;
        assert_eq!(
            response
                .metadata()
                .get("pwf-server-version")
                .context("missing streaming version")?,
            env!("CARGO_PKG_VERSION")
        );
        let mut stream = response.into_inner();
        let preflight = stream
            .message()
            .await?
            .context("remove preflight response is missing")?;
        assert!(matches!(
            preflight.value,
            Some(pb::delete_task_response::Value::Preflight(_))
        ));
        Ok((sender, stream))
    }

    async fn open_activate_confirmation(
        &self,
        task_id: &str,
    ) -> anyhow::Result<(
        mpsc::Sender<pb::ActivateTaskRequest>,
        tonic::Streaming<pb::ActivateTaskResponse>,
    )> {
        let (sender, receiver) = mpsc::channel(2);
        sender
            .send(pb::ActivateTaskRequest {
                value: Some(pb::activate_task_request::Value::Start(
                    pb::ActivateTaskStart {
                        id: task_id.to_string(),
                    },
                )),
            })
            .await?;
        let mut stream =
            TaskServiceClient::with_interceptor(self.channel().await?, server::ReleaseRequest)
                .activate_task(Request::new(ReceiverStream::new(receiver)))
                .await?
                .into_inner();
        let preflight = stream
            .message()
            .await?
            .context("activate preflight response is missing")?;
        assert!(matches!(
            preflight.value,
            Some(pb::activate_task_response::Value::Preflight(_))
        ));
        Ok((sender, stream))
    }

    async fn open_session_confirmation(
        &self,
        task_id: &str,
    ) -> anyhow::Result<(
        mpsc::Sender<pb::DispatchSessionRequest>,
        tonic::Streaming<pb::DispatchSessionResponse>,
    )> {
        let (sender, receiver) = mpsc::channel(2);
        sender
            .send(pb::DispatchSessionRequest {
                value: Some(pb::dispatch_session_request::Value::Start(session_request(
                    task_id,
                ))),
            })
            .await?;
        let mut stream =
            SessionServiceClient::with_interceptor(self.channel().await?, server::ReleaseRequest)
                .dispatch_session(Request::new(ReceiverStream::new(receiver)))
                .await?
                .into_inner();
        let preflight = stream
            .message()
            .await?
            .context("session preflight response is missing")?;
        assert!(matches!(
            preflight.value,
            Some(pb::dispatch_session_response::Value::Preflight(_))
        ));
        Ok((sender, stream))
    }

    fn task_path(&self, task_id: &str) -> std::path::PathBuf {
        self.root
            .path()
            .join("notes/foo-bar")
            .join(format!("{task_id}.md"))
    }

    fn closed_task_path(&self, task_id: &str) -> std::path::PathBuf {
        self.root
            .path()
            .join("notes/foo-bar/done")
            .join(format!("{task_id}.md"))
    }
}

#[derive(Clone)]
struct RecordingPrompt {
    confirmed: bool,
    seen: Arc<Mutex<Vec<&'static str>>>,
}

impl RecordingPrompt {
    fn new(confirmed: bool) -> Self {
        Self {
            confirmed,
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn seen(&self) -> Vec<&'static str> {
        with_seen(&self.seen, |seen| seen.clone())
    }
}

impl ConfirmationPrompt for RecordingPrompt {
    type Error = Infallible;

    fn confirm(
        &self,
        confirmation: &Confirmation,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let operation = match confirmation {
            Confirmation::DeleteNote(_) => "note-remove",
            Confirmation::DeleteTask(_) => "remove",
            Confirmation::ActivateTask(_) => "activate",
        };
        with_seen(&self.seen, |seen| seen.push(operation));
        std::future::ready(Ok(self.confirmed))
    }
}

impl ConfirmationPrompt<pb::SessionDispatchPreflight> for RecordingPrompt {
    type Error = Infallible;

    fn confirm(
        &self,
        _preflight: &pb::SessionDispatchPreflight,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        with_seen(&self.seen, |seen| seen.push("session"));
        std::future::ready(Ok(self.confirmed))
    }
}

fn with_seen<T>(
    seen: &Mutex<Vec<&'static str>>,
    operation: impl FnOnce(&mut Vec<&'static str>) -> T,
) -> T {
    let mut seen = match seen.lock() {
        Ok(seen) => seen,
        Err(poisoned) => poisoned.into_inner(),
    };
    operation(&mut seen)
}

fn priority_update(
    task_id: &str,
    operation: Option<pb::priority_edit::Operation>,
) -> pb::UpdateTaskRequest {
    pb::UpdateTaskRequest {
        request_id: None,
        report: None,
        commits: Vec::new(),
        id: task_id.to_string(),
        content: None,
        blocked_by: None,
        effort: None,
        tags: None,
        priority: Some(pb::PriorityEdit { operation }),
        expected_revision: None,
        group: None,
        fold_choice: None,
    }
}

fn task_list_request(
    number: Option<u64>,
    priority: Option<pb::PriorityTier>,
) -> pb::ListTasksRequest {
    pb::ListTasksRequest {
        include_paused_projects: false,
        project_scope: Vec::new(),
        project_id: Some("FOO".to_string()),
        all: true,
        number,
        effort: None,
        tags: Vec::new(),
        order: None,
        status: Some(pb::TaskStatusFilter::Active as i32),
        detail: pb::ListDetail::Detailed as i32,
        priority: priority.map(|value| value as i32),
        page_size: 0,
        page_token: None,
        claimed: false,
        folding: pb::TaskListFolding::Flat as i32,
        group: None,
    }
}

async fn task_record(server: &TestServer, task_id: &str) -> anyhow::Result<pb::TaskRecord> {
    let read = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: task_id.to_string(),
        })
        .await?;
    let Some(data) = read.record else {
        anyhow::bail!("task record response is missing");
    };
    Ok(data)
}

#[tokio::test]
async fn v1_create_task_returns_the_committed_task_summary() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;

    let response = pb::task_service_client::TaskServiceClient::with_interceptor(
        server.channel().await?,
        server::ReleaseRequest,
    )
    .create_task(Request::new(pb::CreateTaskRequest {
        request_id: None,
        project_id: "FOO".to_string(),
        content: Some(pb::create_task_request::Content::Shorthand(
            "task summary / return the committed task summary".to_string(),
        )),
        blocked_by: Vec::new(),
        effort: None,
        tags: Vec::new(),
        priority: None,
        group: None,
        fold_choice: None,
    }))
    .await?
    .into_inner();

    assert_eq!(
        response,
        pb::CreateTaskResponse {
            id: "FOO-0002".to_string(),
            task: Some(pb::TaskMutationSummary {
                id: "FOO-0002".to_string(),
                title: "task summary".to_string(),
                status: pb::TaskStatus::Active as i32,
            }),
            created_groups: Vec::new(),
        }
    );
    server.finish().await
}

#[tokio::test]
async fn v1_markdown_bodies_bypass_presets_and_preserve_guarded_edit_semantics()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    std::fs::write(server.root.path().join("config.toml"), "[task_body\n")?;
    let mut client =
        TaskServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);

    for content in [
        None,
        Some(pb::create_task_request::Content::Body(pb::CreateTaskBody {
            title: "x".repeat(201),
            body: "# Rejected body".into(),
        })),
    ] {
        let error = client
            .create_task(pb::CreateTaskRequest {
                project_id: "FOO".into(),
                content,
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }

    let body = "\n# Authored /g\r\n\r\nKeep all whitespace.  \r\n\r\n";
    let created = client
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Body(pb::CreateTaskBody {
                title: "literal /g title".into(),
                body: body.into(),
            })),
            blocked_by: vec!["FOO-0001".into()],
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(created.id, "FOO-0002");
    let original = task_record(&server, &created.id).await?;
    assert_eq!(original.title, "literal /g title");
    assert_eq!(original.body, body);

    let invalid = client
        .update_task(pb::UpdateTaskRequest {
            id: created.id.clone(),
            content: Some(pb::TaskContentEdit {
                content: Some(pb::task_content_edit::Content::Body(pb::ReplaceTaskBody {
                    title: Some("x".repeat(201)),
                    body: "rejected body".into(),
                })),
            }),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(invalid.code(), Code::InvalidArgument);
    assert_eq!(
        task_record(&server, &created.id).await?.source,
        original.source
    );

    let replacement = "---\n\n## Replacement /c\n\nNo final newline";
    let request = pb::UpdateTaskRequest {
        id: created.id.clone(),
        content: Some(pb::TaskContentEdit {
            content: Some(pb::task_content_edit::Content::Body(pb::ReplaceTaskBody {
                title: None,
                body: replacement.into(),
            })),
        }),
        expected_revision: Some(original.revision.clone()),
        ..Default::default()
    };
    client.update_task(request.clone()).await?;
    let edited = task_record(&server, &created.id).await?;
    assert_eq!(edited.title, original.title);
    assert_eq!(edited.body, replacement);
    let prefix = original.source.strip_suffix(body).unwrap();
    assert_eq!(edited.source, format!("{prefix}{replacement}"));

    let stale = client.update_task(request).await.unwrap_err();
    assert_eq!(stale.code(), Code::Aborted);
    assert_eq!(
        task_record(&server, &created.id).await?.source,
        edited.source
    );

    client
        .update_task(pb::UpdateTaskRequest {
            id: created.id.clone(),
            content: Some(pb::TaskContentEdit {
                content: Some(pb::task_content_edit::Content::Body(pb::ReplaceTaskBody {
                    title: Some("renamed /g title".into()),
                    body: String::new(),
                })),
            }),
            ..Default::default()
        })
        .await?;
    let cleared = task_record(&server, &created.id).await?;
    assert_eq!(cleared.title, "renamed /g title");
    assert_eq!(cleared.body, "");
    server.finish().await
}

#[tokio::test]
async fn v1_create_task_from_file_derives_title_and_preserves_body() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let source = "# Imported task\n\nKeep /g as authored.\n";
    let source_file = server.root.path().join("Imported task.md");
    std::fs::write(&source_file, source)?;

    let response = pb::task_service_client::TaskServiceClient::with_interceptor(
        server.channel().await?,
        server::ReleaseRequest,
    )
    .create_task_from_file(Request::new(pb::CreateTaskFromFileRequest {
        request_id: None,
        project_id: "FOO".to_string(),
        source_file: source_file.to_string_lossy().into_owned(),
        title: None,
    }))
    .await?
    .into_inner();

    assert_eq!(response.id, "FOO-0002");
    assert_eq!(response.task.as_ref().unwrap().title, "Imported task");
    let record = task_record(&server, &response.id).await?;
    assert_eq!(record.title, "Imported task");
    assert_eq!(record.body, source);
    assert!(record.source.ends_with(source), "{:?}", record.source);
    let mut client = pb::task_service_client::TaskServiceClient::with_interceptor(
        server.channel().await?,
        server::ReleaseRequest,
    );
    let request = pb::CreateTaskFromFileRequest {
        request_id: None,
        project_id: "FOO".to_string(),
        source_file: source_file.to_string_lossy().into_owned(),
        title: Some("  import / editor: \"draft\"  ".to_string()),
    };
    let created = client
        .create_task_from_file(request.clone())
        .await?
        .into_inner();
    let record = task_record(&server, &created.id).await?;
    assert_eq!(record.title, "import / editor: \"draft\"");
    assert_eq!(record.body, source);
    let blank = client
        .create_task_from_file(pb::CreateTaskFromFileRequest {
            title: Some(" \t ".into()),
            ..request.clone()
        })
        .await?
        .into_inner();
    assert_eq!(task_record(&server, &blank.id).await?.title, "n/a");
    let error = client
        .create_task_from_file(pb::CreateTaskFromFileRequest {
            title: Some("x".repeat(201)),
            ..request
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    server.finish().await
}

#[tokio::test]
async fn v1_get_task_dag_returns_typed_blocker_edges() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let blocker_id = server.add_project_and_task().await?;
    let dependent = server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            request_id: None,
            project_id: "FOO".to_string(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "dependent task / exercise the DAG endpoint".to_string(),
            )),
            blocked_by: vec![blocker_id],
            effort: None,
            tags: Vec::new(),
            priority: None,
            group: None,
            fold_choice: None,
        })
        .await?;

    let graph = server
        .client
        .task()
        .get_task_dag(pb::GetTaskDagRequest {
            id: dependent.id.clone(),
            depth: None,
            status: pb::TaskStatusFilter::All as i32,
            mode: pb::TaskDagMode::BlockedBy as i32,
        })
        .await?;

    assert_eq!(graph.root_id().as_ref(), dependent.id);
    assert_eq!(graph.nodes().len(), 2);
    assert!(matches!(
        graph.nodes()[0],
        TaskDagNode::Task { ref id, .. } if id.as_ref() == "FOO-0002"
    ));
    assert!(matches!(
        graph.nodes()[1],
        TaskDagNode::Task { ref id, .. } if id.as_ref() == "FOO-0001"
    ));
    assert_eq!(
        graph.edges(),
        [TaskDagEdge {
            blocker_node_index: 1,
            dependent_node_index: 0,
        }]
    );
    server.finish().await
}

#[tokio::test]
async fn v1_get_task_dag_rejects_unspecified_mode_and_zero_depth() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;

    let unspecified_mode = server
        .client
        .task()
        .get_task_dag(pb::GetTaskDagRequest {
            id: "FOO-0001".to_string(),
            depth: None,
            status: pb::TaskStatusFilter::All as i32,
            mode: pb::TaskDagMode::Unspecified as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(unspecified_mode)?.code(), Code::InvalidArgument);

    let zero_depth = server
        .client
        .task()
        .get_task_dag(pb::GetTaskDagRequest {
            id: "FOO-0001".to_string(),
            depth: Some(0),
            status: pb::TaskStatusFilter::All as i32,
            mode: pb::TaskDagMode::BlockedBy as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(zero_depth)?.code(), Code::InvalidArgument);

    server.finish().await
}

#[tokio::test]
async fn v1_repeated_requests_apply_each_create_and_append() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let original_id = server.add_project_and_task().await?;
    let create = pb::CreateTaskRequest {
        request_id: None,
        project_id: "FOO".to_string(),
        content: Some(pb::create_task_request::Content::Shorthand(
            "repeated task / exercise independent mutations".to_string(),
        )),
        blocked_by: Vec::new(),
        effort: None,
        tags: Vec::new(),
        priority: None,
        group: None,
        fold_choice: None,
    };

    let first = server.client.task().create_task(create.clone()).await?;
    let repeated = server.client.task().create_task(create.clone()).await?;
    assert_eq!(first.id, "FOO-0002");
    assert_eq!(repeated.id, "FOO-0003");
    assert_ne!(repeated.id, first.id);

    let mut changed = create;
    changed.tags = vec!["changed".to_string()];
    let changed = server.client.task().create_task(changed).await?;
    assert_eq!(changed.id, "FOO-0004");

    let append = pb::UpdateTaskRequest {
        request_id: None,
        report: None,
        commits: Vec::new(),
        id: first.id.clone(),
        content: Some(pb::TaskContentEdit {
            content: Some(pb::task_content_edit::Content::Append(pb::AppendTaskBody {
                title: None,
                body: "additional /c repeated context".to_string(),
            })),
        }),
        blocked_by: None,
        effort: None,
        tags: None,
        priority: None,
        expected_revision: None,
        group: None,
        fold_choice: None,
    };
    server.client.task().update_task(append.clone()).await?;
    server.client.task().update_task(append).await?;
    let markdown = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: first.id })
        .await?;
    let Some(markdown) = markdown.record else {
        anyhow::bail!("updated task markdown response is missing");
    };
    assert_eq!(markdown.source.matches("repeated context").count(), 2);

    let complete = pb::CompleteTaskRequest {
        id: original_id,
        report: None,
        commits: Vec::new(),
        expected_revision: None,
    };
    let completed = server.client.task().complete_task(complete.clone()).await?;
    assert_eq!(
        completed
            .task
            .context("completion summary is missing")?
            .status,
        pb::TaskStatus::Done as i32
    );
    let error = server
        .client
        .task()
        .complete_task(complete)
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::FailedPrecondition);

    let mut list = task_list_request(None, None);
    list.status = Some(pb::TaskStatusFilter::All as i32);
    list.page_size = 256;
    let listed = server.client.task().list_tasks(list).await?;
    assert_eq!(listed.tasks.len(), 4);

    server.finish().await
}

#[tokio::test]
async fn v1_repeated_confirmed_requests_observe_current_task_state() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let deleted_id = server.add_task("delete target").await?;
    let delete = pb::DeleteTaskStart {
        id: deleted_id.clone(),
    };
    let prompt = RecordingPrompt::new(true);
    let deleted = server
        .client
        .task()
        .delete_task(delete.clone(), prompt.clone())
        .await?;
    let Some(delete_task_result::Outcome::Deleted(result)) = deleted.outcome else {
        anyhow::bail!("delete result is missing");
    };
    let summary = result.task.context("delete summary is missing")?;
    assert_eq!(summary.title, "delete target");
    assert_eq!(summary.status, pb::TaskStatus::Active as i32);
    assert_eq!(prompt.seen(), ["remove"]);
    let prompt = RecordingPrompt::new(true);
    let error = server
        .client
        .task()
        .delete_task(delete, prompt.clone())
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        pwf_client::confirmation::ConfirmedRequestError::Operation(status)
            if status.code() == Code::NotFound
    ));
    assert_eq!(prompt.seen(), Vec::<&str>::new());
    assert!(!server.task_path(&deleted_id).exists());
    let error = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: deleted_id })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::NotFound);

    let complete = pb::CompleteTaskRequest {
        id: task_id.clone(),
        ..Default::default()
    };
    server.client.task().complete_task(complete.clone()).await?;
    let activate = pb::ActivateTaskStart {
        id: task_id.clone(),
    };
    let prompt = RecordingPrompt::new(true);
    let activated = server
        .client
        .task()
        .activate_task(activate.clone(), prompt.clone())
        .await?;
    assert!(matches!(
        activated.outcome,
        Some(activate_task_result::Outcome::Activated(_))
    ));
    assert_eq!(prompt.seen(), ["activate"]);
    let prompt = RecordingPrompt::new(false);
    let active = server
        .client
        .task()
        .activate_task(activate.clone(), prompt.clone())
        .await?;
    assert!(matches!(
        active.outcome,
        Some(activate_task_result::Outcome::AlreadyActive(_))
    ));
    assert_eq!(prompt.seen(), Vec::<&str>::new());

    server.client.task().complete_task(complete).await?;
    let prompt = RecordingPrompt::new(false);
    let declined = server
        .client
        .task()
        .activate_task(activate, prompt.clone())
        .await?;
    assert!(matches!(
        declined.outcome,
        Some(activate_task_result::Outcome::Aborted(_))
    ));
    assert_eq!(prompt.seen(), ["activate"]);
    assert_eq!(
        task_record(&server, &task_id).await?.status,
        pb::TaskStatus::Done as i32
    );
    server.finish().await
}

#[tokio::test]
async fn v1_task_revisions_support_conditional_empty_updates() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let first = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: task_id.clone(),
        })
        .await?;
    let first = first.record.context("missing task record")?;
    assert_eq!(first.revision.len(), 64);

    let response = server
        .client
        .task()
        .update_task(pb::UpdateTaskRequest {
            request_id: None,
            report: None,
            commits: Vec::new(),
            id: task_id.clone(),
            content: None,
            blocked_by: None,
            effort: None,
            tags: None,
            priority: Some(pb::PriorityEdit {
                operation: Some(pb::priority_edit::Operation::Set(
                    pb::PriorityTier::High as i32,
                )),
            }),
            expected_revision: Some(first.revision.clone()),
            group: None,
            fold_choice: None,
        })
        .await?;
    assert_eq!(
        response.task.as_ref().map(|task| task.id.as_str()),
        Some(task_id.as_str())
    );

    let updated = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: task_id.clone(),
        })
        .await?;
    let data = updated.record.context("missing updated task record")?;
    assert_ne!(data.revision, first.revision);
    assert_eq!(data.priority, Some("high".to_string()));

    let stale = server
        .client
        .task()
        .update_task(pb::UpdateTaskRequest {
            request_id: None,
            report: None,
            commits: Vec::new(),
            id: task_id,
            content: None,
            blocked_by: None,
            effort: Some(pb::EffortEdit {
                operation: Some(pb::effort_edit::Operation::Set(pb::EffortTier::Low as i32)),
            }),
            tags: None,
            priority: None,
            expected_revision: Some(first.revision),
            group: None,
            fold_choice: None,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(stale)?.code(), Code::Aborted);

    server.finish().await
}

#[tokio::test]
async fn v1_task_list_cursor_binds_the_configured_default_cap() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    server.add_task("second transport task").await?;
    server.add_task("third transport task").await?;
    let config_path = server.root.path().join("config.toml");
    std::fs::write(&config_path, "default_list_page_size = 2\n")?;
    let mut request = task_list_request(None, None);
    request.all = false;
    request.page_size = 1;
    let first = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(first.tasks.len(), 1);
    assert_eq!(first.hidden, 1);
    request.page_token = Some(first.next_page_token.context("first page must continue")?);
    let second = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(second.tasks.len(), 1);
    assert_eq!(second.next_page_token, None);

    std::fs::write(&config_path, "default_list_page_size = 3\n")?;
    let error = server
        .client
        .task()
        .list_tasks(request.clone())
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::InvalidArgument);
    request.page_token = None;
    request.page_size = 0;
    let fresh = server.client.task().list_tasks(request).await?;
    assert_eq!(fresh.tasks.len(), 3);
    assert_eq!(fresh.hidden, 0);
    server.finish().await
}

#[tokio::test]
async fn v1_task_list_pages_are_bounded_and_query_bound() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    server.add_task("second transport task").await?;
    server.add_task("third transport task").await?;
    let mut request = task_list_request(None, None);
    request.page_size = 2;
    request.order = Some(pb::OrderSpec {
        field: pb::OrderField::Id as i32,
        direction: pb::OrderDirection::Asc as i32,
    });

    let first = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(
        first
            .tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["FOO-0001", "FOO-0002"]
    );
    let token = first.next_page_token.context("first page must continue")?;

    server.add_task("added between task-list pages").await?;

    request.page_token = Some(token.clone());
    let second = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(
        second
            .tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["FOO-0003"]
    );
    assert_eq!(second.next_page_token, None);
    let replay = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(replay, second);
    let fresh = server
        .client
        .task()
        .list_tasks(task_list_request(None, None))
        .await?;
    assert_eq!(fresh.tasks.len(), 4);

    request.page_token = Some(token);
    request.order = Some(pb::OrderSpec {
        field: pb::OrderField::Id as i32,
        direction: pb::OrderDirection::Desc as i32,
    });
    let changed = server.client.task().list_tasks(request).await.unwrap_err();
    assert_eq!(rpc_status(changed)?.code(), Code::InvalidArgument);

    let mut oversized = task_list_request(None, None);
    oversized.page_size = 257;
    let oversized = server
        .client
        .task()
        .list_tasks(oversized)
        .await
        .unwrap_err();
    assert_eq!(rpc_status(oversized)?.code(), Code::InvalidArgument);

    server.finish().await
}

#[tokio::test]
async fn task_list_summary_omits_detailed_payload() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let mut request = task_list_request(None, None);
    let detailed = server.client.task().list_tasks(request.clone()).await?;
    request.detail = pb::ListDetail::Summary as i32;
    let summary = server.client.task().list_tasks(request).await?;
    let record = task_record(&server, &detailed.tasks[0].id).await?;
    assert_eq!(
        detailed.tasks[0].source.as_deref(),
        Some(record.source.as_str())
    );
    assert_eq!(detailed.tasks[0].created_at, record.created_at);
    assert_eq!(detailed.tasks[0].body, record.body);
    let mut expected = detailed.tasks;
    for task in &mut expected {
        task.source = None;
        task.created_at = None;
        task.completed_at = None;
        task.commits = None;
        task.body.clear();
        task.project_path = None;
        task.launch_issues.clear();
        task.blocked_by.clear();
        task.blocked_by_statuses.clear();
        task.blocked_by_issues.clear();
        task.attachments = None;
    }
    assert_eq!(summary.tasks, expected);
    server.finish().await
}

#[tokio::test]
async fn task_content_lists_cap_before_reading_bodies_and_keep_summary_locations()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    for number in 1..=60 {
        let id = format!("FOO-{number:04}");
        let mut source =
            format!("---\nid: {id}\ntitle: Task {number}\nstatus: active\n---\n").into_bytes();
        source.extend_from_slice(if number <= 10 { b"\xff" } else { b"Saved body" });
        std::fs::write(server.task_path(&id), source)?;
    }
    let mut request = task_list_request(None, None);
    request.all = false;
    request.number = Some(50);
    request.page_size = 50;
    request.detail = pb::ListDetail::Summary as i32;
    tokio::time::timeout(Duration::from_secs(2), async {
        while server
            .client
            .task()
            .list_tasks(request.clone())
            .await?
            .hidden
            != 10
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    for detail in [pb::ListDetail::Preview, pb::ListDetail::Detailed] {
        request.detail = detail as i32;
        let listed = server.client.task().list_tasks(request.clone()).await?;
        assert_eq!(listed.tasks.len(), 50);
        assert_eq!(listed.hidden, 10);
        assert_eq!(listed.next_page_token, None);
        assert_eq!(listed.tasks.first().unwrap().id, "FOO-0060");
        assert_eq!(listed.tasks.last().unwrap().id, "FOO-0011");
        for task in listed.tasks {
            assert_eq!(task.body, "Saved body");
            let expected_source = (detail == pb::ListDetail::Detailed)
                .then(|| std::fs::read_to_string(server.task_path(&task.id)))
                .transpose()?;
            assert_eq!(task.source, expected_source);
            assert_eq!(task.file_path, server.task_path(&task.id).to_string_lossy());
        }
    }
    request.detail = pb::ListDetail::Summary as i32;
    request.order = Some(pb::OrderSpec {
        field: pb::OrderField::Id as i32,
        direction: pb::OrderDirection::Asc as i32,
    });
    let summaries = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(summaries.tasks.len(), 50);
    assert_eq!(summaries.tasks[0].id, "FOO-0001");
    assert_eq!(
        summaries.tasks[0].file_path,
        server.task_path("FOO-0001").to_string_lossy()
    );
    assert_eq!(summaries.tasks[0].body, "");
    for detail in [pb::ListDetail::Preview, pb::ListDetail::Detailed] {
        request.detail = detail as i32;
        assert!(
            server
                .client
                .task()
                .list_tasks(request.clone())
                .await
                .is_err()
        );
    }
    server.finish().await
}

#[tokio::test]
async fn task_list_preview_preserves_paginated_contents_without_duplicate_source()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let blocker = server.add_project_and_task().await?;
    server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "Preview target /g Preserve the body and metadata".into(),
            )),
            blocked_by: vec![blocker],
            ..Default::default()
        })
        .await?;
    let mut client =
        TaskServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    let mut request = task_list_request(None, None);
    request.page_size = 1;
    let detailed = client.list_tasks(request.clone()).await?.into_inner();
    assert!(
        detailed.tasks[0]
            .source
            .as_ref()
            .is_some_and(|source| !source.is_empty())
    );
    assert_eq!(detailed.tasks[0].blocked_by_statuses.len(), 1);
    let detailed_token = detailed.next_page_token.clone();
    request.detail = pb::ListDetail::Preview as i32;
    let preview = client.list_tasks(request.clone()).await?.into_inner();
    assert_eq!(preview.detail, pb::ListDetail::Preview as i32);
    let mut expected = detailed.tasks;
    expected[0].source = None;
    expected[0].blocked_by_statuses.clear();
    assert_eq!(preview.tasks, expected);
    assert!(
        preview.tasks[0]
            .body
            .contains("Preserve the body and metadata")
    );
    request.page_token = preview.next_page_token;
    let next = client.list_tasks(request.clone()).await?.into_inner();
    assert_eq!(next.tasks.len(), 1);
    assert_eq!(next.tasks[0].id, "FOO-0001");
    assert!(next.tasks[0].source.is_none());
    assert_ne!(next.tasks[0].body, "");
    assert!(next.next_page_token.is_none());
    request.page_token = detailed_token;
    let changed = client.list_tasks(request).await.unwrap_err();
    assert_eq!(changed.code(), Code::InvalidArgument);
    server.finish().await
}

#[tokio::test]
async fn task_index_observes_server_writes_and_refreshes_external_edits() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let id = server.add_project_and_task().await?;
    let mut request = task_list_request(None, None);
    request.detail = pb::ListDetail::Summary as i32;
    let first = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(first.tasks.len(), 1);
    server
        .client
        .task()
        .update_task(pb::UpdateTaskRequest {
            id: id.clone(),
            content: Some(pb::TaskContentEdit {
                content: Some(pb::task_content_edit::Content::Title("server title".into())),
            }),
            ..Default::default()
        })
        .await?;
    let updated = server.client.task().list_tasks(request.clone()).await?;
    assert_eq!(updated.tasks[0].heading, "server title");
    let added_id = server.add_task("another task").await?;
    let added = server.client.task().list_tasks(request.clone()).await?;
    assert!(added.tasks.iter().any(|task| task.id == added_id));
    let path = server.task_path(&id);
    let modified = std::fs::metadata(&path)?.modified()?;
    std::fs::write(
        &path,
        format!("---\nid: {id}\ntitle: external title\nstatus: backlog\n---\nexternal body"),
    )?;
    std::fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    tokio::time::timeout(Duration::from_secs(2), async {
        while server
            .client
            .task()
            .list_tasks(request.clone())
            .await?
            .tasks
            .iter()
            .any(|task| task.id == id)
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok::<(), anyhow::Error>(())
    })
    .await??;
    let task = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id: id.clone() })
        .await?;
    assert_eq!(task.title.as_ref(), "external title");
    assert_eq!(task.status, pwf_models::task::TaskStatus::Backlog);
    std::fs::remove_file(path)?;
    let error = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::NotFound);
    server.finish().await
}

#[tokio::test]
async fn task_list_evicted_snapshot_returns_invalid_argument() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    server.add_task("second task").await?;
    let mut request = task_list_request(None, None);
    request.page_size = 1;
    let first = server.client.task().list_tasks(request.clone()).await?;
    for _ in 0..16 {
        server.client.task().list_tasks(request.clone()).await?;
    }
    request.page_token = first.next_page_token;
    let error = server.client.task().list_tasks(request).await.unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::InvalidArgument);
    server.finish().await
}

#[tokio::test]
async fn task_priority_round_trips_through_supported_rpcs() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let invalid = server
        .add_task_with_priority(
            "invalid priority transport task",
            Some(pb::PriorityTier::Unspecified),
        )
        .await
        .unwrap_err();
    assert_eq!(rpc_status(invalid)?.code(), Code::InvalidArgument);
    let task_id = server
        .add_task_with_priority("priority transport task", Some(pb::PriorityTier::Highest))
        .await?;
    assert_eq!(task_id, "FOO-0002");

    let invalid = server
        .client
        .task()
        .update_task(priority_update(&task_id, None))
        .await
        .unwrap_err();
    assert_eq!(rpc_status(invalid)?.code(), Code::InvalidArgument);

    let invalid = server
        .client
        .task()
        .list_tasks(task_list_request(Some(100_001), None))
        .await
        .unwrap_err();
    assert_eq!(rpc_status(invalid)?.code(), Code::InvalidArgument);

    let listed = server
        .client
        .task()
        .list_tasks(task_list_request(None, Some(pb::PriorityTier::Highest)))
        .await?;
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(listed.tasks[0].id, task_id);
    assert_eq!(
        listed.tasks[0].priority,
        Some(pb::PriorityTier::Highest as i32)
    );

    server
        .client
        .task()
        .update_task(priority_update(
            &task_id,
            Some(pb::priority_edit::Operation::Set(
                pb::PriorityTier::Medium as i32,
            )),
        ))
        .await?;
    let data = task_record(&server, &task_id).await?;
    assert_eq!(data.priority, Some("medium".to_string()));

    server
        .client
        .task()
        .update_task(priority_update(
            &task_id,
            Some(pb::priority_edit::Operation::Clear(pb::ClearField {})),
        ))
        .await?;
    let data = task_record(&server, &task_id).await?;
    assert_eq!(data.priority, None);

    server.finish().await
}

#[tokio::test]
async fn generated_client_maps_validation_and_not_found_statuses() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;

    let invalid = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: String::new(),
            status: ProjectStatusFilter::ActiveOnly as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(invalid)?.code(), Code::InvalidArgument);

    let missing = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: "BAR".to_string(),
            status: ProjectStatusFilter::ActiveOnly as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(missing)?.code(), Code::NotFound);

    let oversized_collection = server
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            request_id: None,
            project_id: "FOO".to_string(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "bounded collection".to_string(),
            )),
            blocked_by: Vec::new(),
            effort: None,
            tags: (0..65).map(|index| format!("tag-{index}")).collect(),
            priority: None,
            group: None,
            fold_choice: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        rpc_status(oversized_collection)?.code(),
        Code::InvalidArgument
    );

    server.finish().await
}

#[tokio::test]
async fn project_source_update_round_trips_through_the_generated_client() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let source_value = server.root.path().join("updated-project");
    let source_value = source_value.to_string_lossy().into_owned();
    let request = pb::UpdateProjectRequest {
        snapshot_enabled: None,
        landing: None,
        obsidian_vault: None,
        id: "FOO".to_string(),
        source_value: Some(pb::StringPatchField {
            operation: Some(pb::string_patch_field::Operation::Set(source_value.clone())),
        }),
    };

    server
        .client
        .project()
        .update_project(request.clone())
        .await?;
    server.client.project().update_project(request).await?;

    let project = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: "FOO".to_string(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    assert_eq!(project.source_value, Some(source_value));

    server
        .client
        .project()
        .update_project(pb::UpdateProjectRequest {
            snapshot_enabled: None,
            landing: None,
            obsidian_vault: None,
            id: "FOO".to_string(),
            source_value: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
            }),
        })
        .await?;
    let cleared = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: "FOO".to_string(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    assert_eq!(cleared.source_kind, None);
    assert_eq!(cleared.source_value, None);

    for id in ["FOO", "MISS"] {
        let result = server
            .client
            .project()
            .update_project(pb::UpdateProjectRequest {
                id: id.to_string(),
                snapshot_enabled: Some(true),
                ..Default::default()
            })
            .await;
        if id == "MISS" {
            assert_eq!(rpc_status(result.unwrap_err())?.code(), Code::NotFound);
        } else {
            result?;
            let updated = server
                .client
                .project()
                .get_project(pb::GetProjectRequest {
                    project: id.to_string(),
                    status: ProjectStatusFilter::IncludingPaused as i32,
                })
                .await?;
            assert!(updated.snapshot_enabled);
            assert_eq!(updated.source_value, None);
        }
    }

    let missing = server
        .client
        .project()
        .update_project(pb::UpdateProjectRequest {
            snapshot_enabled: None,
            landing: None,
            obsidian_vault: None,
            id: "MISS".to_string(),
            source_value: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Set(
                    "/work/missing".to_string(),
                )),
            }),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(missing)?.code(), Code::NotFound);

    server.finish().await
}

struct VaultPrompt {
    vault: String,
}
impl ConfirmationPrompt for VaultPrompt {
    type Error = std::io::Error;
    fn confirm(
        &self,
        confirmation: &Confirmation,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let Confirmation::DeleteTask(confirmation) = confirmation else {
            return std::future::ready(Err(std::io::Error::other("expected delete preflight")));
        };
        assert_eq!(
            confirmation.obsidian_vault.as_deref(),
            Some(self.vault.as_str())
        );
        assert_eq!(
            confirmation.trash_folder.as_deref(),
            Some(
                std::path::Path::new(&self.vault)
                    .join(".trash")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        std::future::ready(Ok(false))
    }
}

#[tokio::test]
async fn registered_vault_round_trips_and_drives_delete_preflight() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let task_id = server.add_project_and_task().await?;
    let vault = server.root.path().join("registered-vault");
    std::fs::create_dir_all(vault.join(".trash"))?;
    let vault = vault.to_string_lossy().into_owned();
    server
        .client
        .project()
        .update_project(pb::UpdateProjectRequest {
            snapshot_enabled: None,
            landing: None,
            id: "FOO".into(),
            source_value: None,
            obsidian_vault: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Set(vault.clone())),
            }),
        })
        .await?;
    let project = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: "FOO".into(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    assert_eq!(project.obsidian_vault.as_deref(), Some(vault.as_str()));
    let result = server
        .client
        .task()
        .delete_task(pb::DeleteTaskStart { id: task_id }, VaultPrompt { vault })
        .await?;
    assert!(matches!(
        result.outcome,
        Some(delete_task_result::Outcome::Aborted(_))
    ));
    server
        .client
        .project()
        .update_project(pb::UpdateProjectRequest {
            snapshot_enabled: None,
            landing: None,
            id: "FOO".into(),
            source_value: None,
            obsidian_vault: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
            }),
        })
        .await?;
    let cleared = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: "FOO".into(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    assert_eq!(cleared.obsidian_vault, None);
    assert_eq!(cleared.source_value, project.source_value);
    server.finish().await
}

#[tokio::test]
async fn session_snippets_resolve_and_report_invalid_requests_over_rpc() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let task_id = server.add_project_and_task().await?;
    std::fs::write(
        server.root.path().join("session.toml"),
        "[snippets]\ng = 'grill me.'\nr = 'review first.'\n",
    )?;
    let mut client =
        SessionServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    let mut request = pb::SessionRequest {
        task_ids: vec![task_id],
        snippet_ids: vec!["r".to_string(), "g".to_string()],
        pushed_prompt: Some("extra context".to_string()),
        ..Default::default()
    };
    let response = client
        .plan_session(plan_request(&request))
        .await?
        .into_inner();
    let launch = response
        .plan
        .context("missing plan")?
        .launch
        .context("missing launch")?;
    assert!(launch.prompt.starts_with("<pwf_session_context>\nextra context\n\nreview first.\n\ngrill me.\n</pwf_session_context>\n\n<pwf_task>"));
    for (id, prefix) in [
        ("missing", None),
        ("invalid,id", None),
        ("g", Some("x".repeat(2000))),
    ] {
        request.snippet_ids = vec![id.to_string()];
        request.pushed_prompt = prefix;
        let error = client
            .plan_session(plan_request(&request))
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument, "{error}");
    }
    server.finish().await
}

#[tokio::test]
async fn session_accounts_select_their_program_and_report_invalid_requests_over_rpc()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let task_id = server.add_project_and_task().await?;
    std::fs::write(
        server.root.path().join("session.toml"),
        "[accounts.claude]\nalt = 'claude-alt'\n",
    )?;
    let mut client =
        SessionServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    let mut request = pb::SessionRequest {
        task_ids: vec![task_id],
        agent: Agent::Claude as i32,
        account: Some("alt".to_string()),
        ..Default::default()
    };
    let response = client
        .plan_session(plan_request(&request))
        .await?
        .into_inner();
    let launch = response
        .plan
        .context("missing plan")?
        .launch
        .context("missing launch")?;
    let resolved = launch.resolved_agent.context("missing resolved agent")?;
    assert_eq!(resolved.account.as_deref(), Some("alt"));
    assert_eq!(resolved.program, "claude-alt");
    for (agent, account) in [(Agent::Claude, "missing"), (Agent::Unspecified, "alt")] {
        request.agent = agent as i32;
        request.account = Some(account.to_string());
        let error = client
            .plan_session(plan_request(&request))
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument, "{error}");
    }
    server.finish().await
}

#[tokio::test]
async fn session_planning_classifies_task_failures_over_rpc() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let task_id = server.add_project_and_task().await?;
    let mut client =
        SessionServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    server
        .client
        .task()
        .complete_task(pb::CompleteTaskRequest {
            id: task_id.clone(),
            ..Default::default()
        })
        .await?;
    for (id, expected) in [
        ("FOO-9999", Code::NotFound),
        ("XYZ-0001", Code::NotFound),
        (task_id.as_str(), Code::FailedPrecondition),
    ] {
        let error = client
            .plan_session(plan_request(&pb::SessionRequest {
                task_ids: vec![id.to_string()],
                ..Default::default()
            }))
            .await
            .unwrap_err();
        assert_eq!(error.code(), expected, "{id}: {error}");
    }
    server.finish().await
}

#[tokio::test]
async fn generated_client_preserves_delete_and_session_confirmation_flows() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let second_task_id = server.add_task("second transport task").await?;

    let remove_prompt = RecordingPrompt::new(false);
    let remove_result = server
        .client
        .task()
        .delete_task(
            pb::DeleteTaskStart {
                id: task_id.clone(),
            },
            remove_prompt.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(
        remove_result.outcome,
        Some(delete_task_result::Outcome::Aborted(_))
    ));
    assert_eq!(remove_prompt.seen(), ["remove"]);

    let session_prompt = RecordingPrompt::new(false);
    let request = pb::DispatchSessionStart {
        session: Some(pb::SessionRequest {
            task_ids: vec![second_task_id.clone(), task_id.clone()],
            agent: Agent::Codex as i32,
            effort: SessionEffort::High as i32,
            ..Default::default()
        }),
    };
    let session_result = server
        .client
        .task()
        .dispatch_session(request, session_prompt.clone())
        .await
        .unwrap();
    assert!(matches!(
        session_result.outcome,
        Some(dispatched_session::Outcome::Aborted(_))
    ));
    assert_eq!(session_prompt.seen(), ["session"]);

    let delete_result = server
        .client
        .task()
        .delete_task(
            pb::DeleteTaskStart {
                id: second_task_id.clone(),
            },
            RecordingPrompt::new(true),
        )
        .await
        .unwrap();
    assert!(matches!(
        delete_result.outcome,
        Some(delete_task_result::Outcome::Deleted(_))
    ));
    let missing = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: second_task_id })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(missing)?.code(), Code::NotFound);

    server.finish().await
}

#[tokio::test]
async fn generated_client_preserves_note_removal_confirmation_flow() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let added = server
        .client
        .note()
        .add_note(pb::AddNoteRequest {
            project_id: "FOO".to_string(),
            title: "transport note".to_string(),
            content: "Exercise note confirmation over the real transport.".to_string(),
            domain: None,
            tags: Vec::new(),
            sources: Vec::new(),
            verified: Some("2026-09-08".to_string()),
            date: None,
        })
        .await?;
    assert_eq!(added.id, "FOO-NOTE-0001");

    let decline_prompt = RecordingPrompt::new(false);
    let declined = server
        .client
        .note()
        .delete_note(
            pb::DeleteNoteStart {
                project_id: "FOO".to_string(),
                selector: "1".to_string(),
            },
            decline_prompt.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(
        declined.outcome,
        Some(delete_note_result::Outcome::Aborted(ref note))
            if note.id == "FOO-NOTE-0001"
    ));
    assert_eq!(decline_prompt.seen(), ["note-remove"]);
    let listed = server
        .client
        .note()
        .list_notes(pb::ListNotesRequest {
            project_id: "FOO".to_string(),
            limit_kind: pb::NoteListLimitKind::Default as i32,
            limit: 0,
        })
        .await?;
    assert_eq!(listed.notes.len(), 1);
    assert!(listed.notes[0].is_verified);

    let accept_prompt = RecordingPrompt::new(true);
    let deleted = server
        .client
        .note()
        .delete_note(
            pb::DeleteNoteStart {
                project_id: "FOO".to_string(),
                selector: "1".to_string(),
            },
            accept_prompt.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(
        deleted.outcome,
        Some(delete_note_result::Outcome::Deleted(ref note))
            if note.id == "FOO-NOTE-0001"
                && note.project == "foo-bar"
                && note.title == "transport note"
    ));
    assert_eq!(accept_prompt.seen(), ["note-remove"]);
    let listed = server
        .client
        .note()
        .list_notes(pb::ListNotesRequest {
            project_id: "FOO".to_string(),
            limit_kind: pb::NoteListLimitKind::Default as i32,
            limit: 0,
        })
        .await?;
    assert_eq!(listed.notes, Vec::<pb::ListedNote>::new());

    server.finish().await
}

#[tokio::test]
async fn generated_client_backlogs_tasks_and_activates_without_a_prompt() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let id = server.add_project_and_task().await?;
    let mut client =
        TaskServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    let original = task_record(&server, &id).await?;
    let response = client
        .backlog_task(pb::BacklogTaskRequest { id: id.clone() })
        .await?
        .into_inner();
    let Some(pb::backlog_task_response::Outcome::Backlogged(result)) = response.outcome else {
        anyhow::bail!("backlog outcome is missing");
    };
    assert_eq!(
        result.task.context("missing summary")?.status,
        pb::TaskStatus::Backlog as i32
    );
    let backlogged = task_record(&server, &id).await?;
    assert_eq!(backlogged.body, original.body);
    assert_eq!(backlogged.created_at, original.created_at);
    assert_eq!(backlogged.completed_at, None);
    assert_eq!(
        server
            .client
            .task()
            .get_task(pb::GetTaskRequest { id: id.clone() })
            .await?
            .status
            .as_str(),
        "backlog"
    );
    let repeated = client
        .backlog_task(pb::BacklogTaskRequest { id: id.clone() })
        .await?
        .into_inner();
    assert!(matches!(
        repeated.outcome,
        Some(pb::backlog_task_response::Outcome::AlreadyBacklogged(_))
    ));
    assert_eq!(
        task_record(&server, &id).await?.revision,
        backlogged.revision
    );

    for (filter, count) in [
        (None, 0),
        (Some(pb::TaskStatusFilter::Backlog), 1),
        (Some(pb::TaskStatusFilter::All), 1),
    ] {
        let listed = client
            .list_tasks(pb::ListTasksRequest {
                status: filter.map(|status| status as i32),
                detail: pb::ListDetail::Summary as i32,
                folding: pb::TaskListFolding::Flat as i32,
                ..Default::default()
            })
            .await?
            .into_inner();
        assert_eq!(listed.tasks.len(), count);
    }
    for (invalid_id, code) in [
        ("invalid", Code::InvalidArgument),
        ("FOO-9999", Code::NotFound),
        ("XYZ-0001", Code::NotFound),
    ] {
        let error = client
            .backlog_task(pb::BacklogTaskRequest {
                id: invalid_id.to_string(),
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    let prompt = RecordingPrompt::new(false);
    let result = server
        .client
        .task()
        .activate_task(pb::ActivateTaskStart { id: id.clone() }, prompt.clone())
        .await?;
    assert!(matches!(
        result.outcome,
        Some(activate_task_result::Outcome::Activated(_))
    ));
    assert_eq!(prompt.seen(), Vec::<&str>::new());
    assert_eq!(
        task_record(&server, &id).await?.status,
        pb::TaskStatus::Active as i32
    );

    client
        .complete_task(pb::CompleteTaskRequest {
            id: id.clone(),
            ..Default::default()
        })
        .await?;
    let closed = task_record(&server, &id).await?;
    let error = client
        .backlog_task(pb::BacklogTaskRequest { id: id.clone() })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert_eq!(task_record(&server, &id).await?, closed);
    server.finish().await
}

#[tokio::test]
async fn generated_client_preserves_activate_confirmation_flow() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;

    server
        .client
        .task()
        .complete_task(pb::CompleteTaskRequest {
            id: task_id.clone(),
            report: None,
            commits: vec!["a..b".to_string()],
            expected_revision: None,
        })
        .await
        .unwrap();
    let activate_prompt = RecordingPrompt::new(false);
    let declined = server
        .client
        .task()
        .activate_task(
            pb::ActivateTaskStart {
                id: task_id.clone(),
            },
            activate_prompt.clone(),
        )
        .await
        .unwrap();
    assert!(matches!(
        declined.outcome,
        Some(activate_task_result::Outcome::Aborted(_))
    ));
    assert_eq!(activate_prompt.seen(), ["activate"]);

    let activated = server
        .client
        .task()
        .activate_task(
            pb::ActivateTaskStart {
                id: task_id.clone(),
            },
            RecordingPrompt::new(true),
        )
        .await
        .unwrap();
    assert!(matches!(
        activated.outcome,
        Some(activate_task_result::Outcome::Activated(_))
    ));
    let read = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: task_id })
        .await
        .unwrap();
    assert!(read.record.is_some());

    server.finish().await
}

#[tokio::test]
async fn remove_wait_does_not_hold_the_writer_lock_and_accepting_stale_preflight_aborts()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let (sender, mut remove) = server.open_remove_confirmation(&task_id).await?;

    tokio::time::timeout(
        TEST_TIMEOUT,
        server.client.task().update_task(priority_update(
            &task_id,
            Some(pb::priority_edit::Operation::Set(
                pb::PriorityTier::Medium as i32,
            )),
        )),
    )
    .await??;
    sender
        .send(pb::DeleteTaskRequest {
            value: Some(pb::delete_task_request::Value::Decision(
                pb::ConfirmationDecision { confirmed: true },
            )),
        })
        .await?;

    let status = remove.message().await.unwrap_err();

    assert_eq!(status.code(), Code::Aborted);
    assert_eq!(
        task_record(&server, &task_id).await?.priority,
        Some("medium".to_string())
    );
    assert!(
        !server
            .root
            .path()
            .join("notes/.trash")
            .join(format!("{task_id}.md"))
            .exists()
    );
    assert_eq!(
        std::fs::read_to_string(server.root.path().join("notes/foo-bar/foo-bar.md"))?,
        "---\nid: foo\ntitle: foo-bar\n---\n"
    );

    server.finish().await
}

#[tokio::test]
async fn activate_wait_does_not_hold_the_writer_lock_and_accepting_stale_preflight_aborts()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    server
        .client
        .task()
        .complete_task(pb::CompleteTaskRequest {
            id: task_id.clone(),
            report: None,
            commits: Vec::new(),
            expected_revision: None,
        })
        .await?;
    let (sender, mut activate) = server.open_activate_confirmation(&task_id).await?;

    let created = tokio::time::timeout(
        TEST_TIMEOUT,
        server.add_task("writer completed while activate waited"),
    )
    .await??;
    let task_path = server.closed_task_path(&task_id);
    let external = format!("{}\nexternal edit\n", std::fs::read_to_string(&task_path)?);
    std::fs::write(&task_path, &external)?;
    sender
        .send(pb::ActivateTaskRequest {
            value: Some(pb::activate_task_request::Value::Decision(
                pb::ConfirmationDecision { confirmed: true },
            )),
        })
        .await?;

    let status = activate.message().await.unwrap_err();

    assert_eq!(status.code(), Code::Aborted);
    assert_eq!(std::fs::read_to_string(task_path)?, external);
    assert_eq!(
        std::fs::read_to_string(server.root.path().join("notes/foo-bar/foo-bar.md"))?,
        "---\nid: foo\ntitle: foo-bar\n---\n"
    );
    server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: created })
        .await?;

    server.finish().await
}

#[tokio::test]
async fn session_wait_does_not_hold_the_writer_lock_and_accepting_stale_preflight_aborts()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let (sender, mut session) = server.open_session_confirmation(&task_id).await?;

    tokio::time::timeout(
        TEST_TIMEOUT,
        server.client.task().update_task(priority_update(
            &task_id,
            Some(pb::priority_edit::Operation::Set(
                pb::PriorityTier::Medium as i32,
            )),
        )),
    )
    .await??;
    sender
        .send(pb::DispatchSessionRequest {
            value: Some(pb::dispatch_session_request::Value::Decision(
                pb::ConfirmationDecision { confirmed: true },
            )),
        })
        .await?;

    let status = session.message().await.unwrap_err();

    assert_eq!(status.code(), Code::Aborted);
    assert_eq!(
        task_record(&server, &task_id).await?.priority,
        Some("medium".to_string())
    );

    server.finish().await
}

#[tokio::test]
async fn closing_confirmation_stream_before_decision_cancels_without_removing_task()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let (sender, mut remove) = server.open_remove_confirmation(&task_id).await?;

    drop(sender);

    let status = remove.message().await.unwrap_err();
    assert_eq!(status.code(), Code::Cancelled);
    server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: task_id })
        .await
        .unwrap();

    server.finish().await
}

#[tokio::test]
async fn health_and_reflection_use_local_ipc_and_requests_are_bounded() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let channel = server.channel().await?;

    let healthy = HealthClient::new(channel.clone())
        .check(HealthCheckRequest {
            service: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(healthy.status, ServingStatus::Serving as i32);

    let response =
        reflection_response(&channel, MessageRequest::ListServices(String::new())).await?;
    let MessageResponse::ListServicesResponse(services) = response else {
        anyhow::bail!("reflection returned the wrong service-list response kind");
    };
    let service_names = services
        .service
        .into_iter()
        .map(|service| service.name)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        service_names,
        BTreeSet::from([
            "grpc.health.v1.Health".to_string(),
            "grpc.reflection.v1.ServerReflection".to_string(),
            "pwf.v1.NoteService".to_string(),
            "pwf.v1.ProjectService".to_string(),
            "pwf.v1.SessionService".to_string(),
            "pwf.v1.SettingsService".to_string(),
            "pwf.v1.TaskGroupService".to_string(),
            "pwf.v1.TaskService".to_string(),
        ])
    );

    let response = reflection_response(
        &channel,
        MessageRequest::FileContainingSymbol("pwf.v1.ProjectService".to_string()),
    )
    .await?;
    let MessageResponse::FileDescriptorResponse(descriptors) = response else {
        anyhow::bail!("reflection returned the wrong response kind");
    };
    assert!(
        descriptors
            .file_descriptor_proto
            .iter()
            .any(|descriptor| !descriptor.is_empty())
    );

    let oversized = NoteServiceClient::with_interceptor(channel, server::ReleaseRequest)
        .add_note(Request::new(pb::AddNoteRequest {
            project_id: "FOO".to_string(),
            title: "oversized".to_string(),
            content: "x".repeat(70 * 1024),
            domain: None,
            tags: Vec::new(),
            sources: Vec::new(),
            verified: None,
            date: None,
        }))
        .await
        .unwrap_err();
    assert_eq!(oversized.code(), Code::OutOfRange);

    server.finish().await
}

#[tokio::test]
async fn shutdown_publishes_not_serving_and_bounds_an_unanswered_stream() -> anyhow::Result<()> {
    let mut server = TestServer::start(Duration::from_millis(100)).await?;
    let task_id = server.add_project_and_task().await?;
    let channel = server.channel().await?;

    let mut health = HealthClient::new(channel.clone())
        .watch(Request::new(HealthCheckRequest {
            service: String::new(),
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        health.message().await.unwrap().unwrap().status,
        ServingStatus::Serving as i32
    );

    let (_sender, _remove) = server.open_remove_confirmation(&task_id).await?;

    server.begin_shutdown()?;
    server.wait_for(ServerState::NotServing).await?;
    assert_eq!(
        health.message().await.unwrap().unwrap().status,
        ServingStatus::NotServing as i32
    );
    server.finish().await
}

fn session_request(task_id: &str) -> pb::DispatchSessionStart {
    session_request_for_agent(task_id, Agent::Codex)
}

fn session_request_for_agent(task_id: &str, agent: Agent) -> pb::DispatchSessionStart {
    pb::DispatchSessionStart {
        session: Some(pb::SessionRequest {
            task_ids: vec![task_id.to_string()],
            pushed_prompt: None,
            snippet_ids: Vec::new(),
            agent: agent as i32,
            account: None,
            model_override: None,
            effort: SessionEffort::High as i32,
        }),
    }
}

fn plan_request(session: &pb::SessionRequest) -> pb::PlanSessionRequest {
    pb::PlanSessionRequest {
        session: Some(session.clone()),
    }
}

#[tokio::test]
async fn session_setup_reads_validate_and_report_absent_setups() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let tasks = server.client.task();
    let absent = tasks
        .get_session_setup(pb::GetSessionSetupRequest {
            task_id: "foo1".to_string(),
            wait_seconds: 1,
        })
        .await?;
    assert_eq!(absent.setup, None);
    let invalid = tasks
        .get_session_setup(pb::GetSessionSetupRequest {
            task_id: "not a task".to_string(),
            wait_seconds: 0,
        })
        .await
        .err()
        .map(rpc_status)
        .transpose()?;
    assert_eq!(
        invalid.map(|status| status.code()),
        Some(Code::InvalidArgument)
    );
    server.finish().await
}

async fn start_session_setup(
    tasks: &pwf_client::task::TaskClient,
    task_ids: &[&str],
    log_path: &str,
) -> anyhow::Result<pb::report_session_setup_started_response::Outcome> {
    tasks
        .report_session_setup_started(pb::ReportSessionSetupStartedRequest {
            task_ids: task_ids.iter().map(ToString::to_string).collect(),
            log_path: log_path.to_string(),
        })
        .await?
        .outcome
        .context("the setup start response has no outcome")
}

async fn started_session_setup_id(
    tasks: &pwf_client::task::TaskClient,
    task_ids: &[&str],
    log_path: &str,
) -> anyhow::Result<String> {
    match start_session_setup(tasks, task_ids, log_path).await? {
        pb::report_session_setup_started_response::Outcome::Started(started) => {
            Ok(started.setup_id)
        }
        pb::report_session_setup_started_response::Outcome::AlreadyRunning(_) => {
            anyhow::bail!("expected the setup to start")
        }
    }
}

async fn finish_session_setup(
    tasks: &pwf_client::task::TaskClient,
    task_ids: &[&str],
    setup_id: &str,
    outcome: pb::report_session_setup_finished_request::Outcome,
) -> Result<(), ClientError> {
    tasks
        .report_session_setup_finished(pb::ReportSessionSetupFinishedRequest {
            task_ids: task_ids.iter().map(ToString::to_string).collect(),
            setup_id: setup_id.to_string(),
            outcome: Some(outcome),
        })
        .await
}

async fn read_session_setup_state(
    tasks: &pwf_client::task::TaskClient,
    task_id: &str,
) -> anyhow::Result<Option<pb::session_setup::State>> {
    Ok(tasks
        .get_session_setup(pb::GetSessionSetupRequest {
            task_id: task_id.to_string(),
            wait_seconds: 0,
        })
        .await?
        .setup
        .and_then(|setup| setup.state))
}

fn failed_setup(exit_code: Option<i32>) -> pb::report_session_setup_finished_request::Outcome {
    pb::report_session_setup_finished_request::Outcome::Failed(pb::SessionSetupFailed { exit_code })
}

fn succeeded_setup() -> pb::report_session_setup_finished_request::Outcome {
    pb::report_session_setup_finished_request::Outcome::Succeeded(pb::SessionSetupSucceeded {})
}

#[tokio::test]
async fn reported_session_setups_are_read_back_per_task() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let tasks = server.client.task();
    let log_path = "/state/pwf/session-setups/foo1-foo2.log";
    let setup_id = started_session_setup_id(&tasks, &["foo1", "foo2"], log_path).await?;
    let read = |task_id: &str| {
        tasks.get_session_setup(pb::GetSessionSetupRequest {
            task_id: task_id.to_string(),
            wait_seconds: 0,
        })
    };
    let running = read("foo2").await?.setup.unwrap_or_default();
    assert!(matches!(
        running.state,
        Some(pb::session_setup::State::Running(_))
    ));
    assert_eq!(running.log_path, log_path);

    finish_session_setup(&tasks, &["foo1", "foo2"], &setup_id, failed_setup(Some(3))).await?;
    let failed = read("foo1").await?.setup.unwrap_or_default();
    assert_eq!(
        failed.state,
        Some(pb::session_setup::State::Failed(pb::SessionSetupFailed {
            exit_code: Some(3)
        }))
    );
    assert_eq!(failed.started_at, running.started_at);

    finish_session_setup(&tasks, &["foo3"], &setup_id, succeeded_setup()).await?;
    assert_eq!(read("foo3").await?.setup, None);

    let invalid = tasks
        .report_session_setup_finished(pb::ReportSessionSetupFinishedRequest {
            task_ids: vec!["foo1".to_string()],
            setup_id,
            outcome: None,
        })
        .await
        .err()
        .map(rpc_status)
        .transpose()?;
    assert_eq!(
        invalid.map(|status| status.code()),
        Some(Code::InvalidArgument)
    );
    server.finish().await
}

#[tokio::test]
async fn a_running_session_setup_blocks_another_and_ignores_a_finish_with_another_id()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let tasks = server.client.task();
    let setup_id = started_session_setup_id(&tasks, &["foo1"], "/state/first.log").await?;

    let second = start_session_setup(&tasks, &["foo1"], "/state/second.log").await?;
    assert_eq!(
        second,
        pb::report_session_setup_started_response::Outcome::AlreadyRunning(
            pb::SessionSetupAlreadyRunning {
                log_path: "/state/first.log".to_string()
            }
        )
    );

    finish_session_setup(&tasks, &["foo1"], "another-setup", succeeded_setup()).await?;
    assert!(matches!(
        read_session_setup_state(&tasks, "foo1").await?,
        Some(pb::session_setup::State::Running(_))
    ));

    finish_session_setup(&tasks, &["foo1"], &setup_id, succeeded_setup()).await?;
    assert!(matches!(
        read_session_setup_state(&tasks, "foo1").await?,
        Some(pb::session_setup::State::Succeeded(_))
    ));
    started_session_setup_id(&tasks, &["foo1"], "/state/third.log").await?;
    server.finish().await
}

#[tokio::test]
async fn a_session_setup_wait_returns_when_the_setup_finishes_mid_wait() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let tasks = server.client.task();
    let setup_id = started_session_setup_id(&tasks, &["foo1"], "/state/foo1.log").await?;
    let waiting_since = std::time::Instant::now();

    let (read, finished) = tokio::join!(
        tasks.get_session_setup(pb::GetSessionSetupRequest {
            task_id: "foo1".to_string(),
            wait_seconds: 15,
        }),
        async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            finish_session_setup(&tasks, &["foo1"], &setup_id, succeeded_setup()).await
        }
    );
    finished?;

    assert!(waiting_since.elapsed() < Duration::from_secs(10));
    assert!(matches!(
        read?.setup.and_then(|setup| setup.state),
        Some(pb::session_setup::State::Succeeded(_))
    ));
    server.finish().await
}

fn rpc_status(error: ClientError) -> anyhow::Result<Status> {
    match error {
        ClientError::Rpc(status)
        | ClientError::Unanswered(status)
        | ClientError::OutcomeUnknown { status, .. } => Ok(status),
        ClientError::InvalidTaskResponse(error) => Err(anyhow::Error::new(error)
            .context("expected an RPC status but received an invalid task response")),
        ClientError::InvalidTaskInspectionResponse(error) => Err(anyhow::Error::new(error)
            .context("expected an RPC status but received an invalid task inspection")),
        ClientError::InvalidTaskDagResponse(error) => Err(anyhow::Error::new(error)
            .context("expected an RPC status but received an invalid DAG response")),
        ClientError::InvalidTaskChangeResponse(error) => Err(anyhow::Error::new(error)
            .context("expected an RPC status but received an invalid task change")),
    }
}

async fn reflection_response(
    channel: &Channel,
    message_request: MessageRequest,
) -> anyhow::Result<MessageResponse> {
    let mut request = Request::new(tokio_stream::once(ServerReflectionRequest {
        host: String::new(),
        message_request: Some(message_request),
    }));
    request
        .metadata_mut()
        .insert("pwf-client-version", "999.0.0".parse()?);
    let response = ServerReflectionClient::new(channel.clone())
        .server_reflection_info(request)
        .await?;
    assert_eq!(
        response
            .metadata()
            .get("pwf-server-version")
            .context("missing response version")?,
        env!("CARGO_PKG_VERSION")
    );
    let mut reflection = response.into_inner();
    reflection
        .next()
        .await
        .context("reflection response stream is empty")??
        .message_response
        .context("reflection response message is missing")
}

#[tokio::test]
async fn add_vault_project_resolves_defaults_and_preserves_add_project_errors() -> anyhow::Result<()>
{
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let vault = server.root.path().join("vault");
    std::fs::create_dir_all(vault.join(".obsidian"))?;
    let request = pb::AddVaultProjectRequest {
        vault_path: vault.to_string_lossy().into_owned(),
        id: "FOO".to_string(),
        tasks_path: "some/path/foo".to_string(),
        title: None,
        source_path: None,
    };
    let created = server
        .client
        .project()
        .add_vault_project(request.clone())
        .await?;
    assert_eq!(created.id, "FOO");
    let project = server
        .client
        .project()
        .get_project(pb::GetProjectRequest {
            project: created.id,
            status: ProjectStatusFilter::ActiveOnly as i32,
        })
        .await?;
    assert_eq!(project.title, "foo");
    assert_eq!(project.source_value, None);
    assert_eq!(project.source_kind, None);
    assert!(
        project
            .tasks_path
            .ends_with(&std::path::Path::new("some/path/foo").display().to_string())
    );
    assert!(project.obsidian_vault.is_some());
    assert!(!vault.join("some/path/foo").exists());
    assert!(!vault.join(".trash").exists());
    let duplicate = server
        .client
        .project()
        .add_vault_project(request.clone())
        .await
        .unwrap_err();
    assert_eq!(rpc_status(duplicate)?.code(), Code::AlreadyExists);
    let malformed = server
        .client
        .project()
        .add_vault_project(pb::AddVaultProjectRequest {
            tasks_path: "../escape".to_string(),
            ..request.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(malformed)?.code(), Code::InvalidArgument);
    std::fs::remove_dir(vault.join(".obsidian"))?;
    std::fs::write(vault.join(".obsidian"), "")?;
    let invalid = server
        .client
        .project()
        .add_vault_project(request)
        .await
        .unwrap_err();
    assert_eq!(rpc_status(invalid)?.code(), Code::FailedPrecondition);
    server.finish().await
}

#[tokio::test]
async fn project_operations_require_ids_and_report_missing_projects() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    for (project_id, expected) in [("foo-bar", Code::InvalidArgument), ("MISS", Code::NotFound)] {
        let error = server
            .client
            .task()
            .create_task(pb::CreateTaskRequest {
                project_id: project_id.to_string(),
                content: Some(pb::create_task_request::Content::Shorthand(
                    "rejected task / require an ID".to_string(),
                )),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
        let error = server
            .client
            .task()
            .list_tasks(pb::ListTasksRequest {
                project_id: Some(project_id.to_string()),
                ..task_list_request(None, None)
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
        let error = server
            .client
            .note()
            .add_note(pb::AddNoteRequest {
                project_id: project_id.to_string(),
                title: "rejected note".to_string(),
                content: "require an ID".to_string(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
        let error = server
            .client
            .note()
            .list_notes(pb::ListNotesRequest {
                project_id: project_id.to_string(),
                limit_kind: pb::NoteListLimitKind::Default as i32,
                limit: 0,
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
        let error = server
            .client
            .note()
            .update_note(pb::UpdateNoteRequest {
                project_id: project_id.to_string(),
                selector: "1".to_string(),
                title: Some("rejected edit".to_string()),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), expected);
        let prompt = RecordingPrompt::new(false);
        let error = server
            .client
            .note()
            .delete_note(
                pb::DeleteNoteStart {
                    project_id: project_id.to_string(),
                    selector: "1".to_string(),
                },
                prompt.clone(),
            )
            .await
            .unwrap_err();
        match error {
            pwf_client::confirmation::ConfirmedRequestError::Operation(status)
            | pwf_client::confirmation::ConfirmedRequestError::Unanswered(status)
            | pwf_client::confirmation::ConfirmedRequestError::OutcomeUnknown(status) => {
                assert_eq!(status.code(), expected);
            }
            pwf_client::confirmation::ConfirmedRequestError::Protocol(message) => {
                anyhow::bail!("unexpected protocol violation: {message}");
            }
            pwf_client::confirmation::ConfirmedRequestError::Prompt(error) => match error {},
        }
        assert_eq!(prompt.seen(), Vec::<&str>::new());
    }
    assert_eq!(server.add_task("next task").await?, "FOO-0002");
    server.finish().await
}

#[tokio::test]
async fn get_task_record_preserves_raw_metadata_and_deleted_notes_are_not_found()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let id = server.add_project_and_task().await?;
    let path = server.root.path().join("notes/foo-bar/FOO-0001.md");
    let source = "---\nid: FOO-0001\ntitle: raw task\nstatus: active\ncreated_at: 2026-07-26T12:34:56Z\neffort: extreme\npriority: urgent\nblocked_by: bad links\n---\n\n  authored body  \n";
    std::fs::write(&path, source)?;
    let record = task_record(&server, &id).await?;
    assert_eq!(record.source, source);
    assert_eq!(record.effort.as_deref(), Some("extreme"));
    assert_eq!(record.priority.as_deref(), Some("urgent"));
    assert_eq!(
        record.created_at.as_deref(),
        Some("2026-07-26T12:34:56+00:00")
    );
    assert_eq!(record.locator, path.to_string_lossy());
    assert!(
        matches!(record.blocked_by.and_then(|state| state.value), Some(pb::stored_task_blocked_by::Value::Malformed(value)) if value.raw.contains("bad links"))
    );
    assert_eq!(task_record(&server, &id).await?.revision, record.revision);

    std::fs::remove_file(&path)?;
    let error = server
        .client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::NotFound);
    server.finish().await
}

#[tokio::test]
async fn get_task_returns_domain_values_and_classifies_invalid_records() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let id = server.add_project_and_task().await?;
    let path = server.root.path().join("notes/foo-bar/FOO-0001.md");
    let source = "---\nid: FOO-0001\ntitle: \"Typed: Task; #123\"\nstatus: active\ncreated_at: 2026-07-26T12:34:56Z\neffort: high\npriority: highest\ntags: [rust, sqlite]\n---\n\n  authored body  \n";
    std::fs::write(&path, source)?;
    let task = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id: id.clone() })
        .await?;
    assert_eq!(task.title.as_ref(), "Typed: Task; #123");
    assert_eq!(task.effort, Some(pwf_models::task::EffortTier::High));
    assert_eq!(task.priority, Some(pwf_models::task::PriorityTier::Highest));
    assert_eq!(
        task.created_at.unwrap().to_string(),
        "2026-07-26T12:34:56+00:00"
    );
    assert_eq!(
        task.revision.as_ref(),
        task_record(&server, &id).await?.revision
    );

    std::fs::write(&path, source.replace("effort: high", "effort: extreme"))?;
    let error = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id: id.clone() })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::DataLoss);
    assert_eq!(
        task_record(&server, &id).await?.effort.as_deref(),
        Some("extreme")
    );

    std::fs::remove_file(&path)?;
    let error = server
        .client
        .task()
        .get_task(pb::GetTaskRequest { id })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::NotFound);
    for id in ["FOO-9999", "MISS-0001"] {
        let error = server
            .client
            .task()
            .get_task(pb::GetTaskRequest { id: id.to_string() })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), Code::NotFound);
    }
    let error = server
        .client
        .task()
        .get_task(pb::GetTaskRequest {
            id: "invalid".to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::InvalidArgument);
    server.finish().await
}

#[tokio::test]
async fn task_inspection_projects_large_bodies_and_retains_repair_diagnostics() -> anyhow::Result<()>
{
    use prost::Message as _;
    use pwf_client::task::{TaskInspection, TaskInspectionOutcome};

    let server = TestServer::start(TEST_TIMEOUT).await?;
    let id = server.add_project_and_task().await?;
    let path = server.root.path().join("notes/foo-bar/FOO-0001.md");
    let body = "x".repeat(3 * 1024 * 1024);
    let mut client =
        TaskServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest);
    for priority in ["highest", "urgent"] {
        std::fs::write(
            &path,
            format!(
                "---\nid: FOO-0001\ntitle: Large task\nstatus: active\npriority: {priority}\n---\n{body}"
            ),
        )?;
        let header = client
            .get_task_inspection(pb::GetTaskInspectionRequest {
                id: id.clone(),
                include_body: false,
            })
            .await?
            .into_inner();
        assert!(header.encoded_len() < 1024);
        let inspected = TaskInspection::try_from(header)?;
        assert_eq!(inspected.body, None);
        assert_eq!(inspected.locator.as_path(), path);
        let attachments = inspected
            .attachments
            .context("inspection omitted attachments")?;
        assert_eq!(
            attachments.plan.path,
            path.with_file_name("FOO-0001.plan.md")
        );
        assert_eq!(attachments.docs.path, path.with_file_name("FOO-0001"));
        if priority == "highest" {
            assert!(
                matches!(inspected.metadata, TaskInspectionOutcome::Valid(metadata) if metadata.priority == Some(pwf_models::task::PriorityTier::Highest))
            );
        } else {
            assert!(
                matches!(inspected.metadata, TaskInspectionOutcome::Repair { title_raw, diagnostic } if title_raw == "Large task" && diagnostic.contains("priority"))
            );
            let error = client
                .get_task(pb::GetTaskRequest { id: id.clone() })
                .await
                .unwrap_err();
            assert_eq!(error.code(), Code::DataLoss);
        }
        let full = client
            .get_task_inspection(pb::GetTaskInspectionRequest {
                id: id.clone(),
                include_body: true,
            })
            .await?
            .into_inner();
        assert!(full.encoded_len() > body.len());
        assert!(full.encoded_len() < 4 * 1024 * 1024);
        assert_eq!(
            TaskInspection::try_from(full)?
                .body
                .as_ref()
                .map(pwf_models::task::TaskBody::as_str),
            Some(body.as_str())
        );
    }
    let oversized = "x".repeat(4 * 1024 * 1024);
    std::fs::write(
        &path,
        format!("---\nid: FOO-0001\ntitle: Oversized task\n---\n{oversized}"),
    )?;
    client
        .get_task_inspection(pb::GetTaskInspectionRequest {
            id: id.clone(),
            include_body: false,
        })
        .await?;
    let error = client
        .get_task_inspection(pb::GetTaskInspectionRequest {
            id: id.clone(),
            include_body: true,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::OutOfRange);
    std::fs::remove_file(path)?;
    for (id, code) in [
        (id.as_str(), Code::NotFound),
        ("MISS-0001", Code::NotFound),
        ("bad", Code::InvalidArgument),
    ] {
        let error = client
            .get_task_inspection(pb::GetTaskInspectionRequest {
                id: id.to_string(),
                include_body: false,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    server.finish().await
}

#[tokio::test]
async fn clone_copies_into_an_explicit_project_and_requires_an_existing_source()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    let source_id = server.add_project_and_task().await?;
    let destination = server.root.path().join("destination");
    std::fs::create_dir_all(&destination)?;
    server
        .client
        .project()
        .add_project(pb::AddProjectRequest {
            fields: Some(pb::ProjectFields {
                snapshot_enabled: false,
                id: "ALT".into(),
                title: "destination".into(),
                tasks_kind: "directory".into(),
                tasks_path: destination.to_string_lossy().into_owned(),
                ..Default::default()
            }),
        })
        .await?;
    server
        .client
        .task()
        .complete_task(pb::CompleteTaskRequest {
            id: source_id.clone(),
            commits: vec!["abc..def".into()],
            ..Default::default()
        })
        .await?;
    let source_path = server.closed_task_path("FOO-0001");
    let note = std::fs::read_to_string(&source_path)?;
    let (metadata, _) = note
        .split_once("\n---\n")
        .context("fixture frontmatter missing")?;
    std::fs::write(
        &source_path,
        format!("{metadata}\n---\n  literal /g text\r\n\r\nend  "),
    )?;
    let source = server
        .client
        .task()
        .get_task(pb::GetTaskRequest {
            id: source_id.clone(),
        })
        .await?;
    let request = pb::CloneTaskRequest {
        request_id: None,
        id: source_id.clone(),
        project_id: Some("ALT".into()),
    };
    let response = server.client.task().clone_task(request.clone()).await?;
    assert_eq!(response.id, "ALT-0001");
    let cloned = server
        .client
        .task()
        .get_task(pb::GetTaskRequest {
            id: response.id.clone(),
        })
        .await?;
    assert_eq!(cloned.title, source.title);
    assert_eq!(cloned.body, source.body);
    assert_eq!(cloned.status, pwf_models::task::TaskStatus::Active);
    assert!(cloned.completed_at.is_none());
    assert!(cloned.commits.is_none());
    let repeated = server.client.task().clone_task(request.clone()).await?;
    assert_eq!(repeated.id, "ALT-0002");
    std::fs::remove_file(&source_path)?;
    let error = server.client.task().clone_task(request).await.unwrap_err();
    assert_eq!(rpc_status(error)?.code(), Code::NotFound);
    server.finish().await
}

#[tokio::test]
async fn clone_reports_invalid_input_and_missing_sources() -> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    for (id, project_id, code) in [
        ("invalid", None, Code::InvalidArgument),
        (
            "FOO-0001",
            Some("project-name".into()),
            Code::InvalidArgument,
        ),
        ("FOO-9999", None, Code::NotFound),
        ("FOO-0001", Some("MISS".into()), Code::NotFound),
    ] {
        let error = server
            .client
            .task()
            .clone_task(pb::CloneTaskRequest {
                request_id: None,
                id: id.into(),
                project_id,
            })
            .await
            .unwrap_err();
        assert_eq!(rpc_status(error)?.code(), code);
    }
    server.finish().await
}

#[tokio::test]
async fn project_lookup_accepts_ids_or_titles_and_classifies_invalid_and_missing_values()
-> anyhow::Result<()> {
    let server = TestServer::start(TEST_TIMEOUT).await?;
    server.add_project_and_task().await?;
    let mut client = pb::project_service_client::ProjectServiceClient::with_interceptor(
        server.channel().await?,
        server::ReleaseRequest,
    );
    for id in ["foo", "FOO", " Foo ", "foo-bar", "Foo-Bar"] {
        let response = client
            .get_project(pb::GetProjectRequest {
                project: id.into(),
                status: ProjectStatusFilter::ActiveOnly as i32,
            })
            .await?;
        assert_eq!(response.into_inner().id, "FOO");
    }
    for (id, status, expected) in [
        (
            " ",
            ProjectStatusFilter::ActiveOnly as i32,
            Code::InvalidArgument,
        ),
        (
            "foo",
            ProjectStatusFilter::Unspecified as i32,
            Code::InvalidArgument,
        ),
        ("foo", 999, Code::InvalidArgument),
        (
            "foo/bar",
            ProjectStatusFilter::ActiveOnly as i32,
            Code::InvalidArgument,
        ),
        (
            "MISS",
            ProjectStatusFilter::ActiveOnly as i32,
            Code::NotFound,
        ),
    ] {
        let error = client
            .get_project(pb::GetProjectRequest {
                project: id.into(),
                status,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), expected);
    }
    let missing = client
        .get_project(pb::GetProjectRequest {
            project: "foo-baz".into(),
            status: ProjectStatusFilter::ActiveOnly as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(
        missing.message(),
        "project not found: \"foo-baz\"; use an ID or name from: FOO (foo-bar)"
    );
    server
        .client
        .project()
        .pause_project(pb::PauseProjectRequest { id: "FOO".into() })
        .await?;
    let error = client
        .get_project(pb::GetProjectRequest {
            project: "foo".into(),
            status: ProjectStatusFilter::ActiveOnly as i32,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), Code::NotFound);
    let response = client
        .get_project(pb::GetProjectRequest {
            project: "foo".into(),
            status: ProjectStatusFilter::IncludingPaused as i32,
        })
        .await?;
    assert_eq!(response.into_inner().id, "FOO");
    server.finish().await
}

#[tokio::test]
async fn task_and_note_crud_ignore_missing_arbitrary_and_malformed_snapshots() -> anyhow::Result<()>
{
    for page_source in [
        None,
        Some("# Edited snapshot\n\n## Someday\n- [ ] [[FOO-9999]]\n- [[FOO-NOTE-9999]]\n"),
        Some("---\nid: [broken\n---\n\n## Broken task links\n- [ ] [[FOO-9999]]\n"),
    ] {
        let server = TestServer::start(TEST_TIMEOUT).await?;
        let original_id = server.add_project_and_task().await?;
        let directory = server.root.path().join("notes/foo-bar");
        let page = directory.join("foo-bar.md");
        match page_source {
            Some(source) => std::fs::write(&page, source)?,
            None => std::fs::remove_file(&page)?,
        }

        exercise_task_file_crud(&server, &original_id).await?;
        exercise_project_note_crud(&server, &directory).await?;

        match page_source {
            Some(source) => assert_eq!(std::fs::read(&page)?, source.as_bytes()),
            None => assert!(!page.exists()),
        }
        server.finish().await?;
    }
    Ok(())
}

async fn exercise_task_file_crud(server: &TestServer, original_id: &str) -> anyhow::Result<()> {
    let client = server.client.task();
    let id = server.add_task("independent task file").await?;
    assert_eq!(id, "FOO-0002");
    let task = client
        .get_task(pb::GetTaskRequest { id: id.clone() })
        .await?;
    assert_eq!(task.title.as_ref(), "independent task file");
    client
        .update_task(priority_update(
            &id,
            Some(pb::priority_edit::Operation::Set(
                pb::PriorityTier::Highest as i32,
            )),
        ))
        .await?;
    let record = task_record(server, &id).await?;
    assert_eq!(record.priority.as_deref(), Some("highest"));
    assert_eq!(record.locator, server.task_path(&id).to_string_lossy());
    let list = client.list_tasks(task_list_request(None, None)).await?;
    assert_eq!(
        list.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["FOO-0002", "FOO-0001"]
    );
    assert_eq!(
        list.tasks[0].file_path,
        server.task_path(&id).to_string_lossy()
    );

    client
        .complete_task(pb::CompleteTaskRequest {
            id: id.clone(),
            ..Default::default()
        })
        .await?;
    assert_eq!(
        task_record(server, &id).await?.status,
        pb::TaskStatus::Done as i32
    );
    let activated = client
        .activate_task(
            pb::ActivateTaskStart { id: id.clone() },
            RecordingPrompt::new(true),
        )
        .await?;
    assert!(matches!(
        activated.outcome,
        Some(activate_task_result::Outcome::Activated(_))
    ));
    client
        .cancel_task(pb::CancelTaskRequest {
            id: id.clone(),
            report: "obsolete work".into(),
            ..Default::default()
        })
        .await?;
    assert_eq!(
        task_record(server, &id).await?.status,
        pb::TaskStatus::Cancelled as i32
    );
    let deleted = client
        .delete_task(
            pb::DeleteTaskStart { id: id.clone() },
            RecordingPrompt::new(true),
        )
        .await?;
    assert!(matches!(
        deleted.outcome,
        Some(delete_task_result::Outcome::Deleted(_))
    ));
    assert!(!server.task_path(&id).exists());
    let missing = client
        .get_task_record(pb::GetTaskRecordRequest { id })
        .await
        .err()
        .context("deleted task unexpectedly remained available")?;
    assert_eq!(rpc_status(missing)?.code(), Code::NotFound);
    let list = client.list_tasks(task_list_request(None, None)).await?;
    assert_eq!(
        list.tasks
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        [original_id]
    );
    Ok(())
}

async fn exercise_project_note_crud(
    server: &TestServer,
    directory: &std::path::Path,
) -> anyhow::Result<()> {
    let client = server.client.note();
    let note = client
        .add_note(pb::AddNoteRequest {
            project_id: "FOO".into(),
            title: "independent project note".into(),
            content: "authored evidence".into(),
            ..Default::default()
        })
        .await?;
    assert_eq!(note.id, "FOO-NOTE-0001");
    client
        .update_note(pb::UpdateNoteRequest {
            project_id: "FOO".into(),
            selector: "1".into(),
            title: Some("revised project note".into()),
            content: Some("revised evidence".into()),
            ..Default::default()
        })
        .await?;
    let list_request = pb::ListNotesRequest {
        project_id: "FOO".into(),
        limit_kind: pb::NoteListLimitKind::Default as i32,
        limit: 0,
    };
    let notes = client.list_notes(list_request.clone()).await?;
    assert_eq!(notes.notes.len(), 1);
    assert_eq!(notes.notes[0].id, note.id);
    assert_eq!(notes.notes[0].title, "revised project note");
    let file_path = directory.join(format!("{}.md", note.id));
    assert!(std::fs::read_to_string(&file_path)?.contains("revised evidence"));
    let deleted = client
        .delete_note(
            pb::DeleteNoteStart {
                project_id: "FOO".into(),
                selector: "1".into(),
            },
            RecordingPrompt::new(true),
        )
        .await?;
    assert!(matches!(
        deleted.outcome,
        Some(delete_note_result::Outcome::Deleted(_))
    ));
    assert!(!file_path.exists());
    assert_eq!(
        client.list_notes(list_request).await?.notes,
        Vec::<pb::ListedNote>::new()
    );
    Ok(())
}

#[tokio::test]
async fn serve_refreshes_snapshots_at_startup_and_joins_shutdown() -> anyhow::Result<()> {
    use mimux_local_transport::{LocalEndpoint, LocalListener};
    use pwf_infra::user_settings::TomlSettingsStore;
    use pwf_models::project::HomeDirectory;
    use pwf_server::{AppState, ServerLifecycle, serve_alone};

    let root = tempfile::tempdir()?;
    let database = root.path().join("pwf.sqlite3");
    {
        let pool = pwf_infra::database::build_pool(&database).await?;
        pwf_infra::database::migrate_database(&pool).await?;
        pool.close().await;
    }
    let pool = pwf_infra::database::build_pool(&database).await?;
    let directory = root.path().join("foo");
    std::fs::create_dir_all(&directory)?;
    pwf_infra::project_catalogue_fake::FakeProjectCatalogue::insert_tracked(
        &pool,
        "FOO",
        "foo",
        directory.to_str().context("project path is not Unicode")?,
        false,
    )
    .await?;
    sqlx::query("UPDATE tasks_project_settings SET snapshot_enabled = 1 WHERE project_id = 'FOO'")
        .execute(&pool)
        .await?;
    std::fs::write(
        directory.join("FOO-0001.md"),
        "---\nid: FOO-0001\nstatus: active\ntitle: startup task\n---\n\nGenerate a startup snapshot.\n",
    )?;
    std::fs::write(directory.join("FOO-NOTE-0001.md"), "# Startup evidence\n")?;
    let snapshot = directory.join("foo.md");
    assert!(!snapshot.exists());

    let catalogue = std::sync::Arc::new(
        pwf_infra::project_catalogue_fake::FakeProjectCatalogue::new(pool.clone()),
    );
    let state = AppState::new(
        pool,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
        tokio::sync::watch::channel(pwf_models::fleet::Fleet::standalone(
            pwf_models::change::BoxName::try_new("test")?,
        ))
        .1,
        catalogue,
    );
    let endpoint = LocalEndpoint::from_root(root.path().join("runtime"))?;
    let listener = LocalListener::bind(&endpoint, Duration::from_millis(250)).await?;
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    let (lifecycle, mut states) = ServerLifecycle::channel();
    let server = tokio::spawn(serve_alone(
        listener,
        async move {
            let _ = stopped.await;
        },
        Duration::from_secs(1),
        state,
        lifecycle,
    ));
    let observed = tokio::time::timeout(
        Duration::from_secs(2),
        wait_for_startup_snapshot(&mut states, &snapshot),
    )
    .await;

    shutdown
        .send(())
        .map_err(|()| anyhow::anyhow!("server shutdown receiver is closed"))?;
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .context("waiting for serve and its snapshot worker to stop")???;
    assert_eq!(*states.borrow(), ServerState::Stopped);
    let source = observed.context("startup snapshot was not generated within two seconds")??;
    assert_eq!(std::fs::read_to_string(snapshot)?, source);
    Ok(())
}

async fn wait_for_startup_snapshot(
    states: &mut tokio::sync::watch::Receiver<ServerState>,
    snapshot: &std::path::Path,
) -> anyhow::Result<String> {
    states
        .wait_for(|state| *state == ServerState::Serving)
        .await?;
    loop {
        if let Ok(source) = std::fs::read_to_string(snapshot)
            && source.contains("[[FOO-0001]]")
            && source.contains("[[FOO-NOTE-0001]]")
        {
            return Ok(source);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn note_removal_rejects_content_changed_after_confirmation() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let note = server
        .client
        .note()
        .add_note(pb::AddNoteRequest {
            project_id: "FOO".into(),
            title: "Original note".into(),
            content: "Original body".into(),
            ..Default::default()
        })
        .await?;
    let (sender, receiver) = mpsc::channel(2);
    sender
        .send(pb::DeleteNoteRequest {
            value: Some(pb::delete_note_request::Value::Start(pb::DeleteNoteStart {
                project_id: "FOO".into(),
                selector: note.id.clone(),
            })),
        })
        .await?;
    let mut stream =
        NoteServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest)
            .delete_note(ReceiverStream::new(receiver))
            .await?
            .into_inner();
    assert!(matches!(
        stream.message().await?.unwrap().value,
        Some(pb::delete_note_response::Value::Preflight(_))
    ));
    server
        .client
        .note()
        .update_note(pb::UpdateNoteRequest {
            project_id: "FOO".into(),
            selector: note.id.clone(),
            content: Some("New content saved while the delete prompt is open".into()),
            ..Default::default()
        })
        .await?;
    sender
        .send(pb::DeleteNoteRequest {
            value: Some(pb::delete_note_request::Value::Decision(
                pb::ConfirmationDecision { confirmed: true },
            )),
        })
        .await?;
    let outcome = stream.message().await;
    drop(stream);
    drop(sender);
    let notes = server
        .client
        .note()
        .list_notes(pb::ListNotesRequest {
            project_id: "FOO".into(),
            limit_kind: pb::NoteListLimitKind::Unlimited as i32,
            ..Default::default()
        })
        .await?;
    server.finish().await?;
    assert_eq!(outcome.unwrap_err().code(), Code::Aborted);
    assert_eq!(notes.notes[0].id, note.id);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn file_import_rejects_named_pipes_without_blocking_other_writes() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let source = server.root.path().join("pipe.md");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&source)
            .status()?
            .success()
    );
    let result = tokio::time::timeout(
        Duration::from_secs(2),
        server
            .client
            .task()
            .create_task_from_file(pb::CreateTaskFromFileRequest {
                request_id: None,
                project_id: "FOO".into(),
                source_file: source.to_string_lossy().into_owned(),
                title: None,
            }),
    )
    .await;
    // Release an old implementation's blocked reader so test failures cannot hang the runtime.
    if result.is_err() {
        let source_cleanup = source.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(source_cleanup)
        })
        .await??;
    }
    let result = result?;
    assert_eq!(
        rpc_status(result.unwrap_err())?.code(),
        Code::InvalidArgument
    );
    tokio::time::timeout(Duration::from_secs(2), server.add_task("still writable")).await??;
    server.finish().await
}

#[tokio::test]
async fn file_import_size_limit_keeps_created_tasks_readable() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    server.add_project_and_task().await?;
    let source = server.root.path().join("large.md");
    let body = "a".repeat(1024 * 1024);
    std::fs::write(&source, &body)?;
    let request = pb::CreateTaskFromFileRequest {
        request_id: None,
        project_id: "FOO".into(),
        source_file: source.to_string_lossy().into_owned(),
        title: None,
    };
    let created = server
        .client
        .task()
        .create_task_from_file(request.clone())
        .await?;
    let record = task_record(&server, &created.id).await?;
    assert!(record.body == body, "imported body differs from the source");
    assert!(record.source.ends_with(&body));
    let file = std::fs::OpenOptions::new().write(true).open(&source)?;
    file.set_len(1024 * 1024 + 1)?;
    let rejected = server
        .client
        .task()
        .create_task_from_file(request)
        .await
        .unwrap_err();
    assert_eq!(rpc_status(rejected)?.code(), Code::InvalidArgument);
    server.finish().await
}

#[tokio::test]
async fn project_rename_preserves_external_dependencies_in_active_and_paused_projects()
-> anyhow::Result<()> {
    for paused in [false, true] {
        let server = TestServer::start(Duration::from_secs(2)).await?;
        let blocker = server.add_project_and_task().await?;
        let tasks = server.root.path().join("other");
        std::fs::create_dir(&tasks)?;
        server
            .client
            .project()
            .add_project(pb::AddProjectRequest {
                fields: Some(pb::ProjectFields {
                    id: "ALT".into(),
                    title: "Other".into(),
                    tasks_kind: "directory".into(),
                    tasks_path: tasks.to_string_lossy().into_owned(),
                    ..Default::default()
                }),
            })
            .await?;
        let dependent = server
            .client
            .task()
            .create_task(pb::CreateTaskRequest {
                project_id: "ALT".into(),
                blocked_by: vec![blocker.clone()],
                content: Some(pb::create_task_request::Content::Shorthand(
                    "Dependent / use the blocker".into(),
                )),
                ..Default::default()
            })
            .await?;
        if paused {
            server
                .client
                .project()
                .pause_project(pb::PauseProjectRequest { id: "ALT".into() })
                .await?;
        }
        let original = task_record(&server, &blocker).await?;
        let destination = server.root.path().join("renamed");
        let fields = pb::ProjectFields {
            id: "NEW".into(),
            title: "Renamed".into(),
            tasks_kind: "directory".into(),
            tasks_path: destination.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let outcome = server
            .client
            .project()
            .rename_project(pb::RenameProjectRequest {
                current_id: "FOO".into(),
                fields: Some(fields.clone()),
            })
            .await;
        assert_eq!(
            rpc_status(outcome.unwrap_err())?.code(),
            Code::FailedPrecondition
        );
        assert!(!destination.exists());
        assert_eq!(
            task_record(&server, &blocker).await?.source,
            original.source
        );
        server
            .client
            .project()
            .rename_project(pb::RenameProjectRequest {
                current_id: "FOO".into(),
                fields: Some(pb::ProjectFields {
                    id: "FOO".into(),
                    ..fields
                }),
            })
            .await?;
        assert_eq!(task_record(&server, &blocker).await?.id, blocker);
        assert!(
            std::fs::read_to_string(tasks.join(format!("{}.md", dependent.id)))?
                .contains("[[FOO-0001]]")
        );
        server.finish().await?;
    }
    Ok(())
}

#[tokio::test]
async fn streaming_statuses_carry_the_server_version_in_trailers() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let (sender, mut session) = server.open_session_confirmation(&task_id).await?;

    sender
        .send(pb::DispatchSessionRequest {
            value: Some(pb::dispatch_session_request::Value::Start(session_request(
                &task_id,
            ))),
        })
        .await?;

    let status = session.message().await.unwrap_err();
    assert_eq!(status.code(), Code::InvalidArgument);
    assert_eq!(
        status
            .metadata()
            .get("pwf-server-version")
            .context("the trailer status has no server version")?,
        env!("CARGO_PKG_VERSION")
    );
    server.finish().await
}

#[tokio::test]
async fn an_accepted_session_returns_its_launch_after_releasing_the_writer_guard()
-> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let request = session_request_for_agent(&task_id, Agent::Claude);

    let dispatched = server
        .client
        .task()
        .dispatch_session(request, RecordingPrompt::new(true))
        .await?;

    let Some(dispatched_session::Outcome::InlineLaunch(launch)) = dispatched.outcome else {
        anyhow::bail!("the accepted session did not return an inline launch");
    };
    let session = launch
        .environment
        .get("PWF_SESSION")
        .context("the launch does not export PWF_SESSION")?;
    assert!(
        session.ends_with(&format!(":claude:{task_id}")),
        "{session}"
    );
    tokio::time::timeout(
        Duration::from_secs(1),
        server.client.task().update_task(priority_update(
            &task_id,
            Some(pb::priority_edit::Operation::Set(
                pb::PriorityTier::Medium as i32,
            )),
        )),
    )
    .await
    .context("the dispatch kept the task-writer guard")??;
    server.finish().await
}

#[tokio::test]
async fn shutdown_answers_open_prompts_with_a_versioned_unavailable() -> anyhow::Result<()> {
    let mut server = TestServer::start(Duration::from_secs(2)).await?;
    let task_id = server.add_project_and_task().await?;
    let (_session_sender, mut session) = server.open_session_confirmation(&task_id).await?;
    let (_remove_sender, mut remove) = server.open_remove_confirmation(&task_id).await?;

    server.begin_shutdown()?;

    for status in [
        session.message().await.unwrap_err(),
        remove.message().await.unwrap_err(),
    ] {
        assert_eq!(status.code(), Code::Unavailable);
        assert_eq!(
            status
                .metadata()
                .get("pwf-server-version")
                .context("the shutdown status has no server version")?,
            env!("CARGO_PKG_VERSION")
        );
    }
    tokio::time::timeout(
        Duration::from_secs(1),
        server.wait_for(ServerState::Stopped),
    )
    .await
    .context("open prompts delayed the shutdown")??;
    server.finish().await
}

#[tokio::test]
async fn a_decision_before_the_start_is_rejected() -> anyhow::Result<()> {
    let server = TestServer::start(Duration::from_secs(2)).await?;
    let (sender, receiver) = mpsc::channel(2);
    sender
        .send(pb::DispatchSessionRequest {
            value: Some(pb::dispatch_session_request::Value::Decision(
                pb::ConfirmationDecision { confirmed: true },
            )),
        })
        .await?;
    let status =
        SessionServiceClient::with_interceptor(server.channel().await?, server::ReleaseRequest)
            .dispatch_session(Request::new(ReceiverStream::new(receiver)))
            .await
            .unwrap_err();
    assert_eq!(status.code(), Code::InvalidArgument);
    server.finish().await
}

/// What a scripted session stream does, for outcomes a healthy server cannot produce on demand.
#[derive(Clone, Copy)]
enum SessionScript {
    CloseBeforePreflight,
    HangBeforePreflight,
    ResultFirst,
    CloseAfterDecision,
    HangAfterDecision,
}

struct ScriptedSessionService {
    script: SessionScript,
    reached_end_of_script: Arc<tokio::sync::Notify>,
}

type ScriptedSessionStream = std::pin::Pin<
    Box<dyn tokio_stream::Stream<Item = Result<pb::DispatchSessionResponse, Status>> + Send>,
>;

#[tonic::async_trait]
impl pb::session_service_server::SessionService for ScriptedSessionService {
    async fn plan_session(
        &self,
        _request: Request<pb::PlanSessionRequest>,
    ) -> Result<tonic::Response<pb::PlanSessionResponse>, Status> {
        Err(Status::unimplemented("scripted"))
    }

    type DispatchSessionStream = ScriptedSessionStream;

    async fn dispatch_session(
        &self,
        request: Request<tonic::Streaming<pb::DispatchSessionRequest>>,
    ) -> Result<tonic::Response<ScriptedSessionStream>, Status> {
        let mut inbound = request.into_inner();
        inbound.message().await?;
        let (outbound, receiver) = mpsc::channel(4);
        let script = self.script;
        let reached_end_of_script = Arc::clone(&self.reached_end_of_script);
        tokio::spawn(async move {
            match script {
                SessionScript::CloseBeforePreflight => return,
                SessionScript::HangBeforePreflight => {
                    reached_end_of_script.notify_one();
                    let _keeps_the_stream_open = outbound;
                    std::future::pending::<()>().await;
                    return;
                }
                SessionScript::ResultFirst => {
                    let _ = outbound
                        .send(Ok(pb::DispatchSessionResponse {
                            value: Some(pb::dispatch_session_response::Value::Result(
                                pb::DispatchedSession::default(),
                            )),
                        }))
                        .await;
                    return;
                }
                SessionScript::CloseAfterDecision | SessionScript::HangAfterDecision => {}
            }
            let _ = outbound
                .send(Ok(pb::DispatchSessionResponse {
                    value: Some(pb::dispatch_session_response::Value::Preflight(
                        pb::SessionDispatchPreflight {
                            confirmation: Some(pb::DispatchConfirmation::default()),
                            ..Default::default()
                        },
                    )),
                }))
                .await;
            let _ = inbound.message().await;
            reached_end_of_script.notify_one();
            if matches!(script, SessionScript::HangAfterDecision) {
                let _keeps_the_stream_open = outbound;
                std::future::pending::<()>().await;
            }
        });
        let stream: ScriptedSessionStream = Box::pin(ReceiverStream::new(receiver));
        let mut response = tonic::Response::new(stream);
        response.metadata_mut().insert(
            "pwf-server-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        Ok(response)
    }

    async fn get_session_setup(
        &self,
        _request: Request<pb::GetSessionSetupRequest>,
    ) -> Result<tonic::Response<pb::GetSessionSetupResponse>, Status> {
        Err(Status::unimplemented("scripted"))
    }

    async fn report_session_setup_started(
        &self,
        _request: Request<pb::ReportSessionSetupStartedRequest>,
    ) -> Result<tonic::Response<pb::ReportSessionSetupStartedResponse>, Status> {
        Err(Status::unimplemented("scripted"))
    }

    async fn report_session_setup_finished(
        &self,
        _request: Request<pb::ReportSessionSetupFinishedRequest>,
    ) -> Result<tonic::Response<pb::ReportSessionSetupFinishedResponse>, Status> {
        Err(Status::unimplemented("scripted"))
    }
}

/// Serves a script from its own runtime, whose shutdown severs the transport like a dead server.
struct ScriptedServer {
    runtime: tokio::runtime::Runtime,
    client: pwf_client::PwfClient,
    reached_end_of_script: Arc<tokio::sync::Notify>,
    _directory: tempfile::TempDir,
}

impl ScriptedServer {
    async fn start(script: SessionScript) -> anyhow::Result<Self> {
        use mimux_local_transport::{LocalEndpoint, LocalListener};
        let directory = tempfile::tempdir()?;
        let endpoint = LocalEndpoint::from_root(directory.path().join("runtime"))?;
        let runtime = tokio::runtime::Runtime::new()?;
        let reached_end_of_script = Arc::new(tokio::sync::Notify::new());
        let service = ScriptedSessionService {
            script,
            reached_end_of_script: Arc::clone(&reached_end_of_script),
        };
        let (listening, is_listening) = tokio::sync::oneshot::channel();
        let serve_endpoint = endpoint.clone();
        runtime.spawn(async move {
            let listener = LocalListener::bind(&serve_endpoint, TEST_TIMEOUT).await?;
            let (incoming, _ownership) = listener.into_parts();
            let _ = listening.send(());
            tonic::transport::Server::builder()
                .add_service(pb::session_service_server::SessionServiceServer::new(
                    service,
                ))
                .serve_with_incoming(incoming)
                .await?;
            anyhow::Ok(())
        });
        is_listening.await?;
        Ok(Self {
            runtime,
            client: pwf_client::PwfClient::connect(&endpoint).await?,
            reached_end_of_script,
            _directory: directory,
        })
    }

    async fn dispatch(
        &self,
    ) -> Result<pb::DispatchedSession, pwf_client::confirmation::ConfirmedRequestError<Infallible>>
    {
        self.client
            .task()
            .dispatch_session(session_request("FOO-0001"), RecordingPrompt::new(true))
            .await
    }

    /// Dispatches, severing the transport once the script has nothing more to send.
    async fn dispatch_then_sever(
        self,
    ) -> Result<pb::DispatchedSession, pwf_client::confirmation::ConfirmedRequestError<Infallible>>
    {
        let task = self.client.task();
        let dispatch =
            task.dispatch_session(session_request("FOO-0001"), RecordingPrompt::new(true));
        tokio::pin!(dispatch);
        tokio::select! {
            result = &mut dispatch => return result,
            () = self.reached_end_of_script.notified() => {}
        }
        self.runtime.shutdown_background();
        dispatch.await
    }
}

#[tokio::test]
async fn client_classifies_a_clean_close_after_acceptance_as_an_unknown_outcome()
-> anyhow::Result<()> {
    let server = ScriptedServer::start(SessionScript::CloseAfterDecision).await?;
    let error = server.dispatch().await.unwrap_err();
    assert!(
        matches!(
            error,
            pwf_client::confirmation::ConfirmedRequestError::OutcomeUnknown(_)
        ),
        "{error:?}"
    );
    server.runtime.shutdown_background();
    Ok(())
}

#[tokio::test]
async fn client_classifies_transport_loss_after_acceptance_as_an_unknown_outcome()
-> anyhow::Result<()> {
    let server = ScriptedServer::start(SessionScript::HangAfterDecision).await?;
    let error = server.dispatch_then_sever().await.unwrap_err();
    assert!(
        matches!(
            error,
            pwf_client::confirmation::ConfirmedRequestError::OutcomeUnknown(_)
        ),
        "{error:?}"
    );
    Ok(())
}

#[tokio::test]
async fn client_classifies_loss_before_the_preflight_as_unanswered() -> anyhow::Result<()> {
    let server = ScriptedServer::start(SessionScript::CloseBeforePreflight).await?;
    let error = server.dispatch().await.unwrap_err();
    assert!(
        matches!(
            error,
            pwf_client::confirmation::ConfirmedRequestError::Unanswered(_)
        ),
        "{error:?}"
    );
    server.runtime.shutdown_background();

    let server = ScriptedServer::start(SessionScript::HangBeforePreflight).await?;
    let error = server.dispatch_then_sever().await.unwrap_err();
    assert!(
        matches!(
            error,
            pwf_client::confirmation::ConfirmedRequestError::Unanswered(_)
        ),
        "{error:?}"
    );
    Ok(())
}

#[tokio::test]
async fn client_rejects_a_result_that_skips_the_preflight() -> anyhow::Result<()> {
    let server = ScriptedServer::start(SessionScript::ResultFirst).await?;
    let prompt = RecordingPrompt::new(true);
    let error = server
        .client
        .task()
        .dispatch_session(session_request("FOO-0001"), prompt.clone())
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            pwf_client::confirmation::ConfirmedRequestError::Protocol(_)
        ),
        "{error:?}"
    );
    assert_eq!(prompt.seen(), Vec::<&str>::new());
    server.runtime.shutdown_background();
    Ok(())
}
