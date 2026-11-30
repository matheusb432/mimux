//! Replicates the workspace between two hermetic servers that reach each other through a fake
//! `ssh`, which relays each `mimux workspace watch` to the record stream of the server its host
//! names, as the host's own `mimux workspace watch` would.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures_util::SinkExt as _;
use mimux_wire::pb;
use prost::Message as _;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};

use super::{STREAM_WAIT_MAX, support};

mod access;
mod edits;
mod joining;
mod layer;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// Relays each workspace watch to the server its host names; `workspace-predates` answers as a
/// Mimux whose argument parser predates the command, and other commands fail as unreachable.
const RELAY_SSH_FIXTURE: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'workspace' 'watch'"*)
    if test -f "$root/workspace-predates"; then
      printf "error: unrecognized subcommand 'workspace'\n" >&2; exit 2
    fi
    exec bash "$root/relay.bash" "$@" ;;
  *"'mimux' 'workspace' 'backup'"*|*"'mimux' 'workspace' 'adopt'"*)
    exec bash "$root/relay.bash" "$@" ;;
  *) printf 'unreachable in this test\n' >&2; exit 255 ;;
esac
"#;

/// Sends the host `ssh` dialed and the remote command to the relay, then copies frames both ways.
const RELAY_SCRIPT: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
host="${@: -2:1}"
exec 3<>"/dev/tcp/127.0.0.1/$(cat "$root/relay-port")"
printf '%s\n%s\n' "$host" "$remote" >&3
cat <&0 >&3 &
exec cat <&3
"#;

/// Connects each relayed watch to the record stream of the server its host names, opened as the
/// watch's environment asks, and writes its responses as length-prefixed frames; a host without
/// a route answers nothing, as one that cannot be reached.
struct Relay {
    port: u16,
    routes: Arc<Mutex<HashMap<String, u16>>>,
    rewrites: Rewrites,
    _task: tokio::task::JoinHandle<()>,
}

/// How the relay alters each host's stream: the format its announcement claims, and the
/// presence lists it adds after the announcement, as another build of the host would send them.
#[derive(Clone, Default)]
struct Rewrite {
    format: Option<u32>,
    presence: Vec<pb::WorkspacePresence>,
}

type Rewrites = Arc<Mutex<HashMap<String, Rewrite>>>;

impl Relay {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes = Arc::new(Mutex::new(HashMap::new()));
        let rewrites = Rewrites::default();
        let (accepted, rewritten) = (Arc::clone(&routes), Arc::clone(&rewrites));
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(relay(
                    connection,
                    Arc::clone(&accepted),
                    Arc::clone(&rewritten),
                ));
            }
        });
        Self {
            port,
            routes,
            rewrites,
            _task: task,
        }
    }

    /// Makes `host`'s streams announce `format`, or its own format again without one.
    fn announce_format(&self, host: &str, format: Option<u32>) {
        self.rewrites
            .lock()
            .unwrap()
            .entry(host.to_owned())
            .or_default()
            .format = format;
    }

    /// Adds `presence` to `host`'s streams after their announcement.
    fn add_presence(&self, host: &str, presence: Vec<pb::WorkspacePresence>) {
        self.rewrites
            .lock()
            .unwrap()
            .entry(host.to_owned())
            .or_default()
            .presence = presence;
    }

    fn route(&self, host: &str, port: u16) {
        self.routes.lock().unwrap().insert(host.to_owned(), port);
    }

    fn cut(&self, host: &str) {
        self.routes.lock().unwrap().remove(host);
    }
}

