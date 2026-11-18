//! Registry replication between two real servers, each with its own database, home directory,
//! and socket, where each server's socket sits where the other expects its peer's forward.

use std::{
    future::Future,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use pwf_application::ports::{
    project_store::ProjectStore as _,
    task_groups::{TaskGroupChange, TaskGroupStore as _},
};
use pwf_client::{
    PwfClient,
    pb::{self, claim_task_response},
    task::TaskClaimStream,
};
use pwf_infra::{
    project_store::SqliteProjectStore, task_group_store::SqliteTaskGroupStore,
    user_settings::TomlSettingsStore,
};
use pwf_local_transport::{LocalEndpoint, LocalListener};
use pwf_models::{
    change::BoxName,
    project::{
        HomeDirectory, ProjectLanding, ProjectName, ProjectTasks, ProjectTasksKind,
        ProjectTasksPath,
    },
    replication::ReplicationConfig,
};
use pwf_server::{AppState, ReplicationTiming, ServerLifecycle, ServerState, serve};
use pwf_wire::project::ProjectFields;
use tokio::sync::{oneshot, watch};

const CONVERGENCE_TIMEOUT: Duration = Duration::from_secs(15);

fn fast_timing() -> ReplicationTiming {
    ReplicationTiming {
        retry_delay_min: Duration::from_millis(50),
        retry_delay_max: Duration::from_millis(200),
        incompatible_retry_delay: Duration::from_hours(1),
        // Long enough that every test pass proves change notices, not safety pulls.
        safety_pull_interval: Duration::from_hours(1),
        heartbeat: Duration::from_millis(100),
        silence_max: Duration::from_secs(2),
        conflict_copy_grace: Duration::from_millis(300),
    }
}

/// Two boxes' directories: each box's runtime directory is the other's peer socket directory
/// entry, so their servers reach each other as their forwards would.
struct Fleet {
    root: tempfile::TempDir,
}

impl Fleet {
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            root: tempfile::tempdir()?,
        })
    }

    fn box_root(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn database(&self, name: &str) -> PathBuf {
        self.box_root(name).join("pwf.sqlite3")
    }

    fn peer_socket_dir(&self, name: &str) -> PathBuf {
        self.root.path().join(format!("{name}-peers"))
    }

    /// Where `peer`'s server listens: inside `observer`'s peer socket directory.
    fn runtime_dir(&self, peer: &str, observer: &str) -> PathBuf {
        self.peer_socket_dir(observer).join(peer)
    }

    fn config(&self, name: &str, peer: &str, seed: bool) -> anyhow::Result<ReplicationConfig> {
        let peer = BoxName::try_new(peer)?;
        Ok(ReplicationConfig::try_new(
            BoxName::try_new(name)?,
            self.peer_socket_dir(name),
            vec![peer.clone()],
            seed.then_some(peer),
        )?)
    }

    /// Writes registry rows directly, as a release from before replication left them.
    async fn prepare<F, Fut>(&self, name: &str, write: F) -> anyhow::Result<()>
    where
        F: FnOnce(SqliteProjectStore, SqliteTaskGroupStore) -> Fut,
        Fut: Future<Output = anyhow::Result<()>>,
    {
        let path = self.database(name);
        std::fs::create_dir_all(self.box_root(name).join("home"))?;
        pwf_migrator::run(&path).await?;
        let pool = pwf_infra::database::build_pool(&path).await?;
        write(
            SqliteProjectStore::new(pool.clone()),
            SqliteTaskGroupStore::new(pool.clone()),
        )
        .await?;
        pool.close().await;
        Ok(())
    }

    async fn start(
        &self,
        name: &str,
        peer: &str,
        configure: impl FnOnce(AppState) -> AppState,
    ) -> anyhow::Result<FleetServer> {
        let path = self.database(name);
        let home = self.box_root(name).join("home");
        std::fs::create_dir_all(&home)?;
        pwf_migrator::run(&path).await?;
        let pool = pwf_infra::database::build_pool(&path).await?;
        let state = configure(
            AppState::new(
                pool,
                HomeDirectory::new(home),
                TomlSettingsStore::new(Some(self.box_root(name).join("config.toml"))),
            )
            .with_replication_timing(fast_timing()),
        );
        let endpoint = LocalEndpoint::from_root(self.runtime_dir(name, peer))?;
        FleetServer::start(endpoint, state).await
    }
}

