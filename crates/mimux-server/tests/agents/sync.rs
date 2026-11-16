//! Replicates threads between hermetic servers that reach each other through a fake `ssh`, which
//! relays each `mimux agents watch` to the agents stream of the server its host names, as the
//! host's own `mimux agents watch` would; and drives the replication stream of one server.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_models::agents::{
    AgentActivity, AgentEvent, AgentHostSync, AgentSessionStartSource, AgentStatus,
    AgentSyncRowContent, AgentSyncRows, AgentThreadHistory, AgentThreadListing,
    AgentThreadReviewState, AgentTurnEnding,
};
use mimux_wire::pb;
use prost::Message as _;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _};

use super::{
    AgentFixture, PWF_FIXTURE, TMUX_FIXTURE, install, local_agent, snapshot_where, spawn_server,
    support, thread, watch,
};

/// Relays each agent watch to the server its host names, recording the watch's command in
/// `agent-watches`. `predates-sync` makes one watch predate replication, `agents-stalled` holds
/// watches before their first frame, and `agents-offline` refuses them; lists no sessions.
const RELAY_SSH_FIXTURE: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'agents' 'watch'"*)
    printf '%s\n' "$remote" >> "$root/agent-watches"
    if rm "$root/predates-sync" 2>/dev/null; then printf '\000\000\000\000'; exit 0; fi
    if test -f "$root/agents-stalled"; then
      touch "$root/agent-watch-stalled"
      while test -f "$root/agents-stalled"; do sleep 1; done
    fi
    if test -f "$root/agents-offline"; then cat "$root/agents-offline" >&2; exit 255; fi
    exec bash "$root/relay.bash" "$@" ;;
  *"'mimux' 'terminal' 'panes' '--json'"*) printf 'mimux: the server is not running\n' >&2; exit 5 ;;
  *) ;;
esac
"#;

/// Sends the host `ssh` dialed and the remote command to the relay, then copies its frames out.
const RELAY_SCRIPT: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
host="${@: -2:1}"
exec 3<>"/dev/tcp/127.0.0.1/$(cat "$root/relay-port")"
printf '%s\n%s\n' "$host" "$remote" >&3
exec cat <&3
"#;

/// Connects each relayed watch to the agents stream of the server its host names, opened as the
/// watch's environment asks, and writes its responses as length-prefixed frames.
struct Relay {
    port: u16,
    routes: Arc<Mutex<HashMap<String, u16>>>,
    _task: tokio::task::JoinHandle<()>,
}

impl Relay {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes = Arc::new(Mutex::new(HashMap::new()));
        let accepted = Arc::clone(&routes);
        let task = tokio::spawn(async move {
            while let Ok((connection, _)) = listener.accept().await {
                tokio::spawn(relay(connection, Arc::clone(&accepted)));
            }
        });
        Self {
            port,
            routes,
            _task: task,
        }
    }

    fn route(&self, host: &str, port: u16) {
        self.routes.lock().unwrap().insert(host.to_owned(), port);
    }
}

