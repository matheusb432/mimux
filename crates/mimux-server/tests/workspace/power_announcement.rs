//! A box that goes down tells the peers that follow its records before it closes their streams, and
//! logs as told only those that were.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use futures_util::SinkExt as _;
use mimux_models::RemoteHostPowerChangeKind;
use mimux_wire::pb;
use prost::Message as _;

use super::{STREAM_WAIT_MAX, support};
use crate::support::{
    fake_logind::{FakeLogind, Inhibitor},
    streaming::{ClientStream, StreamConnection},
};

/// Less than a power announcement's frame, so a peer that stops reading holds it back.
const UNREAD_BYTES_MAX: u32 = 16;
/// How long a slow peer takes before it reads the announcement.
const SLOW_PEER_DELAY: Duration = Duration::from_millis(300);
/// The longest logind waits for the box, as a test sees it.
const HELD_DURATION_MAX: Duration = Duration::from_millis(1_700);
/// What a peer that ends its part at once must leave logind's wait far below.
const HELD_DURATION_PROMPT_MAX: Duration = Duration::from_millis(1_000);

const ALL_TOLD: &str = "this machine goes down; the other boxes and its clients were told";
const CLIENTS_TOLD: &str =
    "this machine goes down; its clients were told, and no other box shares its workspace";
const SOME_UNTOLD: &str =
    "this machine goes down; not every other box and client is known to have been told";

/// A box whose server follows a stand-in logind.
struct AnnouncingBox {
    root: tempfile::TempDir,
    logind: FakeLogind,
    server: support::ServerProcess,
    machine_held: Inhibitor,
}

impl AnnouncingBox {
    async fn start() -> Self {
        Self::start_joined(&[]).await
    }

    /// Starts the box joined to `peers`, none of which its `ssh` reaches, and waits until its
    /// server knows them.
    async fn start_joined(peers: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut logind = FakeLogind::start(&root.path().join("system-bus")).await;
        join(root.path(), peers).await;
        let executables = root.path().join("bin");
        std::fs::create_dir_all(&executables).unwrap();
        let ssh = executables.join("ssh");
        std::fs::write(&ssh, "#!/bin/sh\nexit 255\n").unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let configuration = root.path().join("config.toml");
        std::fs::write(
            &configuration,
            format!(
                "[remote]\nname = \"{}\"\nhosts = {peers:?}\n",
                support::HOST_NAME
            ),
        )
        .unwrap();
        let server = support::spawn_on_free_port(|port| {
            support::server_command(root.path(), &[&executables])
                .env("MIMUX_CONFIG", &configuration)
                .args(["--hermetic", "--port", &port.to_string()])
                .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
                .env("DBUS_SYSTEM_BUS_ADDRESS", logind.address())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        });
        let machine_held = logind.delay_inhibitor().await;
        wait_until_joined(server.port(), peers).await;
        Self {
            root,
            logind,
            server,
            machine_held,
        }
    }

    /// Has logind say the machine is about to sleep.
    async fn go_to_sleep(self) -> SleepingBox {
        let released = tokio::spawn(self.machine_held.released());
        self.logind.prepare_for_sleep(true).await;
        SleepingBox {
            root: self.root,
            released,
            _logind: self.logind,
            _server: self.server,
        }
    }
}

/// Joins the box whose data lives under `root` to `peers`.
async fn join(root: &Path, peers: &[&str]) {
    let data = root.join(".run/dev-state/data");
    support::migrate_data_home(&data);
    let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(&data))
        .await
        .unwrap();
    for peer in peers {
        sqlx::query(
            "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)",
        )
        .bind(peer)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
}