struct FleetServer {
    client: PwfClient,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl FleetServer {
    async fn start(endpoint: LocalEndpoint, state: AppState) -> anyhow::Result<Self> {
        let listener = LocalListener::bind(&endpoint, Duration::from_millis(250)).await?;
        let (shutdown, shutdown_receiver) = oneshot::channel();
        let (lifecycle, mut observed) = ServerLifecycle::channel();
        let task = tokio::spawn(serve(
            listener,
            async move {
                let _ = shutdown_receiver.await;
            },
            Duration::from_secs(5),
            state,
            lifecycle,
        ));
        wait_for(&mut observed, ServerState::Serving).await?;
        Ok(Self {
            client: PwfClient::connect(&endpoint).await?,
            shutdown: Some(shutdown),
            task,
        })
    }

    async fn projects(&self) -> anyhow::Result<Vec<String>> {
        let response = self
            .client
            .project()
            .list_projects(pb::ListProjectsRequest {
                status: pb::ProjectStatusFilter::IncludingPaused as i32,
            })
            .await?;
        Ok(response
            .projects
            .into_iter()
            .map(|project| {
                format!(
                    "{} {} {}{}",
                    project.id,
                    project.title,
                    project.tasks_path,
                    if project.is_paused { " paused" } else { "" }
                )
            })
            .collect())
    }

    async fn landings(&self) -> anyhow::Result<Vec<String>> {
        let response = self
            .client
            .project()
            .list_projects(pb::ListProjectsRequest {
                status: pb::ProjectStatusFilter::IncludingPaused as i32,
            })
            .await?;
        response
            .projects
            .into_iter()
            .map(|project| {
                let landing = pwf_client::project::decode_project_landing(project.landing)?;
                Ok(format!("{} {landing}", project.id))
            })
            .collect()
    }

    async fn set_landing(&self, project: &str, landing: ProjectLanding) -> anyhow::Result<()> {
        self.client
            .project()
            .update_project(pb::UpdateProjectRequest {
                id: project.into(),
                landing: Some(pwf_client::project::project_landing_message(landing)),
                ..Default::default()
            })
            .await?;
        Ok(())
    }

    async fn groups(&self, project: &str) -> anyhow::Result<Vec<String>> {
        let response = self
            .client
            .task()
            .list_task_groups(pb::ListTaskGroupsRequest {
                project_id: project.into(),
            })
            .await?;
        Ok(response
            .groups
            .into_iter()
            .map(|group| group.path)
            .collect())
    }

    async fn claimed_agents(&self) -> anyhow::Result<Vec<String>> {
        Ok(self
            .client
            .task()
            .list_task_claims()
            .await?
            .claims
            .into_iter()
            .map(|claim| {
                let conversation_id = claim.conversation_id.as_deref().unwrap_or("-");
                format!("{} {} {conversation_id}", claim.task_id, claim.agent)
            })
            .collect())
    }

    async fn claim(&self, agent: &str) -> anyhow::Result<TaskClaimStream> {
        let mut stream = self
            .client
            .task()
            .claim_task(pb::ClaimTaskRequest {
                task_id: "foo1".into(),
                agent: agent.into(),
                takeover: false,
                session_id: None,
                conversation_id: Some("conversation-1".into()),
            })
            .await?;
        let first = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await??
            .and_then(|response| response.event);
        anyhow::ensure!(
            matches!(first, Some(claim_task_response::Event::Granted(_))),
            "claim was not granted: {first:?}"
        );
        Ok(stream)
    }

    async fn stop(mut self) -> anyhow::Result<()> {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        tokio::time::timeout(Duration::from_secs(10), self.task).await???;
        Ok(())
    }
}

async fn wait_for(
    observed: &mut watch::Receiver<ServerState>,
    expected: ServerState,
) -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(5), async {
        while *observed.borrow_and_update() != expected {
            observed.changed().await?;
        }
        anyhow::Ok(())
    })
    .await?
}