/// The variables `env` assigns in a remote command such as `'env' 'A=1' 'mimux' ...`.
fn assignments(remote: &str) -> HashMap<String, String> {
    remote
        .split(' ')
        .map(|word| word.trim_matches('\''))
        .filter_map(|word| word.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

async fn relay(connection: tokio::net::TcpStream, routes: Arc<Mutex<HashMap<String, u16>>>) {
    let (input, mut output) = connection.into_split();
    let mut input = tokio::io::BufReader::new(input);
    let (mut host, mut remote) = (String::new(), String::new());
    input.read_line(&mut host).await.unwrap();
    input.read_line(&mut remote).await.unwrap();
    let Some(port) = routes.lock().unwrap().get(host.trim()).copied() else {
        return;
    };
    let variables = assignments(remote.trim());
    let request =
        mimux_wire::agents::watch_environment::watch_request(|name| variables.get(name).cloned());
    let connection = support::stream_connection(port).await;
    let mut stream = connection
        .open(pb::stream_open::Request::Agents(request))
        .await
        .unwrap();
    let mut closed = [0; 1];
    loop {
        tokio::select! {
            _ = input.read(&mut closed) => break,
            response = stream.message::<pb::WatchAgentsResponse>() => {
                let Ok(Some(response)) = response else { break };
                let frame = response.encode_to_vec();
                let length = u32::try_from(frame.len()).unwrap().to_be_bytes();
                if output.write_all(&length).await.is_err()
                    || output.write_all(&frame).await.is_err()
                {
                    break;
                }
            }
        }
    }
}

/// A server named `name` that replicates `hosts` through `relay`.
async fn peer(name: &str, hosts: &[&str], relay: &Relay) -> AgentFixture {
    peer_in(tempfile::tempdir().unwrap(), name, hosts, relay).await
}

/// A server like [`peer`]'s whose fixture executables are in `root`'s `bin`, which may exist.
async fn peer_in(
    root: tempfile::TempDir,
    name: &str,
    hosts: &[&str],
    relay: &Relay,
) -> AgentFixture {
    let bin = root.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    install(&bin, "tmux", TMUX_FIXTURE);
    install(&bin, "ssh", RELAY_SSH_FIXTURE);
    install(&bin, "pwf", PWF_FIXTURE);
    std::fs::write(bin.join("relay.bash"), RELAY_SCRIPT).unwrap();
    std::fs::write(bin.join("relay-port"), relay.port.to_string()).unwrap();
    std::fs::write(bin.join("panes"), "%3\twork\t1\tclaude\tClaude\n").unwrap();
    let hosts: Vec<_> = hosts.iter().map(|host| format!("\"{host}\"")).collect();
    std::fs::write(
        root.path().join("config.toml"),
        format!(
            "[remote]\nname = \"{name}\"\nhosts = [{}]\n",
            hosts.join(", ")
        ),
    )
    .unwrap();
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    relay.route(name, server.port());
    let channel = support::connect(server.port()).await;
    AgentFixture {
        root,
        server,
        channel,
    }
}

/// Reconnects every server's observers, which may wait out a retry from before the servers they
/// observe started.
async fn sync_now(fixtures: &[&AgentFixture]) {
    for fixture in fixtures {
        fixture
            .agents()
            .sync_agent_hosts(pb::SyncAgentHostsRequest {})
            .await
            .unwrap();
    }
}

pub(super) fn now_micros() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(elapsed.as_micros()).unwrap()
}

/// Reports a turn that ended answered at `at` and the microseconds after it, which leaves the
/// thread awaiting review.
pub(super) async fn finish_turn(fixture: &AgentFixture, at: i64) {
    for (offset, event) in [
        (
            0,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        ),
        (1, AgentEvent::PromptSubmitted),
        (
            2,
            AgentEvent::TurnStopped {
                background_subagents: None,
            },
        ),
    ] {
        fixture.report(at + offset, event).await.unwrap();
    }
}

/// The threads a server lists, as its agents stream sends them.
pub(super) struct ThreadsWatch {
    stream: support::streaming::ClientStream,
    history: Option<AgentThreadHistory>,
}

pub(super) async fn watch_threads(fixture: &AgentFixture) -> ThreadsWatch {
    let stream = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: true,
            changes: true,
            threads: true,
            ..pb::WatchAgentsRequest::default()
        }),
    )
    .await;
    ThreadsWatch {
        stream,
        history: None,
    }
}

/// Follows the threads until they satisfy `accepts`.
pub(super) async fn threads_where(
    watch: &mut ThreadsWatch,
    accepts: impl Fn(&AgentThreadHistory) -> bool,
) -> AgentThreadHistory {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(history) = watch.history.as_ref().filter(|history| accepts(history)) {
                return history.clone();
            }
            let response: pb::WatchAgentsResponse = watch.stream.message().await.unwrap().unwrap();
            if let Some(threads) = response.threads {
                watch.history = Some(AgentThreadHistory::try_from(threads).unwrap());
            }
        }
    })
    .await
    .unwrap()
}