async fn wait_until_joined(port: u16, peers: &[&str]) {
    let mut workspace =
        pb::workspace_service_client::WorkspaceServiceClient::new(support::connect(port).await);
    let joined = tokio::time::timeout(STREAM_WAIT_MAX, async {
        loop {
            let replicated = workspace
                .get_workspace_replication(pb::GetWorkspaceReplicationRequest {})
                .await
                .unwrap()
                .into_inner()
                .peers;
            if peers.iter().all(|peer| {
                replicated
                    .iter()
                    .any(|replicated| replicated.machine == *peer && replicated.state.is_some())
            }) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(joined.is_ok(), "the box never knew {peers:?}");
}

/// A box that logind told it is about to sleep.
struct SleepingBox {
    root: tempfile::TempDir,
    released: tokio::task::JoinHandle<Duration>,
    _logind: FakeLogind,
    _server: support::ServerProcess,
}

impl SleepingBox {
    /// Waits until the box lets the machine go, returning how long logind waited and what the box
    /// logged.
    async fn let_go(&mut self) -> (Duration, serde_json::Value) {
        let held_for = (&mut self.released).await.unwrap();
        let log = self
            .root
            .path()
            .join(".run/dev-state/logs/mimux-server.jsonl");
        let logged = support::logged_event(&log, goes_down).await.unwrap();
        (held_for, logged["fields"].clone())
    }
}

fn goes_down(event: &serde_json::Value) -> bool {
    event["fields"]["message"]
        .as_str()
        .is_some_and(|message| message.starts_with("this machine goes down"))
}

/// What a peer reads of the box's records before it stops reading.
#[derive(Clone, Copy, Eq, PartialEq)]
enum ReadFirst {
    Announcement,
    Records,
}

impl ReadFirst {
    fn ends_with(self, response: &pb::watch_workspace_response::Response) -> bool {
        match response {
            pb::watch_workspace_response::Response::Announcement(_) => self == Self::Announcement,
            pb::watch_workspace_response::Response::Records(records) => !records.more,
            pb::watch_workspace_response::Response::Presence(_) => false,
        }
    }
}

/// A peer that follows a box's records.
struct Peer {
    connection: StreamConnection,
    stream: ClientStream,
}

impl Peer {
    async fn follow(port: u16, acknowledges_as: Option<&str>, read_first: ReadFirst) -> Self {
        let connection = StreamConnection::connect_holding_back(
            support::stream_bootstrap(port).await,
            &format!("http://127.0.0.1:{port}"),
            UNREAD_BYTES_MAX,
        )
        .await
        .unwrap();
        let mut stream = connection
            .open(pb::stream_open::Request::Workspace(
                pb::WatchWorkspaceRequest {
                    cursor: None,
                    acknowledging_machine: acknowledges_as.map(str::to_owned),
                },
            ))
            .await
            .unwrap();
        let read = tokio::time::timeout(STREAM_WAIT_MAX, async {
            while !read_first.ends_with(&next_response(&mut stream).await.unwrap()) {}
        })
        .await;
        assert!(read.is_ok(), "the box sent too little of its records");
        Self { connection, stream }
    }

    /// Reads until the box says it goes down, returning the acknowledgement it asks for, if any;
    /// `None` when the stream ends first.
    async fn read_announcement(&mut self) -> Option<Option<u64>> {
        while let Some(response) = next_response(&mut self.stream).await {
            let pb::watch_workspace_response::Response::Presence(presence) = response else {
                continue;
            };
            let acknowledgement = presence.acknowledgement;
            let list = mimux_replica_models::PresenceList::try_from(presence).unwrap();
            if mimux_wire::host_power::decode_power_presence(&list)
                .unwrap()
                .is_some_and(|announcement| {
                    matches!(announcement.kind, RemoteHostPowerChangeKind::Down(_))
                })
            {
                return Some(acknowledgement);
            }
        }
        None
    }

    async fn acknowledge(&mut self, acknowledgement: u64) {
        self.stream
            .send(
                pb::WorkspacePresenceAcknowledgement { acknowledgement }
                    .encode_to_vec()
                    .into(),
            )
            .await
            .unwrap();
    }
}

async fn next_response(
    stream: &mut ClientStream,
) -> Option<pb::watch_workspace_response::Response> {
    tokio::time::timeout(
        STREAM_WAIT_MAX,
        stream.message::<pb::WatchWorkspaceResponse>(),
    )
    .await
    .unwrap()
    .ok()??
    .response
}

/// Asserts that `fields` logs `message` and how many peers were `[told, unconfirmed, silent, gone,
/// absent]`.
fn assert_logged(fields: &serde_json::Value, message: &str, peers: [u64; 5]) {
    assert_eq!(fields["message"], message, "{fields}");
    assert_eq!(
        [
            "peers_told",
            "peers_unconfirmed",
            "peers_silent",
            "peers_gone",
            "peers_absent"
        ]
        .map(|field| fields[field].as_u64().unwrap()),
        peers,
        "{fields}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_peer_slow_to_read_gets_the_announcement_before_its_connection_closes() {
    for read_first in [ReadFirst::Announcement, ReadFirst::Records] {
        let announcing = AnnouncingBox::start().await;
        let mut peer = Peer::follow(announcing.server.port(), None, read_first).await;

        let mut sleeping = announcing.go_to_sleep().await;
        peer.connection.notice().await;
        let _ = tokio::time::timeout(SLOW_PEER_DELAY, peer.connection.closed()).await;

        assert_eq!(
            peer.read_announcement().await,
            Some(None),
            "the box closed its peer's connection before the peer read that the box goes down"
        );
        assert!(next_response(&mut peer.stream).await.is_none());
        let (held_for, logged) = sleeping.let_go().await;
        assert!(held_for < HELD_DURATION_MAX, "logind waited {held_for:?}");
        assert_logged(&logged, SOME_UNTOLD, [0, 1, 0, 0, 0]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_acknowledges_holds_the_machine_until_it_took_the_announcement() {
    for read_first in [ReadFirst::Announcement, ReadFirst::Records] {
        let announcing = AnnouncingBox::start().await;
        let mut peer =
            Peer::follow(announcing.server.port(), Some("following-box"), read_first).await;

        let mut sleeping = announcing.go_to_sleep().await;
        peer.connection.notice().await;
        let acknowledgement = peer.read_announcement().await.unwrap().unwrap();
        assert!(
            tokio::time::timeout(SLOW_PEER_DELAY, peer.connection.closed())
                .await
                .is_err(),
            "the box closed the connection of a peer that had not acknowledged"
        );
        assert!(!sleeping.released.is_finished());
        peer.acknowledge(acknowledgement).await;

        let (held_for, logged) = sleeping.let_go().await;
        assert!(held_for < HELD_DURATION_MAX, "logind waited {held_for:?}");
        assert_logged(&logged, ALL_TOLD, [1, 0, 0, 0, 0]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hung_peer_holds_the_machine_only_until_the_bound_and_no_client_from_its_notice() {
    let announcing = AnnouncingBox::start().await;
    let port = announcing.server.port();
    let hung = Peer::follow(port, Some("following-box"), ReadFirst::Records).await;
    let client = support::stream_connection(port).await;

    let mut sleeping = announcing.go_to_sleep().await;
    let asked = Instant::now();
    client.closed().await;
    let closed_after = asked.elapsed();
    assert!(!sleeping.released.is_finished());

    let (held_for, logged) = sleeping.let_go().await;
    assert!(
        closed_after < HELD_DURATION_PROMPT_MAX,
        "the client was closed after {closed_after:?}"
    );
    assert!(held_for < HELD_DURATION_MAX, "logind waited {held_for:?}");
    assert_logged(&logged, SOME_UNTOLD, [0, 0, 1, 0, 0]);
    assert_eq!(logged["clients_told"], 1, "{logged}");
    assert!(
        tokio::time::timeout(STREAM_WAIT_MAX, hung.connection.closed())
            .await
            .is_ok(),
        "the box kept the hung peer's connection"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_leaves_without_acknowledging_lets_the_machine_go_and_is_not_logged_as_told() {
    let announcing = AnnouncingBox::start().await;
    let mut leaving = Peer::follow(
        announcing.server.port(),
        Some("following-box"),
        ReadFirst::Records,
    )
    .await;

    let mut sleeping = announcing.go_to_sleep().await;
    leaving.read_announcement().await.unwrap();
    drop(leaving);

    let (held_for, logged) = sleeping.let_go().await;
    assert!(
        held_for < HELD_DURATION_PROMPT_MAX,
        "logind waited {held_for:?}"
    );
    assert_logged(&logged, SOME_UNTOLD, [0, 0, 0, 1, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_no_other_box_shares_a_workspace_with_logs_only_its_clients_as_told() {
    let announcing = AnnouncingBox::start().await;
    let mut sleeping = announcing.go_to_sleep().await;
    let (_, logged) = sleeping.let_go().await;
    assert_logged(&logged, CLIENTS_TOLD, [0, 0, 0, 0, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_joined_peer_that_does_not_follow_the_box_is_not_logged_as_told() {
    let announcing = AnnouncingBox::start_joined(&["absent-box"]).await;
    let mut sleeping = announcing.go_to_sleep().await;
    let (held_for, logged) = sleeping.let_go().await;
    assert!(
        held_for < HELD_DURATION_PROMPT_MAX,
        "logind waited {held_for:?} for a peer that follows nothing"
    );
    assert_logged(&logged, SOME_UNTOLD, [0, 0, 0, 0, 1]);

    let announcing = AnnouncingBox::start_joined(&["absent-box", "following-box"]).await;
    let mut peer = Peer::follow(
        announcing.server.port(),
        Some("following-box"),
        ReadFirst::Records,
    )
    .await;
    let mut sleeping = announcing.go_to_sleep().await;
    let acknowledgement = peer.read_announcement().await.unwrap().unwrap();
    peer.acknowledge(acknowledgement).await;
    let (_, logged) = sleeping.let_go().await;
    assert_logged(&logged, SOME_UNTOLD, [1, 0, 0, 0, 1]);
}