/// Polls until `read` returns `expected`, reporting the last value on timeout.
async fn eventually<T, F, Fut>(expected: &T, mut read: F) -> anyhow::Result<()>
where
    T: PartialEq + std::fmt::Debug,
    F: FnMut() -> Fut,
    Fut: Future<Output = anyhow::Result<T>>,
{
    let deadline = tokio::time::Instant::now() + CONVERGENCE_TIMEOUT;
    loop {
        let actual = read().await?;
        if actual == *expected {
            return Ok(());
        }
        anyhow::ensure!(
            tokio::time::Instant::now() < deadline,
            "expected {expected:?}, last read {actual:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn fields(id: &str, tasks_path: &str) -> anyhow::Result<ProjectFields> {
    Ok(ProjectFields {
        id: id.parse()?,
        title: ProjectName::try_new(id.to_ascii_lowercase())?,
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(tasks_path)?,
        ),
        obsidian_vault: None,
        snapshot_enabled: false,
    })
}

fn home() -> HomeDirectory {
    HomeDirectory::new(PathBuf::from("/nonexistent-home"))
}

async fn prepare_desktop(fleet: &Fleet) -> anyhow::Result<()> {
    fleet
        .prepare("desktop", |projects, groups| async move {
            projects
                .add_project(fields("FOO", "~/db/foo")?, &home())
                .await?;
            projects
                .add_project(fields("BAR", "~/db/bar")?, &home())
                .await?;
            groups
                .apply_task_group_changes(
                    &"FOO".parse()?,
                    &[
                        TaskGroupChange::Create {
                            name: "release".parse()?,
                            parent: None,
                        },
                        TaskGroupChange::Assign {
                            task: "FOO-0003".parse()?,
                            group: Some("release".parse()?),
                        },
                    ],
                )
                .await?;
            Ok(())
        })
        .await
}

async fn prepare_stale_gus(fleet: &Fleet) -> anyhow::Result<()> {
    fleet
        .prepare("gus", |projects, _| async move {
            projects
                .add_project(fields("FOO", "~/old/foo")?, &home())
                .await?;
            projects
                .add_project(fields("GONE", "~/old/gone")?, &home())
                .await?;
            Ok(())
        })
        .await
}

#[tokio::test]
async fn boxes_converge_with_seed_rows_winning_and_later_writes_surviving() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    prepare_desktop(&fleet).await?;
    prepare_stale_gus(&fleet).await?;

    // The desktop is off: the gus serves alone, and its writes after the upgrade are versioned.
    let gus = fleet
        .start("gus", "desktop", |state| {
            state.with_replication(fleet.config("gus", "desktop", true).unwrap())
        })
        .await?;
    let started = tokio::time::Instant::now();
    gus.client
        .project()
        .add_project(pb::AddProjectRequest {
            fields: Some(pb::ProjectFields {
                id: "NEW".into(),
                title: "new".into(),
                tasks_kind: "directory".into(),
                tasks_path: "~/db/new".into(),
                ..Default::default()
            }),
        })
        .await?;
    gus.client
        .project()
        .pause_project(pb::PauseProjectRequest { id: "FOO".into() })
        .await?;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        gus.projects().await?,
        [
            "FOO foo ~/old/foo paused",
            "GONE gone ~/old/gone",
            "NEW new ~/db/new"
        ]
    );

    let desktop = fleet
        .start("desktop", "gus", |state| {
            state.with_replication(fleet.config("desktop", "gus", false).unwrap())
        })
        .await?;
    let expected = vec![
        "BAR bar ~/db/bar".to_string(),
        "FOO foo ~/db/foo paused".to_string(),
        "NEW new ~/db/new".to_string(),
    ];
    eventually(&expected, || gus.projects()).await?;
    eventually(&expected, || desktop.projects()).await?;
    for server in [&gus, &desktop] {
        assert_eq!(server.groups("FOO").await?, ["release"]);
    }

    // Later writes on either box reach the other through change notices.
    desktop
        .client
        .project()
        .pause_project(pb::PauseProjectRequest { id: "BAR".into() })
        .await?;
    gus.client
        .project()
        .resume_project(pb::ResumeProjectRequest { id: "FOO".into() })
        .await?;
    let expected = vec![
        "BAR bar ~/db/bar paused".to_string(),
        "FOO foo ~/db/foo".to_string(),
        "NEW new ~/db/new".to_string(),
    ];
    eventually(&expected, || gus.projects()).await?;
    eventually(&expected, || desktop.projects()).await?;

    gus.stop().await?;
    desktop.stop().await
}

