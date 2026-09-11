#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use std::{
    path::Path,
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_models::{
    SessionName,
    terminal_activity::{
        TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalAttentionVersion,
        TerminalSessionActivities,
    },
};
use mimux_wire::terminal_activity::{
    self, TerminalActivityClientFrame, TerminalActivityServerFrame,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

mod support;

type ActivitySocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn fixture() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mimux-infra/tests/fixtures/tmux");
    std::os::unix::fs::symlink(runner, directory.path().join("tmux")).unwrap();
    std::fs::write(
        directory.path().join("tmux.fixture"),
        r#"
root=$(dirname "$0")
if [ "$3" = '-C' ]; then
  [ "$4" = 'attach-session' ] && [ "$5" = '-r' ] && [ "$6" = '-f' ] && [ "$8" = '-t' ] || exit 64
  name=${9#=}
  printf '%s\n' "$name" >> "$root/observers"
  touch "$root/output-$name"
  read -r command
  printf 'mimux-output-observer-ready\n%%end 1 1 0\n'
  exec tail -n 0 -f "$root/output-$name"
fi
[ "$1" = '-N' ] && [ "$2" = '-u' ] && [ "$3" = 'list-panes' ] && [ "$4" = '-a' ] && [ "$5" = '-F' ] || exit 64
printf 'scan\n' >> "$root/scans"
[ -f "$root/fail" ] && exit 2
cat "$root/panes"
"#,
    )
    .unwrap();
    write_panes(directory.path(), "work\tzsh\nwork\tcargo\nwork-1\tzsh\n");
    directory
}

fn write_panes(directory: &Path, panes: &str) {
    std::fs::write(directory.join("panes.next"), panes).unwrap();
    std::fs::rename(directory.join("panes.next"), directory.join("panes")).unwrap();
}

fn spawn_server(port: u16, root: &Path, executable_directory: &Path, tmux: bool) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    let paths = std::iter::once(executable_directory.to_owned())
        .chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ))
        .collect::<Vec<_>>();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-server"));
    command.args(["--port", &port.to_string(), "--interface", "127.0.0.1"]);
    if tmux {
        command.args(["--mux", "tmux"]);
    }
    command
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("XDG_STATE_HOME", root.join("xdg-state"))
        .current_dir(root)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn connect(port: u16) -> ActivitySocket {
    tokio_tungstenite::connect_async(support::websocket_request(port, "/ws/activity"))
        .await
        .unwrap()
        .0
}

async fn snapshot(socket: &mut ActivitySocket) -> TerminalActivitySnapshot {
    snapshot_within(socket, Duration::from_secs(4)).await
}

async fn snapshot_within(socket: &mut ActivitySocket, limit: Duration) -> TerminalActivitySnapshot {
    tokio::time::timeout(limit, async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            let Message::Binary(bytes) = message else {
                continue;
            };
            match terminal_activity::decode(&bytes).unwrap() {
                TerminalActivityServerFrame::Snapshot(snapshot) => return snapshot,
                TerminalActivityServerFrame::Heartbeat => {
                    socket
                        .send(Message::binary(terminal_activity::encode_client(
                            TerminalActivityClientFrame::HeartbeatAck,
                        )))
                        .await
                        .unwrap();
                }
            }
        }
    })
    .await
    .unwrap()
}

async fn subscribe(socket: &mut ActivitySocket, names: &[&str]) {
    subscribe_viewing(socket, names, None).await;
}

async fn subscribe_viewing(socket: &mut ActivitySocket, names: &[&str], viewed: Option<&str>) {
    let names = names
        .iter()
        .map(|name| SessionName::try_new(*name).unwrap())
        .collect();
    let viewed = viewed.map(|name| SessionName::try_new(name).unwrap());
    socket
        .send(Message::binary(terminal_activity::encode_client(
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(names, viewed).unwrap(),
            ),
        )))
        .await
        .unwrap();
}

async fn observed(socket: &mut ActivitySocket, name: &str) -> Option<TerminalAttentionVersion> {
    for _ in 0..10 {
        if let TerminalActivitySnapshot::Known(sessions) = snapshot(socket).await
            && let Some(version) = sessions.iter().find_map(|(session, version)| {
                (session.as_ref() == name).then_some(version).flatten()
            })
        {
            return Some(version);
        }
    }
    None
}

async fn refreshed(socket: &mut ActivitySocket, name: &str) -> Option<TerminalAttentionVersion> {
    tokio::time::sleep(Duration::from_millis(1100)).await;
    socket
        .send(Message::binary(terminal_activity::encode_client(
            TerminalActivityClientFrame::Refresh,
        )))
        .await
        .unwrap();
    observed(socket, name).await
}

