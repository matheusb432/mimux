#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use std::{path::Path, process::Child, time::Duration};

use futures_util::{SinkExt as _, StreamExt as _};
use mimux_models::{
    HostSession,
    terminal_activity::{
        TerminalActivitySession, TerminalActivitySnapshot, TerminalActivitySubscriptions,
        TerminalAttentionVersion, TerminalSessionActivities, TerminalSessionActivity,
        TerminalTitle, TerminalTool,
    },
};
use mimux_wire::terminal_activity::{self, TerminalActivityClientFrame};

mod herdr_core;
mod remote_hosts;
use crate::support;

/// An activity stream and the snapshot its frames built, since a subscribed stream sends changes.
struct ActivitySocket {
    stream: support::streaming::ClientStream,
    followed: TerminalActivitySnapshot,
}

impl ActivitySocket {
    async fn send(&mut self, frame: bytes::Bytes) -> std::io::Result<()> {
        self.stream.send(frame).await
    }

    async fn close(&mut self) -> std::io::Result<()> {
        self.stream.close().await
    }
}

fn fixture() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mimux-infra/tests/fixtures/tmux");
    std::os::unix::fs::symlink(runner, directory.path().join("tmux")).unwrap();
    std::fs::write(
        directory.path().join("tmux.fixture"),
        r#"
root=$(dirname "$0")
if [ "$3" = '-C' ]; then
  [ "$4" = 'attach-session' ] && [ "$5" = '-f' ] && [ "$7" = '-t' ] || exit 64
  name=${8#=}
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
    write_panes(
        directory.path(),
        "%0\twork\t0\tzsh\t\n%1\twork\t1\tcargo\t\n%2\twork-1\t1\tzsh\t\n",
    );
    directory
}

fn write_panes(directory: &Path, panes: &str) {
    std::fs::write(directory.join("panes.next"), panes).unwrap();
    std::fs::rename(directory.join("panes.next"), directory.join("panes")).unwrap();
}

fn spawn_server(port: u16, root: &Path, executable_directory: &Path, tmux: bool) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    let mut command = support::server_command(root, &[executable_directory]);
    command.args(["--port", &port.to_string(), "--interface", "127.0.0.1"]);
    if tmux {
        command.args(["--mux", "tmux"]);
    }
    command
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn connect(port: u16) -> ActivitySocket {
    ActivitySocket {
        stream: support::open_stream(port, mimux_wire::pb::stream_open::Request::Activity(true))
            .await,
        followed: TerminalActivitySnapshot::Unavailable,
    }
}

async fn snapshot(socket: &mut ActivitySocket) -> TerminalActivitySnapshot {
    snapshot_within(socket, Duration::from_secs(4)).await
}

async fn snapshot_within(socket: &mut ActivitySocket, limit: Duration) -> TerminalActivitySnapshot {
    let bytes = tokio::time::timeout(limit, socket.stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    socket.followed = terminal_activity::decode_following(&socket.followed, &bytes).unwrap();
    socket.followed.clone()
}

async fn subscribe(socket: &mut ActivitySocket, names: &[&str]) {
    subscribe_viewing(socket, names, None).await;
}

/// Names a session as [`HostSession::key`] does: `name`, or `host:name` on another host.
fn activity_session(key: &str) -> TerminalActivitySession {
    TerminalActivitySession::try_from(HostSession::from_key(key).unwrap()).unwrap()
}

/// Subscribes the sessions named by their keys.
async fn subscribe_viewing(socket: &mut ActivitySocket, keys: &[&str], viewed: Option<&str>) {
    let sessions = keys.iter().map(|key| activity_session(key)).collect();
    let viewed = viewed.map(activity_session);
    socket
        .send(bytes::Bytes::from(terminal_activity::encode_client(
            TerminalActivityClientFrame::Subscribe(
                TerminalActivitySubscriptions::try_new(sessions, viewed).unwrap(),
            ),
        )))
        .await
        .unwrap();
}

/// The activity a known snapshot reports for the session named by its key.
fn activity_of<'a>(
    snapshot: &'a TerminalActivitySnapshot,
    key: &str,
) -> Option<&'a TerminalSessionActivity> {
    let TerminalActivitySnapshot::Known(sessions) = snapshot else {
        return None;
    };
    sessions.iter().find_map(|(session, activity)| {
        (session.as_host_session().key() == key).then_some(activity)
    })
}

async fn observed(socket: &mut ActivitySocket, key: &str) -> Option<TerminalAttentionVersion> {
    for _ in 0..10 {
        if let Some(version) =
            activity_of(&snapshot(socket).await, key).and_then(|activity| activity.attention)
        {
            return Some(version);
        }
    }
    None
}