#[tokio::test]
async fn landing_choices_made_on_either_box_reach_the_other() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    prepare_desktop(&fleet).await?;
    let desktop = fleet
        .start("desktop", "gus", |state| {
            state.with_replication(fleet.config("desktop", "gus", false).unwrap())
        })
        .await?;
    let gus = fleet
        .start("gus", "desktop", |state| {
            state.with_replication(fleet.config("gus", "desktop", true).unwrap())
        })
        .await?;
    let expected = vec!["BAR off".to_string(), "FOO off".to_string()];
    eventually(&expected, || gus.landings()).await?;

    desktop
        .set_landing("FOO", ProjectLanding::Command("just land".parse()?))
        .await?;
    gus.set_landing("BAR", ProjectLanding::Builtin).await?;
    let expected = vec![
        "BAR builtin".to_string(),
        "FOO command `just land`".to_string(),
    ];
    eventually(&expected, || gus.landings()).await?;
    eventually(&expected, || desktop.landings()).await?;

    gus.set_landing("FOO", ProjectLanding::Off).await?;
    let expected = vec!["BAR builtin".to_string(), "FOO off".to_string()];
    eventually(&expected, || desktop.landings()).await?;

    gus.stop().await?;
    desktop.stop().await
}

#[tokio::test]
async fn a_restarted_peer_is_followed_again() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    prepare_desktop(&fleet).await?;
    let start_desktop = || {
        fleet.start("desktop", "gus", |state| {
            state.with_replication(fleet.config("desktop", "gus", false).unwrap())
        })
    };
    let desktop = start_desktop().await?;
    let gus = fleet
        .start("gus", "desktop", |state| {
            state.with_replication(fleet.config("gus", "desktop", true).unwrap())
        })
        .await?;
    let expected = vec![
        "BAR bar ~/db/bar".to_string(),
        "FOO foo ~/db/foo".to_string(),
    ];
    eventually(&expected, || gus.projects()).await?;

    desktop.stop().await?;
    let desktop = start_desktop().await?;
    desktop
        .client
        .project()
        .pause_project(pb::PauseProjectRequest { id: "BAR".into() })
        .await?;
    let expected = vec![
        "BAR bar ~/db/bar paused".to_string(),
        "FOO foo ~/db/foo".to_string(),
    ];
    eventually(&expected, || gus.projects()).await?;

    gus.stop().await?;
    desktop.stop().await
}