fn assignments(remote: &str) -> HashMap<String, String> {
    remote
        .split(' ')
        .map(|word| word.trim_matches('\''))
        .filter_map(|word| word.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

async fn relay(
    connection: tokio::net::TcpStream,
    routes: Arc<Mutex<HashMap<String, u16>>>,
    rewrites: Rewrites,
) {
    let (input, mut output) = connection.into_split();
    let mut input = tokio::io::BufReader::new(input);
    let (mut host, mut remote) = (String::new(), String::new());
    input.read_line(&mut host).await.unwrap();
    input.read_line(&mut remote).await.unwrap();
    let Some(port) = routes.lock().unwrap().get(host.trim()).copied() else {
        return;
    };
    let rewrite = rewrites
        .lock()
        .unwrap()
        .get(host.trim())
        .cloned()
        .unwrap_or_default();
    let words: Vec<&str> = remote
        .trim()
        .split(' ')
        .map(|word| word.trim_matches('\''))
        .collect();
    if let Some(answer) = answer_command(port, &words).await {
        let _ = output.write_all(answer.as_bytes()).await;
        return;
    }
    let variables = assignments(remote.trim());
    let request = mimux_wire::workspace::watch_environment::watch_request(|name| {
        variables.get(name).cloned()
    });
    let connection = support::stream_connection(port).await;
    let mut stream = connection
        .open(pb::stream_open::Request::Workspace(request))
        .await
        .unwrap();
    let mut acknowledgements = support::received_frames(input);
    loop {
        tokio::select! {
            acknowledgement = acknowledgements.recv() => {
                let Some(acknowledgement) = acknowledgement else { break };
                if stream.send(acknowledgement.into()).await.is_err() {
                    break;
                }
            }
            response = stream.message::<pb::WatchWorkspaceResponse>() => {
                let Ok(Some(mut response)) = response else { break };
                let mut responses = Vec::new();
                if let Some(pb::watch_workspace_response::Response::Announcement(announcement)) =
                    &mut response.response
                {
                    if let Some(format) = rewrite.format {
                        announcement.format = format;
                    }
                    responses.extend(rewrite.presence.iter().map(|presence| {
                        pb::WatchWorkspaceResponse {
                            response: Some(pb::watch_workspace_response::Response::Presence(
                                presence.clone(),
                            )),
                        }
                    }));
                }
                responses.insert(0, response);
                let mut written = true;
                for response in responses {
                    let frame = response.encode_to_vec();
                    let length = u32::try_from(frame.len()).unwrap().to_be_bytes();
                    written = written
                        && output.write_all(&length).await.is_ok()
                        && output.write_all(&frame).await.is_ok();
                }
                if !written {
                    break;
                }
            }
        }
    }
}

/// Answers `mimux workspace backup` and `adopt` as the host's own CLI would, through its server.
async fn answer_command(port: u16, words: &[&str]) -> Option<String> {
    let position = words.iter().position(|word| *word == "workspace")?;
    let mut workspace =
        pb::workspace_service_client::WorkspaceServiceClient::new(support::connect(port).await);
    match words.get(position + 1..)? {
        ["backup", "--label", label, ..] => {
            let path = workspace
                .back_up_database(pb::BackUpDatabaseRequest {
                    label: (*label).to_owned(),
                })
                .await
                .unwrap()
                .into_inner()
                .path;
            Some(serde_json::json!({ "path": path }).to_string())
        }
        ["adopt", host, options @ ..] => {
            let adopted = workspace
                .adopt_workspace(pb::AdoptWorkspaceRequest {
                    host: (*host).to_owned(),
                    rehearse: options.contains(&"--rehearse"),
                })
                .await
                .unwrap()
                .into_inner();
            let refused: Vec<_> = adopted
                .refused
                .iter()
                .map(|record| {
                    serde_json::json!({
                        "kind": record.kind, "key": record.key, "reason": record.reason,
                    })
                })
                .collect();
            Some(
                serde_json::json!({
                    "adopted": adopted.adopted, "deleted": adopted.deleted,
                    "committed": adopted.committed, "refused": refused,
                })
                .to_string(),
            )
        }
        _ => None,
    }
}

/// A hermetic server named `name` that replicates `other` through the relay.
struct Peer {
    root: tempfile::TempDir,
    /// The server binary beside a `mimux` that reports the peer's Tailscale origin.
    installation: tempfile::TempDir,
    server: support::ServerProcess,
}

impl Peer {
    fn database(&self) -> PathBuf {
        data_home(self.root.path()).join("mimux").join("mimux.db")
    }

    fn bin(&self) -> PathBuf {
        self.root.path().join("bin")
    }

    async fn channel(&self) -> support::Channel {
        support::connect(self.server.port()).await
    }

    fn restart(self) -> Self {
        let Self {
            root,
            installation,
            server,
        } = self;
        let server =
            server.restart(|port| spawn_peer_server(port, root.path(), installation.path()));
        Self {
            root,
            installation,
            server,
        }
    }

    /// Reads one value from the server's database, as the server last committed it.
    async fn scalar<T>(&self, statement: &'static str) -> T
    where
        T: for<'row> sqlx::Decode<'row, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite> + Send + Unpin,
    {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(self.database())
                    .read_only(true),
            )
            .await
            .unwrap();
        let value = sqlx::query_scalar(statement)
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        value
    }

    /// Waits until `statement` reads `wanted`, returning what it read last.
    async fn wait_for<T>(&self, statement: &'static str, wanted: &T) -> T
    where
        T: for<'row> sqlx::Decode<'row, sqlx::Sqlite>
            + sqlx::Type<sqlx::Sqlite>
            + Send
            + Unpin
            + PartialEq,
    {
        let deadline = Instant::now() + STREAM_WAIT_MAX;
        loop {
            let read: T = self.scalar(statement).await;
            if read == *wanted || Instant::now() > deadline {
                return read;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Writes to the server's database beside it, as another process on the box would.
    async fn execute_statement(&self, statement: &'static str) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(self.database()))
            .await
            .unwrap();
        sqlx::raw_sql(statement).execute(&pool).await.unwrap();
        pool.close().await;
    }

    async fn sync(&self) {
        pb::workspace_service_client::WorkspaceServiceClient::new(self.channel().await)
            .sync_workspace_peers(pb::SyncWorkspacePeersRequest {})
            .await
            .unwrap();
    }

    async fn replication(&self) -> pb::GetWorkspaceReplicationResponse {
        pb::workspace_service_client::WorkspaceServiceClient::new(self.channel().await)
            .get_workspace_replication(pb::GetWorkspaceReplicationRequest {})
            .await
            .unwrap()
            .into_inner()
    }
}

fn data_home(root: &Path) -> PathBuf {
    root.join(".run/dev-state/data")
}

fn spawn_peer_server(port: u16, root: &Path, installation: &Path) -> std::process::Child {
    support::isolated_command(
        &installation.join("mimux-server"),
        root,
        &[&root.join("bin")],
    )
    .args(["--hermetic", "--port", &port.to_string()])
    .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
    .env("MIMUX_CONFIG", root.join("config.toml"))
    .stdout(Stdio::piped())
    .spawn()
    .unwrap()
}

/// A database both peers start from, as a first merge leaves them: one workspace, every record
/// under the same shared identity, holding the project `ALP` in the profile `work`.
async fn shared_database(directory: &Path) -> PathBuf {
    let home = data_home(directory);
    support::migrate_data_home(&home);
    let database = home.join("mimux").join("mimux.db");
    let pool = mimux_infra::db::build_runtime_pool(&database)
        .await
        .unwrap();
    for statement in [
        "INSERT INTO profile (name, position, appearance_color) VALUES ('work', 0, '#f47700')",
        "INSERT INTO profile (name, position, appearance_color) VALUES ('play', 1, '#ef72a8')",
        "INSERT INTO project (project_id, display_name, directory, mux_session_name) \
         VALUES ('ALP', 'Alpha', '/tmp', 'alpha')",
        "INSERT INTO profile_project (profile_id, project_id, position) \
         SELECT profile_id, 'ALP', 0 FROM profile WHERE name = 'work'",
        "PRAGMA wal_checkpoint(TRUNCATE)",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    pool.close().await;
    database
}

async fn peer(name: &str, other: &str, relay: &Relay, shared: &Path) -> Peer {
    peer_with(name, other, relay, shared, true).await
}

/// A server named `name` that lists `other` as a host, started from a copy of `shared`, which
/// has joined `other` when `joined`.
async fn peer_with(name: &str, other: &str, relay: &Relay, shared: &Path, joined: bool) -> Peer {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(FIXTURE_RUNNER, bin.join("ssh")).unwrap();
    std::fs::write(bin.join("ssh.fixture"), RELAY_SSH_FIXTURE).unwrap();
    std::fs::write(bin.join("relay.bash"), RELAY_SCRIPT).unwrap();
    std::fs::write(bin.join("relay-port"), relay.port.to_string()).unwrap();
    std::fs::write(
        root.path().join("config.toml"),
        format!("[remote]\nname = \"{name}\"\nhosts = [\"{other}\"]\n"),
    )
    .unwrap();
    let home = data_home(root.path());
    std::fs::create_dir_all(home.join("mimux")).unwrap();
    let database = home.join("mimux").join("mimux.db");
    std::fs::copy(shared, &database).unwrap();
    support::migrate_data_home(&home);
    if joined {
        let pool = mimux_infra::db::build_runtime_pool(&database)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)",
        )
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }
    let installation = announcing_installation(name);
    let server = support::spawn_on_free_port(|port| {
        spawn_peer_server(port, root.path(), installation.path())
    });
    relay.route(name, server.port());
    Peer {
        root,
        installation,
        server,
    }
}

/// The Tailscale origin a peer named `name` reports serving the app at.
fn tailscale_origin(name: &str) -> String {
    format!("https://{name}.fixture.ts.net")
}

/// The server binary beside a `mimux` whose `tailscale status` reports the peer serving the app
/// at [`tailscale_origin`], as the server asks its own CLI.
fn announcing_installation(name: &str) -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt as _;
    let binary = Path::new(env!("CARGO_BIN_EXE_mimux-dev"));
    let installation = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
    std::fs::hard_link(binary, installation.path().join("mimux-server")).unwrap();
    let cli = installation.path().join("mimux");
    std::fs::write(
        &cli,
        format!(
            "#!/bin/sh\n[ \"$4\" = status ] || exit 2\nprintf '%s' \
             '{{\"schema_version\":1,\"state\":\"enabled\",\"url\":\"{}\"}}'\n",
            tailscale_origin(name)
        ),
    )
    .unwrap();
    std::fs::set_permissions(cli, std::fs::Permissions::from_mode(0o700)).unwrap();
    installation
}

/// Two peers, `tower` and `gus`, that replicate each other.
async fn peers(relay: &Relay) -> (Peer, Peer) {
    let shared = tempfile::tempdir().unwrap();
    let database = shared_database(shared.path()).await;
    let tower = peer("tower", "gus", relay, &database).await;
    let gus = peer("gus", "tower", relay, &database).await;
    tower.sync().await;
    gus.sync().await;
    (tower, gus)
}

async fn set_file_icon_theme(peer: &Peer, theme: pb::FileIconTheme) {
    pb::system_settings_service_client::SystemSettingsServiceClient::new(peer.channel().await)
        .set_file_icon_theme(pb::SetFileIconThemeRequest {
            file_icon_theme: theme.into(),
        })
        .await
        .unwrap();
}

async fn profile_id(peer: &Peer, name: &'static str) -> i64 {
    match name {
        "work" => {
            peer.scalar("SELECT profile_id FROM profile WHERE name = 'work'")
                .await
        }
        _ => {
            peer.scalar("SELECT profile_id FROM profile WHERE name = 'play'")
                .await
        }
    }
}

const SAVED_TABS: &str = "SELECT ifnull(group_concat(host || ':' || session_name, ' '), '') \
     FROM (SELECT host, session_name FROM project_terminal_tab \
           WHERE project_id = 'ALP' ORDER BY position)";
const FILE_ICON_THEME: &str = "SELECT file_icon_theme FROM system_settings";
const DEVICES: &str = "SELECT count(*) FROM paired_device";

/// A database migrated on its own, as each box's is, holding what `statements` add.
async fn database_with(directory: &Path, statements: &[&'static str]) -> PathBuf {
    let home = data_home(directory);
    support::migrate_data_home(&home);
    let database = home.join("mimux").join("mimux.db");
    let pool = mimux_infra::db::build_runtime_pool(&database)
        .await
        .unwrap();
    for statement in statements
        .iter()
        .chain(&["PRAGMA wal_checkpoint(TRUNCATE)"])
    {
        sqlx::raw_sql(*statement).execute(&pool).await.unwrap();
    }
    pool.close().await;
    database
}