async fn refreshed(socket: &mut ActivitySocket, name: &str) -> Option<TerminalAttentionVersion> {
    tokio::time::sleep(Duration::from_millis(1100)).await;
    socket
        .send(bytes::Bytes::from(terminal_activity::encode_client(
            TerminalActivityClientFrame::Refresh,
        )))
        .await
        .unwrap();
    observed(socket, name).await
}

async fn advanced_within(
    socket: &mut ActivitySocket,
    key: &str,
    previous: TerminalAttentionVersion,
    limit: Duration,
) -> TerminalAttentionVersion {
    tokio::time::timeout(limit, async {
        loop {
            if let Some(version) = activity_of(&snapshot_within(socket, limit).await, key)
                .and_then(|activity| activity.attention)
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
    append_line(&directory.join(format!("output-{name}")), line);
}

fn append_line(path: &Path, line: &str) {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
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

async fn wait_for_observer_starts(directory: &Path, name: &str, starts: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while std::fs::read_to_string(directory.join("observers"))
        .unwrap_or_default()
        .lines()
        .filter(|observer| *observer == name)
        .count()
        < starts
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the {name} observer never started {starts} times"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The fixture starts following its output file just after it records the observer.
    tokio::time::sleep(Duration::from_millis(500)).await;
}

fn scan_count(directory: &Path) -> usize {
    std::fs::read_to_string(directory.join("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Waits until the monitor stops scanning, which it does once no subscriber or push target
/// needs any session.
async fn wait_for_scans_to_stop(directory: &Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let scanned = scan_count(directory);
        // Longer than the monitor's two-second scan interval.
        tokio::time::sleep(Duration::from_millis(2200)).await;
        if scan_count(directory) == scanned {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "tmux scans never stopped"
        );
    }
}

#[tokio::test]
async fn another_hosts_mimux_hears_only_the_sessions_it_follows() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let mut socket = connect(server.port()).await;
    socket
        .send(bytes::Bytes::from(
            terminal_activity::encode_host_subscription(
                &TerminalActivitySubscriptions::try_new(vec![activity_session("work")], None)
                    .unwrap(),
            ),
        ))
        .await
        .unwrap();
    let mut followed = None;
    for _ in 0..10 {
        let current = snapshot(&mut socket).await;
        if activity_of(&current, "work").is_some_and(|activity| activity.attention.is_some()) {
            followed = Some(current);
            break;
        }
    }
    assert!(
        activity_of(&followed.unwrap(), "work-1").is_none(),
        "this machine's other sessions stay out of the frames"
    );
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
    emit_output(fixture.path(), "work", "%output %0 real-output");
    assert_eq!(refreshed(&mut first, "work").await.unwrap(), initial);
    emit_output(fixture.path(), "work", "%output %1 ring\\007");
    let rang = advanced_within(&mut first, "work", initial, Duration::from_secs(4)).await;
    assert_eq!(observed(&mut second, "work").await.unwrap(), rang);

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
    write_panes(fixture.path(), "%0\twork\t1\tclaude\t\u{2733} Fix bug\n");
    let recovered = snapshot(&mut first).await;
    assert_eq!(
        recovered,
        TerminalActivitySnapshot::Known(
            TerminalSessionActivities::try_new([(
                activity_session("work"),
                TerminalSessionActivity {
                    attention: Some(rang),
                    title: TerminalTitle::from_text("\u{2733} Fix bug"),
                    tool: None,
                }
            )])
            .unwrap()
        )
    );
    assert_eq!(observed(&mut second, "work").await.unwrap(), rang);

    first.close().await.unwrap();
    emit_output(
        fixture.path(),
        "work",
        "%extended-output %0 0 : more-output\\007",
    );
    assert!(observed(&mut second, "work").await.unwrap().follows(rang));
    second.close().await.unwrap();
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
async fn notification_requests_advance_attention_but_titles_and_short_commands_do_not() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work"]).await;
    let initial = observed(&mut socket, "work").await.unwrap();

    emit_output(fixture.path(), "work", "%output %0 \\033]0;title\\007");
    write_panes(
        fixture.path(),
        "%0\twork\t1\tzsh\t\n%1\twork\t0\tzsh\t\n%2\twork-1\t1\tzsh\t\n",
    );
    let scanned = scan_count(fixture.path());
    wait_for_scans(fixture.path(), scanned + 1).await;
    assert_eq!(refreshed(&mut socket, "work").await.unwrap(), initial);

    emit_output(
        fixture.path(),
        "work",
        "%output %0 \\033]777;notify;Build;\n%output %0 done\\007",
    );
    advanced_within(&mut socket, "work", initial, Duration::from_secs(4)).await;
}

#[tokio::test]
async fn a_title_update_publishes_before_the_next_periodic_scan() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work"]).await;
    observed(&mut socket, "work").await.unwrap();
    wait_for_observer_starts(fixture.path(), "work", 1).await;
    let scanned = scan_count(fixture.path());
    wait_for_scans(fixture.path(), scanned + 1).await;

    write_panes(
        fixture.path(),
        "%0\twork\t0\tzsh\t\n%1\twork\t1\tclaude\t\u{2736} Fix bug\n%2\twork-1\t1\tzsh\t\n",
    );
    emit_output(
        fixture.path(),
        "work",
        "%output %1 \\033]2;\u{2736} Fix bug\\007",
    );
    let title = TerminalTitle::from_text("\u{2736} Fix bug");
    // Well within the two-second interval that follows the scan just observed.
    tokio::time::timeout(Duration::from_secs(1), async {
        while titled(&snapshot(&mut socket).await, "work") != title {}
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn the_tool_in_front_of_a_sessions_shown_pane_rides_its_activity() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work"]).await;
    let tool = |snapshot: &TerminalActivitySnapshot| {
        activity_of(snapshot, "work").and_then(|activity| activity.tool)
    };

    write_panes(
        fixture.path(),
        "%0\twork\t0\tzsh\t\n%1\twork\t1\tgit-tools\tgtl\n%2\twork-1\t1\tzsh\t\n",
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while tool(&snapshot(&mut socket).await) != Some(TerminalTool::Gtl) {}
    })
    .await
    .unwrap();
    write_panes(
        fixture.path(),
        "%0\twork\t0\tpwf\t\n%1\twork\t1\tzsh\t\n%2\twork-1\t1\tzsh\t\n",
    );
    let cleared = tokio::time::timeout(Duration::from_secs(10), async {
        while tool(&snapshot(&mut socket).await).is_some() {}
    })
    .await;
    assert!(
        cleared.is_ok(),
        "a tool in a pane the session does not show leaves it without one"
    );
}

fn titled(snapshot: &TerminalActivitySnapshot, key: &str) -> Option<TerminalTitle> {
    activity_of(snapshot, key).and_then(|activity| activity.title.clone())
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
        ProjectChanges, UpdateProjectRequest, project_service_client::ProjectServiceClient,
    };
    let channel = support::connect(port).await;
    let mut projects = ProjectServiceClient::new(channel);
    projects
        .create_project(support::create_project_request(&support::new_project(
            "WRK", "Work", directory, "work",
        )))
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
async fn push_active_projects_notify_unviewed_attention_once_until_viewed() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let push_service = FakePushService::start().await;
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let device_secret = register_device(server.port(), push_service.port).await;
    assert_eq!(scan_count(fixture.path()), 0);
    enable_project_push(server.port(), root.path()).await;

    wait_for_observer_starts(fixture.path(), "work", 1).await;
    emit_output(
        fixture.path(),
        "work",
        "%output %0 \\033Ptmux;\\033\\033]777;notify;Build;Tests passed\\007\\033\\134",
    );
    assert!(push_service.wait_for(1, Duration::from_secs(8)).await);
    let payload = push_service.payload(0, &device_secret);
    assert_eq!(payload["web_push"], 8030);
    assert_eq!(payload["notification"]["title"], "Work");
    assert_eq!(payload["notification"]["body"], "Build: Tests passed");
    assert_eq!(
        payload["notification"]["navigate"],
        format!(
            "https://mimux.example/terminal?term={}:work",
            support::HOST_NAME
        ),
        "the link names this machine, so the app opens its session from either box"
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

#[tokio::test(flavor = "multi_thread")]
async fn resuming_a_paused_project_restores_its_pushes() {
    use mimux_wire::pb::{
        PauseProjectRequest, ResumeProjectRequest, project_service_client::ProjectServiceClient,
    };
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let push_service = FakePushService::start().await;
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    register_device(server.port(), push_service.port).await;
    enable_project_push(server.port(), root.path()).await;
    wait_for_observer_starts(fixture.path(), "work", 1).await;
    let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);

    projects
        .pause_project(PauseProjectRequest {
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "WRK".to_owned(),
            )),
        })
        .await
        .unwrap();
    wait_for_scans_to_stop(fixture.path()).await;
    projects
        .resume_project(ResumeProjectRequest {
            selection: Some(
                mimux_wire::pb::resume_project_request::Selection::ProjectId("WRK".to_owned()),
            ),
        })
        .await
        .unwrap();

    wait_for_observer_starts(fixture.path(), "work", 2).await;
    emit_output(fixture.path(), "work", "%output %0 ring\\007");
    assert!(push_service.wait_for(1, Duration::from_secs(8)).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn push_reaches_indexed_sessions_discovered_from_tmux() {
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    write_panes(fixture.path(), "%0\twork\t1\tzsh\t\n%3\twork-7\t1\tzsh\t\n");
    let push_service = FakePushService::start().await;
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    let device_secret = register_device(server.port(), push_service.port).await;
    enable_project_push(server.port(), root.path()).await;

    wait_for_observer_starts(fixture.path(), "work-7", 1).await;
    emit_output(fixture.path(), "work-7", "%output %3 ring\\007");
    assert!(push_service.wait_for(1, Duration::from_secs(8)).await);
    let payload = push_service.payload(0, &device_secret);
    assert_eq!(payload["notification"]["title"], "Work \u{b7} work-7");
    assert_eq!(payload["notification"]["tag"], "work-7");
}

async fn report_desk_presence(port: u16, presence: mimux_wire::pb::DeskPresence) {
    use mimux_wire::pb::{
        ReportDeskPresenceRequest, push_notification_service_client::PushNotificationServiceClient,
    };
    PushNotificationServiceClient::new(support::connect(port).await)
        .report_desk_presence(ReportDeskPresenceRequest {
            presence: presence.into(),
        })
        .await
        .unwrap();
}

/// Reports that the agent in pane `%0`, session `work`, asks permission, as its hooks do.
async fn stage_agent_wait(port: u16, root: &Path) {
    use std::os::unix::fs::MetadataExt as _;

    use mimux_models::{
        agents::{
            AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentSessionStartSource,
            AgentStep, AgentTaskIds, AgentText, AgentThreadKey, AgentTime, AgentToolName,
        },
        terminal_activity::TerminalPaneId,
    };
    use mimux_wire::{
        agents::session_environment::AgentReportPanes,
        pb::{self, agent_service_client::AgentServiceClient},
    };
    let socket = std::fs::canonicalize(root.join("tmux-tmpdir"))
        .unwrap()
        .join(format!("tmux-{}", std::fs::metadata(root).unwrap().uid()))
        .join("default");
    let mut agents = AgentServiceClient::new(support::connect(port).await);
    let events = [
        AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        AgentEvent::PromptSubmitted,
        AgentEvent::PermissionRequested(AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        }),
    ];
    for (at, event) in (1..).zip(events) {
        let report = AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
            },
            pane: AgentReportPanes::tmux(
                socket.to_string_lossy().into_owned(),
                TerminalPaneId::new(0),
            ),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::try_new(Vec::new()).unwrap(),
            claude_home: None,
            working_directory: None,
            event,
        };
        agents
            .report_agent_event(pb::ReportAgentEventRequest::from(&report))
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_active_desk_holds_an_agents_wait_until_the_screen_locks() {
    use mimux_wire::pb::DeskPresence;
    let root = tempfile::tempdir().unwrap();
    let fixture = fixture();
    let push_service = FakePushService::start().await;
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), true));
    register_device(server.port(), push_service.port).await;
    enable_project_push(server.port(), root.path()).await;
    wait_for_observer_starts(fixture.path(), "work", 1).await;
    wait_for_observer_starts(fixture.path(), "work-1", 1).await;

    report_desk_presence(server.port(), DeskPresence::Active).await;
    emit_output(fixture.path(), "work-1", "%output %2 ring\\007");
    assert!(
        push_service.wait_for(1, Duration::from_secs(4)).await,
        "a bell without a waiting agent is not held"
    );
    stage_agent_wait(server.port(), root.path()).await;
    assert!(
        !push_service.wait_for(2, Duration::from_secs(3)).await,
        "the desk alerts the owner to the agent first"
    );
    report_desk_presence(server.port(), DeskPresence::Away).await;
    assert!(
        push_service.wait_for(2, Duration::from_secs(4)).await,
        "locking the screen sends the held push"
    );
    let invalid =
        mimux_wire::pb::push_notification_service_client::PushNotificationServiceClient::new(
            support::connect(server.port()).await,
        )
        .report_desk_presence(mimux_wire::pb::ReportDeskPresenceRequest { presence: 0 })
        .await;
    assert_eq!(invalid.unwrap_err().code(), tonic::Code::InvalidArgument);
}