/// The fixture thread among `listings`.
fn listed(listings: &[AgentThreadListing]) -> Option<&AgentThreadListing> {
    listings
        .iter()
        .find(|listing| listing.thread.key == thread())
}

/// Whether `listing` awaits review of the turn [`finish_turn`] reported. The store may commit
/// the thread between that turn's reports, and a thread whose session only started awaits
/// review too, at a version the finished turn outdates.
fn awaits_review_of_the_finished_turn(listing: &AgentThreadListing) -> bool {
    listing.state == AgentThreadReviewState::AwaitingReview
        && listing.thread.activity == AgentActivity::Done(Some(AgentTurnEnding::Answered))
}

#[tokio::test]
async fn a_non_owners_close_reaches_the_owner_and_its_threads_show_it_closed() {
    let relay = Relay::start().await;
    let tower = peer("tower", &["gus"], &relay).await;
    let gus = peer("gus", &["tower"], &relay).await;
    sync_now(&[&tower, &gus]).await;
    finish_turn(&tower, now_micros()).await;

    let mut replicated = watch_threads(&gus).await;
    let awaiting = threads_where(&mut replicated, |history| {
        listed(&history.unclosed).is_some_and(|listing| {
            listing.thread.owner.as_ref() == "tower" && awaits_review_of_the_finished_turn(listing)
        })
    })
    .await;
    assert!(!listed(&awaiting.unclosed).unwrap().stale);
    gus.agents()
        .close_agent_thread(pb::CloseAgentThreadRequest {
            thread: Some((&thread()).into()),
        })
        .await
        .unwrap();
    threads_where(&mut replicated, |history| listed(&history.closed).is_some()).await;

    let mut owned = watch_threads(&tower).await;
    // A history read while the review merges may list the thread both closed and not; the read
    // after the merge lists it closed alone.
    let closed = threads_where(&mut owned, |history| {
        listed(&history.closed).is_some() && listed(&history.unclosed).is_none()
    })
    .await;
    assert!(matches!(
        listed(&closed.closed).unwrap().state,
        AgentThreadReviewState::Closed { .. }
    ));
    assert_eq!(closed.hosts[0].host.as_ref(), "tower");
    assert!(!closed.hosts[0].closed_unlisted);
    assert_eq!(closed.hosts[1].sync, Some(AgentHostSync::Synced));
    let page = tower
        .agents()
        .list_closed_agent_threads(pb::ListClosedAgentThreadsRequest::default())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.next_page_token, "");
}