#[tokio::test]
async fn live_claims_show_on_peers_while_their_box_follows_them() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    let start_desktop = || {
        fleet.start("desktop", "gus", |state| {
            state.with_replication(fleet.config("desktop", "gus", false).unwrap())
        })
    };
    let desktop = start_desktop().await?;
    let gus = fleet
        .start("gus", "desktop", |state| {
            state.with_replication(fleet.config("gus", "desktop", true).unwrap())
        })
        .await?;
    // One task directory serves both boxes, as a synchronizer would keep it.
    let tasks = fleet.root.path().join("tasks");
    std::fs::create_dir_all(&tasks)?;
    desktop
        .client
        .project()
        .add_project(pb::AddProjectRequest {
            fields: Some(pb::ProjectFields {
                id: "FOO".into(),
                title: "foo".into(),
                tasks_kind: "directory".into(),
                tasks_path: tasks.display().to_string(),
                ..Default::default()
            }),
        })
        .await?;
    desktop
        .client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: "FOO".into(),
            content: Some(pb::create_task_request::Content::Shorthand(
                "claimed work".into(),
            )),
            ..Default::default()
        })
        .await?;
    eventually(&vec![format!("FOO foo {}", tasks.display())], || {
        gus.projects()
    })
    .await?;

    let claim = desktop.claim("claude").await?;
    let running = vec!["FOO-0001 claude conversation-1".to_string()];
    eventually(&running, || gus.claimed_agents()).await?;
    let mut held = gus
        .client
        .task()
        .claim_task(pb::ClaimTaskRequest {
            task_id: "foo1".into(),
            agent: "codex".into(),
            takeover: false,
            session_id: None,
            conversation_id: None,
        })
        .await?;
    let first = tokio::time::timeout(Duration::from_secs(5), held.next())
        .await??
        .and_then(|response| response.event);
    assert!(
        matches!(&first, Some(claim_task_response::Event::Held(holder)) if holder.agent == "claude"),
        "{first:?}"
    );

    drop(claim);
    eventually(&Vec::<String>::new(), || gus.claimed_agents()).await?;

    // A stopped box's claims disappear from its peer with the stream that reported them.
    let _claim = desktop.claim("claude").await?;
    eventually(&running, || gus.claimed_agents()).await?;
    desktop.stop().await?;
    eventually(&Vec::<String>::new(), || gus.claimed_agents()).await?;
    gus.stop().await
}

/// Counts requests at a server that answers like a release from before replication.
async fn start_old_peer(
    endpoint: &LocalEndpoint,
    requests: Arc<AtomicUsize>,
) -> anyhow::Result<()> {
    let listener = LocalListener::bind(endpoint, Duration::from_millis(250)).await?;
    let (incoming, ownership) = listener.into_parts();
    let (_, health) = tonic_health::server::health_reporter();
    let counter = tonic::service::InterceptorLayer::new(move |request| {
        requests.fetch_add(1, Ordering::SeqCst);
        Ok(request)
    });
    tokio::spawn(async move {
        let _ownership = ownership;
        tonic::transport::Server::builder()
            .layer(counter)
            .add_service(health)
            .serve_with_incoming(incoming)
            .await
    });
    Ok(())
}

#[tokio::test]
async fn a_peer_without_replication_is_retried_on_the_slow_interval() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    let requests = Arc::new(AtomicUsize::new(0));
    start_old_peer(
        &LocalEndpoint::from_root(fleet.runtime_dir("desktop", "gus"))?,
        Arc::clone(&requests),
    )
    .await?;
    let gus = fleet
        .start("gus", "desktop", |state| {
            state.with_replication(fleet.config("gus", "desktop", true).unwrap())
        })
        .await?;

    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    assert_eq!(gus.projects().await?, Vec::<String>::new());
    gus.stop().await
}

#[tokio::test]
async fn a_standalone_server_refuses_to_serve_replica_state() -> anyhow::Result<()> {
    let fleet = Fleet::new()?;
    let server = fleet.start("desktop", "gus", |state| state).await?;
    let channel = LocalEndpoint::from_root(fleet.runtime_dir("desktop", "gus"))?
        .connect(Duration::from_secs(1), Duration::from_secs(5))
        .await?;
    let mut client = pb::replication_service_client::ReplicationServiceClient::with_interceptor(
        channel,
        |mut request: tonic::Request<()>| {
            request.metadata_mut().insert(
                "pwf-client-version",
                tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
            );
            Ok(request)
        },
    );
    let status = client
        .get_replica_state(pb::GetReplicaStateRequest {
            box_name: "gus".into(),
        })
        .await
        .err()
        .context("a standalone server served replica state")?;
    assert_eq!(status.code(), tonic::Code::FailedPrecondition);
    server.stop().await
}