async fn advanced_within(
    socket: &mut ActivitySocket,
    name: &str,
    previous: TerminalAttentionVersion,
    limit: Duration,
) -> TerminalAttentionVersion {
    tokio::time::timeout(limit, async {
        loop {
            if let TerminalActivitySnapshot::Known(sessions) = snapshot_within(socket, limit).await
                && let Some(version) = sessions.iter().find_map(|(session, version)| {
                    (session.as_ref() == name).then_some(version).flatten()
                })
                && version.follows(previous)
            {
                return version;
            }
        }
    })
    .await
    .unwrap()
}

fn emit_output(directory: &Path, name: &str, line: &str) {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(directory.join(format!("output-{name}")))
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

async fn wait_for_scans(directory: &Path, count: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while scan_count(directory) < count {
        assert!(
            tokio::time::Instant::now() < deadline,
            "tmux scans never started"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn scan_count(directory: &Path) -> usize {
    std::fs::read_to_string(directory.join("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[tokio::test]
async fn subscribers_share_observers_and_scans_and_reconnect_with_a_new_baseline() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    assert_eq!(scan_count(fixture.path()), 0);
    let mut first = connect(server.port()).await;
    subscribe(&mut first, &["work"]).await;
    let initial = observed(&mut first, "work").await.unwrap();
    assert_eq!(initial.revision(), 0);
    let mut second = connect(server.port()).await;
    subscribe(&mut second, &["work"]).await;
    assert_eq!(observed(&mut second, "work").await.unwrap(), initial);
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("observers")).unwrap(),
        "work\n"
    );

    emit_output(fixture.path(), "work", "%window-renamed @1 tmux-clock");
    assert_eq!(refreshed(&mut first, "work").await.unwrap(), initial);
    emit_output(fixture.path(), "work", "%output %0 real-output");
    assert_eq!(refreshed(&mut first, "work").await.unwrap(), initial);
    write_panes(fixture.path(), "work\tzsh\nwork\tzsh\nwork-1\tzsh\n");
    let finished = advanced_within(&mut first, "work", initial, Duration::from_secs(4)).await;
    assert_eq!(observed(&mut second, "work").await.unwrap(), finished);

    std::fs::write(fixture.path().join("fail"), "").unwrap();
    assert_eq!(
        snapshot(&mut first).await,
        TerminalActivitySnapshot::Unavailable
    );
    assert_eq!(
        snapshot(&mut second).await,
        TerminalActivitySnapshot::Unavailable
    );
    std::fs::remove_file(fixture.path().join("fail")).unwrap();
    write_panes(fixture.path(), "work\tzsh\n");
    let recovered = snapshot(&mut first).await;
    assert_eq!(
        recovered,
        TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([(
                SessionName::try_new("work").unwrap(),
                Some(finished)
            )])
            .unwrap()
        )
    );
    assert_eq!(observed(&mut second, "work").await.unwrap(), finished);

    first.close(None).await.unwrap();
    emit_output(
        fixture.path(),
        "work",
        "%extended-output %0 0 : more-output\\007",
    );
    assert!(
        observed(&mut second, "work")
            .await
            .unwrap()
            .follows(finished)
    );
    second.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let stopped = scan_count(fixture.path());
    tokio::time::sleep(Duration::from_millis(2200)).await;
    assert_eq!(scan_count(fixture.path()), stopped);
    let mut returned = connect(server.port()).await;
    subscribe(&mut returned, &["work"]).await;
    let restarted = observed(&mut returned, "work").await.unwrap();
    assert_ne!(restarted.generation(), initial.generation());
    assert_eq!(restarted.revision(), 0);
}

#[tokio::test]
async fn quiet_output_settles_unless_the_command_finishes_first() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work"]).await;
    let initial = observed(&mut socket, "work").await.unwrap();

    emit_output(fixture.path(), "work", "%output %0 progress");
    assert_eq!(refreshed(&mut socket, "work").await.unwrap(), initial);
    let settled = advanced_within(&mut socket, "work", initial, Duration::from_secs(12)).await;

    emit_output(fixture.path(), "work", "%output %0 final-lines");
    write_panes(fixture.path(), "work\tzsh\nwork\tzsh\nwork-1\tzsh\n");
    let finished = advanced_within(&mut socket, "work", settled, Duration::from_secs(4)).await;
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(refreshed(&mut socket, "work").await.unwrap(), finished);
}

#[tokio::test]
async fn direct_shell_does_not_inspect_tmux() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), false));
    let mut socket = connect(server.port()).await;
    assert_eq!(
        snapshot(&mut socket).await,
        TerminalActivitySnapshot::Unsupported
    );
    assert_eq!(scan_count(fixture.path()), 0);
}

type ReceivedPushes = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

struct FakePushService {
    received: ReceivedPushes,
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl FakePushService {
    async fn start() -> Self {
        use axum::{extract::State, http::HeaderMap, routing::post};
        let received = ReceivedPushes::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = axum::Router::new()
            .route(
                "/push/{device}",
                post(
                    |State(received): State<ReceivedPushes>,
                     headers: HeaderMap,
                     body: axum::body::Bytes| async move {
                        let authorization = headers["authorization"].to_str().unwrap().to_owned();
                        received
                            .lock()
                            .unwrap()
                            .push((authorization, body.to_vec()));
                        axum::http::StatusCode::CREATED
                    },
                ),
            )
            .with_state(received.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            received,
            port,
            task,
        }
    }

    fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }

    async fn wait_for(&self, count: usize, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        while tokio::time::Instant::now() < deadline {
            if self.count() >= count {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.count() >= count
    }

    fn payload(
        &self,
        index: usize,
        device_secret: &web_push_native::p256::SecretKey,
    ) -> serde_json::Value {
        let (authorization, body) = self.received.lock().unwrap()[index].clone();
        assert!(authorization.starts_with("vapid t="));
        let decrypted = web_push_native::decrypt(
            body,
            device_secret,
            &web_push_native::Auth::clone_from_slice(&[5; 16]),
        )
        .unwrap();
        serde_json::from_slice(&decrypted).unwrap()
    }
}

impl Drop for FakePushService {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn enable_project_push(port: u16, directory: &Path) {
    use mimux_wire::pb::{
        CreateProjectRequest, ProjectChanges, UpdateProjectRequest,
        project_service_client::ProjectServiceClient,
    };
    let channel = support::connect(port).await;
    let mut projects = ProjectServiceClient::new(channel);
    projects
        .create_project(CreateProjectRequest {
            project_id: "WRK".to_owned(),
            display_name: "Work".to_owned(),
            directory: directory.to_string_lossy().into_owned(),
            mux_session_name: "work".to_owned(),
            file_ignore_mode: mimux_wire::pb::ProjectFileIgnoreMode::GitIgnore as i32,
            ..Default::default()
        })
        .await
        .unwrap();
    projects
        .update_project(UpdateProjectRequest {
            project_id: "WRK".to_owned(),
            changes: Some(ProjectChanges {
                push_notifications: Some(mimux_wire::pb::ProjectPushNotifications::Enabled.into()),
                ..Default::default()
            }),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
}

async fn register_device(port: u16, push_port: u16) -> web_push_native::p256::SecretKey {
    use mimux_wire::pb::{
        RegisterPushSubscriptionRequest,
        push_notification_service_client::PushNotificationServiceClient,
    };
    use web_push_native::p256::elliptic_curve::{rand_core::OsRng, sec1::ToEncodedPoint as _};
    let device_secret = web_push_native::p256::SecretKey::random(&mut OsRng);
    let channel = support::connect(port).await;
    PushNotificationServiceClient::new(channel)
        .register_push_subscription(RegisterPushSubscriptionRequest {
            endpoint: format!("http://127.0.0.1:{push_port}/push/phone"),
            app_origin: "https://mimux.example".to_owned(),
            p256dh: device_secret
                .public_key()
                .to_encoded_point(false)
                .as_bytes()
                .to_vec(),
            auth: vec![5; 16],
        })
        .await
        .unwrap();
    device_secret
}

#[tokio::test(flavor = "multi_thread")]
async fn push_enabled_projects_notify_unviewed_attention_once_until_viewed() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let push_service = FakePushService::start().await;
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let device_secret = register_device(server.port(), push_service.port).await;
    assert_eq!(scan_count(fixture.path()), 0);
    enable_project_push(server.port(), root.path()).await;
    wait_for_scans(fixture.path(), 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    write_panes(fixture.path(), "work\tzsh\nwork\tzsh\nwork-1\tzsh\n");
    assert!(push_service.wait_for(1, Duration::from_secs(8)).await);
    let payload = push_service.payload(0, &device_secret);
    assert_eq!(payload["web_push"], 8030);
    assert_eq!(payload["notification"]["title"], "Work");
    assert_eq!(payload["notification"]["body"], "Command finished");
    assert_eq!(
        payload["notification"]["navigate"],
        "https://mimux.example/terminal?term=work"
    );
    assert_eq!(payload["notification"]["tag"], "work");

    emit_output(
        fixture.path(),
        "work",
        "%extended-output %0 0 : more-output\\007",
    );
    assert!(!push_service.wait_for(2, Duration::from_secs(3)).await);

    let mut socket = connect(server.port()).await;
    subscribe_viewing(&mut socket, &["work"], Some("work")).await;
    assert!(observed(&mut socket, "work").await.is_some());
    emit_output(
        fixture.path(),
        "work",
        "%extended-output %0 0 : viewed-bell\\007",
    );
    assert!(!push_service.wait_for(2, Duration::from_secs(3)).await);

    subscribe_viewing(&mut socket, &["work"], None).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    emit_output(
        fixture.path(),
        "work",
        "%extended-output %0 0 : unviewed-bell\\007",
    );
    assert!(push_service.wait_for(2, Duration::from_secs(4)).await);
    assert_eq!(
        push_service.payload(1, &device_secret)["notification"]["body"],
        "Bell"
    );
}