#[tokio::test]
async fn a_replicated_thread_closes_and_reopens_while_its_hosts_ssh_stalls_or_fails() {
    let relay = Relay::start().await;
    let gus = peer("gus", &[], &relay).await;
    finish_turn(&gus, now_micros()).await;
    let tower = peer("tower", &["gus"], &relay).await;
    let mut threads = watch_threads(&tower).await;
    threads_where(&mut threads, |history| {
        listed(&history.unclosed).is_some_and(|listing| {
            listing.thread.owner.as_ref() == "gus" && awaits_review_of_the_finished_turn(listing)
        })
    })
    .await;

    let bin = tower.bin();
    std::fs::write(bin.join("agents-stalled"), "").unwrap();
    sync_now(&[&tower]).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !bin.join("agent-watch-stalled").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    for unreachable in [false, true] {
        if unreachable {
            std::fs::write(bin.join("agents-offline"), "Connection refused\n").unwrap();
            std::fs::remove_file(bin.join("agents-stalled")).unwrap();
        }
        threads_where(&mut threads, |history| {
            matches!(history.hosts[1].sync, Some(AgentHostSync::Unreachable(_))) == unreachable
        })
        .await;

        tokio::time::timeout(
            Duration::from_secs(5),
            tower
                .agents()
                .close_agent_thread(pb::CloseAgentThreadRequest {
                    thread: Some((&thread()).into()),
                }),
        )
        .await
        .unwrap()
        .unwrap();
        let closed = threads_where(&mut threads, |history| listed(&history.closed).is_some()).await;
        let listing = listed(&closed.closed).unwrap();
        assert_eq!(listing.thread.owner.as_ref(), "gus");
        assert_eq!(listing.stale, unreachable);
        assert!(matches!(
            listing.state,
            AgentThreadReviewState::Closed { .. }
        ));

        tokio::time::timeout(
            Duration::from_secs(5),
            tower
                .agents()
                .reopen_agent_thread(pb::ReopenAgentThreadRequest {
                    thread: Some((&thread()).into()),
                }),
        )
        .await
        .unwrap()
        .unwrap();
        let reopened = threads_where(&mut threads, |history| {
            listed(&history.unclosed)
                .is_some_and(|listing| listing.state == AgentThreadReviewState::AwaitingReview)
        })
        .await;
        let listing = listed(&reopened.unclosed).unwrap();
        assert_eq!(listing.thread.owner.as_ref(), "gus");
        assert_eq!(listing.stale, unreachable);
        assert!(listed(&reopened.closed).is_none());
    }
}

