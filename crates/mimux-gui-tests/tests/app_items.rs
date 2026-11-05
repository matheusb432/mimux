#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's Agents panel against a real server that follows a stub app's
//! items feed on its socket: the app's waiting item joins the needs-you zone under the app's name,
//! the header counts it, clicking it asks the app to reveal it, and the row says why when the app
//! has nothing to show.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_gui::window_shell::{
    WindowShell,
    agents::{self, AgentsPanelView, app_items::AppItemRowView},
};
use mimux_models::apps::AppLink;
use mimux_wire::usage_display::UsageDisplayChoices;
use support::desktop::Fixture;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{UnixListener, UnixStream},
    sync::watch,
};

mod support;

/// Bounds the wait for the app to hear a reveal.
const REVEAL_WAIT_MAX: Duration = Duration::from_secs(10);

const ITEMS_EVENT: &str = concat!(
    "event: items\n",
    r#"data: {"count_label":{"one":"round","other":"rounds"},"items":["#,
    r#"{"id":"dusk/1","title":"Dusk, round 1","detail":"dusk/1 · 1 of 3 picked","state":"needs_you","since":"2026-11-03T20:00:00Z","link":"rounds/dusk/1/"},"#,
    r#"{"id":"dawn/4","title":"Dawn, round 4","state":"done","link":"rounds/dawn/4/"}]}"#,
    "\n\n",
);

/// An app on a temporary socket whose feed lists one waiting round and one settled one, which
/// has no icon, and which records the bodies of the reveals it is asked for, answering that it has
/// nothing at a link under `gone/`.
struct StubApp {
    socket: PathBuf,
    reveals: watch::Receiver<Vec<String>>,
    _directory: tempfile::TempDir,
}

impl StubApp {
    fn serve() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("rounds.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (heard, reveals) = watch::channel(Vec::new());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(answer(stream, heard.clone()));
            }
        });
        Self {
            socket,
            reveals,
            _directory: directory,
        }
    }

    fn config(&self) -> String {
        format!(
            "[[apps]]\nid = \"rounds\"\nname = \"Rounds\"\nsocket = \"{}\"\n",
            self.socket.display()
        )
    }

    /// The reveals' bodies, once the app heard `count` of them.
    async fn reveals(&mut self, count: usize) -> Vec<String> {
        let heard = tokio::time::timeout(
            REVEAL_WAIT_MAX,
            self.reveals.wait_for(|heard| heard.len() >= count),
        );
        heard.await.unwrap().unwrap().clone()
    }
}

/// Answers one request: the feed stays open after its snapshot, the icon is missing, and a reveal
/// is recorded.
async fn answer(mut stream: UnixStream, reveals: watch::Sender<Vec<String>>) {
    let (head, body) = read_request(&mut stream).await;
    let target = head
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    let response = match target.as_str() {
        "GET /mimux/v1/items" => {
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\n\r\n";
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(ITEMS_EVENT.as_bytes()).await.unwrap();
            // Holds the feed open until the server leaves.
            let _ = stream.read(&mut [0; 1]).await;
            return;
        }
        "POST /mimux/v1/reveal" => {
            let gone = body.contains("\"gone/");
            reveals.send_modify(|heard| heard.push(body));
            if gone {
                "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n"
            } else {
                "HTTP/1.1 204 No Content\r\n\r\n"
            }
        }
        _ => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n",
    };
    let _ = stream.write_all(response.as_bytes()).await;
}

/// The request's head and its body, as long as its `content-length` says.
async fn read_request(stream: &mut UnixStream) -> (String, String) {
    let mut received = Vec::new();
    let mut buffer = [0; 4096];
    let end = loop {
        let read = stream.read(&mut buffer).await.unwrap();
        assert!(read > 0, "the request ended before its head did");
        received.extend_from_slice(&buffer[..read]);
        if let Some(end) = received.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8(received[..end].to_vec()).unwrap();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while received.len() < end + length {
        let read = stream.read(&mut buffer).await.unwrap();
        assert!(read > 0, "the request ended before its body did");
        received.extend_from_slice(&buffer[..read]);
    }
    let body = String::from_utf8(received[end..end + length].to_vec()).unwrap();
    (head, body)
}

fn panel(shell: &WindowShell) -> AgentsPanelView {
    shell.agents_panel(
        agents::current_agent_time(),
        &UsageDisplayChoices::default(),
    )
}

fn waiting_items(shell: &WindowShell) -> Vec<AppItemRowView> {
    panel(shell).items().cloned().collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_items_join_the_needs_you_zone_and_ask_their_app_to_reveal_them() {
    let mut app = StubApp::serve();
    let mut fixture = Fixture::start_with(|_: &Path| {}, &app.config()).await;

    fixture
        .window
        .until(
            "showed the app's waiting round under the app's name",
            |shell| {
                waiting_items(shell)
                    .first()
                    .is_some_and(|item| item.app_name == "Rounds")
            },
        )
        .await;
    let items = waiting_items(&fixture.window.shell);
    assert_eq!(items.len(), 1, "settled items stay out of the shelf");
    let item = &items[0];
    assert_eq!(
        (item.title.as_str(), item.detail.as_str()),
        ("Dusk, round 1", "dusk/1 · 1 of 3 picked")
    );
    assert_eq!(fixture.window.shell.agents_needing_owner(), 1);

    fixture
        .window
        .shell
        .reveal_app_item(&item.key, item.link.clone());
    let reveals = fixture.window.during(app.reveals(1)).await;
    let body: serde_json::Value = serde_json::from_str(&reveals[0]).unwrap();
    assert_eq!(body, serde_json::json!({"link": "rounds/dusk/1/"}));

    let gone = AppLink::try_new("gone/dusk/1/".to_owned()).unwrap();
    fixture.window.shell.reveal_app_item(&item.key, gone);
    fixture
        .window
        .until("said on the row that the app has nothing there", |shell| {
            waiting_items(shell)[0].notice.as_deref() == Some("Rounds no longer has this to show")
        })
        .await;
}