#[tokio::test]
async fn a_claim_moves_a_thread_to_the_claiming_host_and_its_old_owner_lets_it_go() {
    let relay = Relay::start().await;
    let tower = peer("tower", &["gus"], &relay).await;
    let gus = peer("gus", &["tower"], &relay).await;
    sync_now(&[&tower, &gus]).await;
    let started = now_micros();
    finish_turn(&tower, started).await;
    let mut local = watch(&tower, true).await;
    snapshot_where(&mut local, |snapshot| local_agent(snapshot).is_some()).await;
    let mut replicated = watch_threads(&gus).await;
    threads_where(&mut replicated, |history| {
        listed(&history.unclosed).is_some()
    })
    .await;

    // The conversation resumes on gus, which takes it over from the row it replicated.
    gus.report(started + 10, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    let mut owned = watch_threads(&tower).await;
    let moved = threads_where(&mut owned, |history| {
        listed(&history.unclosed).is_some_and(|listing| listing.thread.owner.as_ref() == "gus")
    })
    .await;
    let claimed = listed(&moved.unclosed).unwrap().thread.version.owner_epoch;
    // Each host mints epochs no lower than the second it takes a thread up in.
    let started_second = u64::try_from(started / 1_000_000).unwrap();
    assert!(claimed.get() >= started_second, "{claimed:?}");
    snapshot_where(&mut local, |snapshot| local_agent(snapshot).is_none()).await;

    // A later report on tower takes it back the same way.
    tower
        .report(started + 20, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    let back = snapshot_where(&mut local, |snapshot| local_agent(snapshot).is_some()).await;
    assert!(
        local_agent(&back).is_some_and(|agent: &AgentStatus| agent.thread == thread()),
        "{back:?}"
    );
    threads_where(&mut replicated, |history| {
        listed(&history.unclosed).is_some_and(|listing| {
            listing.thread.owner.as_ref() == "tower" && listing.thread.version.owner_epoch > claimed
        })
    })
    .await;
}

#[tokio::test]
async fn a_host_whose_mimux_could_not_sync_is_pulled_once_it_can_without_a_sync_request() {
    let relay = Relay::start().await;
    let gus = peer("gus", &[], &relay).await;
    finish_turn(&gus, now_micros()).await;
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("bin")).unwrap();
    std::fs::write(root.path().join("bin/predates-sync"), "").unwrap();
    let tower = peer_in(root, "tower", &["gus"], &relay).await;

    let mut threads = watch_threads(&tower).await;
    // The history a watcher receives before the server first reads it lists no host.
    let synced = threads_where(&mut threads, |history| {
        history
            .hosts
            .get(1)
            .is_some_and(|host| host.sync == Some(AgentHostSync::Synced))
            && listed(&history.unclosed).is_some()
    })
    .await;
    assert_eq!(
        listed(&synced.unclosed).unwrap().thread.owner.as_ref(),
        "gus"
    );
    let watches = std::fs::read_to_string(tower.root.path().join("bin/agent-watches")).unwrap();
    assert!(watches.lines().count() >= 2, "{watches}");
}

#[tokio::test]
async fn a_peer_announcing_another_name_is_refused() {
    let relay = Relay::start().await;
    let atlas = peer("atlas", &[], &relay).await;
    relay.route("gus", atlas.server.port());
    let tower = peer("tower", &["gus"], &relay).await;
    let mut threads = watch_threads(&tower).await;
    let refused = threads_where(&mut threads, |history| {
        history
            .hosts
            .iter()
            .any(|host| matches!(host.sync, Some(AgentHostSync::Unreachable(_))))
    })
    .await;
    let sync = &refused.hosts[1].sync;
    assert!(
        matches!(sync, Some(AgentHostSync::Unreachable(reason))
            if reason.contains("gus announces itself as atlas")),
        "{sync:?}"
    );
    let warning = logged_other_name(&tower).await.unwrap();
    assert_eq!(
        (warning["host"].as_str(), warning["announced"].as_str()),
        (Some("gus"), Some("atlas"))
    );
}

/// Waits for `fixture`'s log to warn of a host announcing another machine name, returning the
/// warning's fields.
async fn logged_other_name(fixture: &AgentFixture) -> Option<serde_json::Value> {
    let log = fixture
        .root
        .path()
        .join("xdg-state/mimux/logs/mimux-server.jsonl");
    for _ in 0..100 {
        let warning = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["level"] == "WARN")
            .map(|event| event["fields"].clone())
            .find(|fields| {
                fields["message"]
                    .as_str()
                    .is_some_and(|message| message.contains("announces another machine name"))
            });
        if warning.is_some() {
            return warning;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

/// A replication stream of `fixture`'s rows after `cursor`, as a host's observer opens it.
async fn sync_stream(
    fixture: &AgentFixture,
    cursor: Option<pb::AgentSyncCursor>,
    rows_only: bool,
) -> support::streaming::ClientStream {
    support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: true,
            changes: true,
            sync: Some(pb::AgentSyncRequest { cursor, rows_only }),
            ..pb::WatchAgentsRequest::default()
        }),
    )
    .await
}

async fn next_response(
    stream: &mut support::streaming::ClientStream,
    within: Duration,
) -> Option<pb::WatchAgentsResponse> {
    tokio::time::timeout(within, stream.message())
        .await
        .ok()
        .map(|response| response.unwrap().unwrap())
}

/// The announcement, then the rows through the revision it announced.
async fn pulled(
    stream: &mut support::streaming::ClientStream,
) -> (pb::AgentSyncAnnouncement, AgentSyncRows) {
    let announcement = next_response(stream, Duration::from_secs(10))
        .await
        .unwrap()
        .sync_announcement
        .unwrap();
    let mut rows = Vec::new();
    loop {
        let frame = next_response(stream, Duration::from_secs(10))
            .await
            .unwrap()
            .sync_rows
            .unwrap();
        let frame = AgentSyncRows::try_from(frame).unwrap();
        let through = frame.through();
        rows.extend(frame.into_rows());
        if through.get() >= announcement.sync_rev {
            return (announcement, AgentSyncRows::try_new(rows, through).unwrap());
        }
    }
}

/// A server that stored the fixture thread, once its threads list it named after its session,
/// the last change it stores.
async fn stored_thread_fixture(relay: &Relay) -> AgentFixture {
    let tower = peer("tower", &[], relay).await;
    finish_turn(&tower, now_micros()).await;
    let mut threads = watch_threads(&tower).await;
    threads_where(&mut threads, |history| {
        listed(&history.unclosed).is_some_and(|listing| {
            awaits_review_of_the_finished_turn(listing) && listing.thread.session.is_some()
        })
    })
    .await;
    tower
}

#[tokio::test]
async fn a_cursor_pull_repeats_the_same_rows_and_one_from_its_end_only_newer_rows() {
    let relay = Relay::start().await;
    let tower = stored_thread_fixture(&relay).await;
    let (announcement, rows) = pulled(&mut sync_stream(&tower, None, true).await).await;
    assert_eq!(announcement.host, "tower");
    assert!(matches!(
        rows.rows(),
        [row] if matches!(&row.content, AgentSyncRowContent::Thread(stored) if stored.key == thread())
    ));
    let (_, again) = pulled(&mut sync_stream(&tower, None, true).await).await;
    assert_eq!(again, rows);

    let cursor = pb::AgentSyncCursor {
        incarnation: announcement.incarnation,
        sync_rev: announcement.sync_rev,
    };
    let mut resumed = sync_stream(&tower, Some(cursor), true).await;
    assert!(
        next_response(&mut resumed, Duration::from_secs(10))
            .await
            .unwrap()
            .sync_announcement
            .is_some()
    );
    assert!(
        next_response(&mut resumed, Duration::from_millis(500))
            .await
            .is_none(),
        "nothing past the cursor"
    );
    tower
        .report(now_micros(), AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    let newer = next_response(&mut resumed, Duration::from_secs(10))
        .await
        .unwrap()
        .sync_rows
        .unwrap();
    assert_ne!(newer.rows.len(), 0);
    assert!(
        newer
            .rows
            .iter()
            .all(|row| row.sync_rev > announcement.sync_rev),
        "{newer:?}"
    );
}

#[tokio::test]
async fn a_cursor_of_another_incarnation_pulls_from_the_start() {
    let relay = Relay::start().await;
    let tower = stored_thread_fixture(&relay).await;
    let (announcement, rows) = pulled(&mut sync_stream(&tower, None, true).await).await;
    let elsewhere = pb::AgentSyncCursor {
        incarnation: announcement.incarnation.wrapping_add(1),
        sync_rev: announcement.sync_rev,
    };
    let (_, from_start) = pulled(&mut sync_stream(&tower, Some(elsewhere), true).await).await;
    assert_eq!(from_start, rows);
}

#[tokio::test]
async fn a_cursor_past_the_hosts_revision_pulls_from_the_start() {
    let relay = Relay::start().await;
    let tower = stored_thread_fixture(&relay).await;
    let (announcement, rows) = pulled(&mut sync_stream(&tower, None, true).await).await;
    let ahead = pb::AgentSyncCursor {
        incarnation: announcement.incarnation,
        sync_rev: announcement.sync_rev + 1,
    };
    let (_, from_start) = pulled(&mut sync_stream(&tower, Some(ahead), true).await).await;
    assert_eq!(from_start, rows);
}

#[tokio::test]
async fn a_rows_only_stream_sends_no_agents() {
    let relay = Relay::start().await;
    let tower = stored_thread_fixture(&relay).await;
    let mut rows_only = sync_stream(&tower, None, true).await;
    let mut with_agents = sync_stream(&tower, None, false).await;
    pulled(&mut rows_only).await;
    pulled(&mut with_agents).await;
    let agents = next_response(&mut with_agents, Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(agents.agents.len(), 1, "{agents:?}");

    tower
        .report(now_micros(), AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    let mut rows_frames = 0;
    while let Some(response) = next_response(&mut rows_only, Duration::from_secs(1)).await {
        assert!(
            response.agents.is_empty() && !response.changes && response.sync_rows.is_some(),
            "{response:?}"
        );
        rows_frames += 1;
    }
    assert!(rows_frames > 0);
}
