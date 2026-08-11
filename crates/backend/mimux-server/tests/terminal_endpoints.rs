#![cfg(test)]

//! Drives terminal WebSocket behavior through a real server with stubbed external tools.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

mod support;

mod common {
    use super::*;

    pub fn spawn_server(port: u16, cwd: &Path, tmux_source: &str, loom: &str) -> Child {
        use std::os::unix::fs::symlink;

        let executable_dir = cwd.join(format!("mimux-test-bin-{port}"));
        std::fs::create_dir(&executable_dir).expect("create fixture executable directory");
        symlink(tmux_source, executable_dir.join("tmux")).expect("link tmux fixture");
        let path = std::iter::once(executable_dir)
            .chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ))
            .collect::<Vec<_>>();

        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "tmux",
                "--loom",
                loom,
            ])
            .env(
                "PATH",
                std::env::join_paths(path).expect("join fixture PATH"),
            )
            .env("XDG_DATA_HOME", cwd.join("xdg-data"))
            .current_dir(cwd)
            .spawn()
            .expect("spawn mimux-server")
    }

    pub fn stub_tmux_empty() -> &'static str {
        "/bin/true"
    }

    pub fn stub_loom_empty() -> &'static str {
        "/bin/true"
    }

    /// Reports `itest` as live, then prints attach arguments and runs `cat`.
    /// The marker distinguishes createless named attaches from the fallback bridge.
    pub fn stub_tmux_echo_args() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  list-sessions)\n    printf 'itest\\n'\n    ;;\n  *)\n    printf 'TMUX_ARGS:%s\\n' \"$*\"\n    exec cat\n    ;;\nesac\n",
        )
        .expect("write stub tmux");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub tmux");
        dir.keep().join("tmux")
    }

    /// Reports `itest` as live, then exits cleanly after emitting one marker.
    pub fn stub_tmux_exits() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  list-sessions) printf 'itest\\n' ;;\n  *) printf 'TMUX_EXITED\\n' ;;\nesac\n",
        )
        .expect("write exiting tmux stub");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod exiting tmux stub");
        dir.keep().join("tmux")
    }

    /// Records every invocation in a marker file before failing.
    pub fn stub_tmux_marks_calls() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("called");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .expect("write stub tmux");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub tmux");
        let path = script.clone();
        (dir, path)
    }

    pub fn spawn_server_with_mux(
        port: u16,
        cwd: &Path,
        mux: &str,
        executable_dir: &Path,
        attach: Option<&str>,
    ) -> Child {
        let path = std::iter::once(executable_dir.to_path_buf())
            .chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ))
            .collect::<Vec<_>>();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-server"));
        command.args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            mux,
            "--loom",
            stub_loom_empty(),
        ]);
        if let Some(session) = attach {
            command.args(["--attach", session]);
        }
        command
            .env(
                "PATH",
                std::env::join_paths(path).expect("join fixture PATH"),
            )
            .env("XDG_DATA_HOME", cwd.join("xdg-data"))
            .current_dir(cwd)
            .spawn()
            .expect("spawn mimux-server")
    }

    pub fn strict_tmux() -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}') printf 'itest\\n' ;;\n  'attach-session -t itest') printf 'TMUX_EXISTING_READY\\n'; exec cat ;;\n  'new-session -A -s self') printf 'TMUX_FIXED_READY\\n'; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        )
        .expect("write strict tmux fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod strict tmux fixture");
        dir
    }
}

async fn collect_until_terminal_ready<S>(ws: &mut S, ready: &str) -> Vec<u8>
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    let mut collected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => {
                collected.extend_from_slice(&bytes);
                let output = String::from_utf8_lossy(&collected);
                if output.contains("hello") && output.contains(ready) {
                    break;
                }
            }
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }
    collected
}

#[tokio::test]
async fn tmux_named_session_bridges_the_real_server_boundary() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path(), None)
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=itest", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect to named tmux terminal");

    let mode = tokio::time::timeout(Duration::from_millis(500), ws.next())
        .await
        .expect("mode frame timeout")
        .expect("mode frame")
        .expect("valid mode frame");
    assert_eq!(
        mode,
        Message::Text(r#"{"type":"Mode","attach":true}"#.into())
    );

    ws.send(Message::binary(b"hello\n".to_vec()))
        .await
        .expect("send terminal input");
    let output = collect_until_terminal_ready(&mut ws, "TMUX_EXISTING_READY").await;

    assert!(
        String::from_utf8_lossy(&output).contains("hello"),
        "expected tmux PTY byte round trip, got: {output:?}"
    );
    assert!(
        String::from_utf8_lossy(&output).contains("TMUX_EXISTING_READY"),
        "expected the strict tmux attach branch, got: {output:?}"
    );
}

#[tokio::test]
async fn clean_terminal_exit_is_announced_before_socket_close() {
    let stub = common::stub_tmux_exits();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            cwd.path(),
            stub.to_str().expect("stub path"),
            common::stub_loom_empty(),
        )
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=itest", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect to exiting terminal");

    assert_eq!(
        ws.next().await.expect("mode frame").expect("valid mode"),
        Message::Text(r#"{"type":"Mode","attach":true}"#.into())
    );

    let mut ended = false;
    let mut closed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Text(text)))) if text == r#"{"type":"Ended"}"# => {
                ended = true;
            }
            Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) => {
                closed = true;
                break;
            }
            _ => {}
        }
    }

    assert!(ended, "clean terminal exit was not announced");
    assert!(closed, "socket did not close after terminal exit");
}

#[tokio::test]
async fn tmux_fixed_fallback_attaches_or_creates_through_the_picker() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path(), Some("self"))
    });

    let url = format!("ws://127.0.0.1:{}/ws", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect to fixed tmux fallback");

    ws.send(Message::binary(b"hello\n".to_vec()))
        .await
        .expect("send terminal input");
    let output = collect_until_terminal_ready(&mut ws, "TMUX_FIXED_READY").await;

    assert!(
        String::from_utf8_lossy(&output).contains("hello"),
        "expected fixed tmux PTY byte round trip, got: {output:?}"
    );
    assert!(
        String::from_utf8_lossy(&output).contains("TMUX_FIXED_READY"),
        "expected the strict tmux attach-or-create branch, got: {output:?}"
    );
}

#[tokio::test]
async fn term_attach_bridges_bytes_through_stub_tmux() {
    let stub = common::stub_tmux_echo_args();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            stub.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=itest", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to /ws?term=itest");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"Mode","attach":true}"#);

    // Newline flushes `cat`; PTY echo can duplicate the token.
    ws.send(Message::binary(b"hello\n".to_vec()))
        .await
        .expect("send hello");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }

    let output = String::from_utf8_lossy(&collected);

    // A named live session must use a plain attach command instead of the fallback bridge's
    // attach-or-create command.
    assert!(
        output.contains("attach-session -t itest") && !output.contains("new-session -A -s itest"),
        "expected createless tmux args marker in output (proves resolved ?term= attach), got: {output:?}"
    );
    assert!(
        output.contains("hello"),
        "expected 'hello' echo in PTY bridge output, got: {output:?}"
    );

    let _ = ws.close(None).await;
}

#[tokio::test]
async fn echo_term_bridges_without_resolving_or_touching_tmux() {
    // The marker catches both session-resolution and process-spawn calls.
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            tmux.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        mimux_server::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"Mode","attach":false}"#);

    ws.send(Message::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }
    let output = String::from_utf8_lossy(&collected);
    assert!(
        output.contains("hi"),
        "expected 'hi' echo through the hermetic cat PTY, got: {output:?}"
    );

    assert!(
        !marker_dir.path().join("called").exists(),
        "echo terminal must never invoke tmux (resolution or spawn)"
    );

    let _ = ws.close(None).await;
}

/// Verifies that client close kills and reaps the PTY child.
/// Worker saturation is covered separately because child exit precedes the blocking reader join.
#[tokio::test]
async fn echo_term_teardown_kills_and_reaps_child() {
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            tmux.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        mimux_server::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"Mode","attach":false}"#);

    // Confirm the child is serving before measuring teardown.
    ws.send(Message::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => collected.extend_from_slice(&b),
            // Control frames do not end output collection.
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            _ => break,
        }
    }
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat")
        .unwrap_or_else(|| panic!("expected a live 'cat' child of server pid {server_pid}"));

    let _ = ws.close(None).await;
    drop(ws);

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if !proc_exists(cat_pid) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cat child pid {cat_pid} still present under /proc after 5s; \
             bridge teardown may be deadlocked"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    drop(marker_dir);
}

/// Verifies bounded teardown when a client stops reading.
/// Flooded echo output saturates the send path; the bridge must cancel and reap the child.
#[tokio::test]
async fn echo_term_teardown_survives_nondraining_client() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_tmux_empty(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        mimux_server::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"Mode","attach":false}"#);

    // Establish a working bridge before applying backpressure.
    ws.send(Message::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");
    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'i') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => collected.extend_from_slice(&b),
            _ => break,
        }
    }
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting backpressure teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat")
        .unwrap_or_else(|| panic!("expected a live 'cat' child of server pid {server_pid}"));

    // 32 MiB exceeds the 2 MiB PTY channel plus typical socket buffering.
    // Bound the flood because sender blockage is setup; child reaping is the assertion.
    let chunk = vec![b'x'; 64 * 1024];
    let flood = async {
        for _ in 0..512 {
            if ws.send(Message::binary(chunk.clone())).await.is_err() {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(10), flood).await;

    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        if !proc_exists(cat_pid) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cat child pid {cat_pid} still present under /proc after 15s; \
             bridge teardown may be deadlocked on the saturated send path"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Detects reader-join deadlocks by closing more terminals than Tokio has workers.
/// A blocked join consumes one worker per round; the final round fails after worker exhaustion.
#[tokio::test]
async fn echo_term_teardown_survives_worker_saturation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_tmux_empty(),
            common::stub_loom_empty(),
        )
    });
    let port = server.port();

    let rounds = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) + 4;

    for i in 0..rounds {
        echo_roundtrip(port, Duration::from_secs(2))
            .await
            .unwrap_or_else(|e| panic!("round {i}/{rounds} failed: {e}"));
    }

    // A wider final bound distinguishes worker exhaustion from normal round latency.
    echo_roundtrip(port, Duration::from_secs(10))
        .await
        .expect("final echo terminal roundtrip must succeed after saturation rounds");
}

#[tokio::test]
async fn echo_accepts_input_larger_than_read_buffer() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_tmux_empty(),
            common::stub_loom_empty(),
        )
    });
    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        mimux_server::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert!(matches!(ws.next().await, Some(Ok(Message::Text(_)))));

    let payload = vec![b'x'; 64 * 1024];
    ws.send(Message::binary(payload.clone())).await.unwrap();
    let mut collected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while collected.len() < payload.len() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => collected.extend_from_slice(&bytes),
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) | Err(_) => {}
            other => panic!("socket stopped before the payload was echoed: {other:?}"),
        }
    }
    assert!(collected.len() >= payload.len());

    ws.send(Message::binary(b"done\n".to_vec())).await.unwrap();
    let mut observed_done = false;
    let done_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < done_deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) if bytes.windows(5).any(|w| w == b"done\n") => {
                observed_done = true;
                break;
            }
            Ok(Some(Ok(_))) | Err(_) => {}
            other => panic!("socket stopped before done was echoed: {other:?}"),
        }
    }
    assert!(
        observed_done,
        "socket did not remain usable after the large input"
    );
}

#[tokio::test]
async fn oversized_message_closes_socket_and_reaps_echo_child() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_tmux_empty(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();
    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        mimux_server::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert!(matches!(ws.next().await, Some(Ok(Message::Text(_)))));
    let cat_pid = wait_for_child_pid(server_pid, "cat", Duration::from_secs(2))
        .await
        .expect("echo child");

    ws.send(Message::binary(vec![b'x'; 1024 * 1024 + 1]))
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(_)) | Err(_)) | None => break true,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(closed, "oversized message did not close the socket");
    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .expect("fresh echo roundtrip after oversized message");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_echo_rounds_return_children_to_baseline() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_tmux_empty(),
            common::stub_loom_empty(),
        )
    });
    let baseline = direct_child_pids(server.pid());
    for round in 0..10 {
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..16 {
            let port = server.port();
            tasks.spawn(async move { echo_roundtrip(port, Duration::from_secs(10)).await });
        }
        while let Some(result) = tasks.join_next().await {
            result
                .unwrap_or_else(|error| panic!("round {round} task failed: {error}"))
                .unwrap_or_else(|error| panic!("round {round} echo failed: {error}"));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while direct_child_pids(server.pid()) != baseline {
            assert!(
                tokio::time::Instant::now() < deadline,
                "round {round} leaked children"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .expect("final echo roundtrip");
}

/// Runs a bounded echo-terminal round trip and returns diagnostics to the saturation test.
async fn echo_roundtrip(port: u16, bound: Duration) -> Result<(), String> {
    let url = format!("ws://127.0.0.1:{port}/ws?term={}", mimux_server::ECHO_TERM);
    let (mut ws, _) = tokio::time::timeout(bound, tokio_tungstenite::connect_async(&url))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect failed: {e}"))?;

    match tokio::time::timeout(bound, ws.next()).await {
        Ok(Some(Ok(Message::Text(t)))) if t == r#"{"type":"Mode","attach":false}"# => {}
        other => return Err(format!("expected echo mode frame, got {other:?}")),
    }

    ws.send(Message::binary(b"x\n".to_vec()))
        .await
        .map_err(|e| format!("send failed: {e}"))?;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + bound;
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'x') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }
    if !collected.contains(&b'x') {
        return Err(format!("no echo observed, got {collected:?}"));
    }

    let _ = ws.close(None).await;
    Ok(())
}

/// Finds the first direct child with `comm`, tolerating processes that exit during the `/proc`
/// scan.
fn find_child_pid(parent_pid: u32, comm: &str) -> Option<u32> {
    find_child_pids(parent_pid, comm).into_iter().next()
}

fn find_child_pids(parent_pid: u32, comm: &str) -> Vec<u32> {
    direct_child_pids(parent_pid)
        .into_iter()
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| {
                    let open = stat.find('(')?;
                    let close = stat.rfind(')')?;
                    Some(stat[open + 1..close] == *comm)
                })
                .unwrap_or(false)
        })
        .collect()
}

fn direct_child_pids(parent_pid: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut children = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(close) = stat.rfind(')') else {
            continue;
        };
        // Fields after "(comm) " are space-separated: state, ppid, ...
        let mut fields = stat[close + 2..].split_whitespace();
        let Some(_state) = fields.next() else {
            continue;
        };
        let Some(proc_ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if proc_ppid == parent_pid {
            children.push(pid);
        }
    }
    children.sort_unstable();
    children
}

async fn wait_for_child_pid(parent_pid: u32, comm: &str, bound: Duration) -> Option<u32> {
    let deadline = tokio::time::Instant::now() + bound;
    loop {
        if let Some(pid) = find_child_pid(parent_pid, comm) {
            return Some(pid);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_for_process_exit(pid: u32, bound: Duration) {
    let deadline = tokio::time::Instant::now() + bound;
    while proc_exists(pid) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "child pid {pid} was not reaped"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn proc_exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[tokio::test]
async fn term_invalid_cwd_closes_with_reason() {
    // Falling back would run the terminal in an unintended directory.
    let stub = common::stub_tmux_echo_args();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            stub.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });

    for term in [mimux_server::ECHO_TERM, "ok"] {
        let url = format!(
            "ws://127.0.0.1:{}/ws?term={term}&cwd=/no/such/dir/xyz",
            server.port()
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(&url)
            .await
            .expect("ws connect");

        let mut reason = None;
        let mut got_close = false;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout(std::time::Duration::from_millis(500), ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => {
                    reason = Some(t.to_string());
                }
                Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => {
                    got_close = true;
                    break;
                }
                _ => {}
            }
        }

        assert_eq!(
            reason.as_deref(),
            Some(r#"{"type":"Rejected","reason":"repo path not found: /no/such/dir/xyz"}"#),
            "unexpected invalid-cwd reason for {term}"
        );
        assert!(
            got_close,
            "expected socket to close promptly after reason frame for {term}"
        );
    }
}

#[tokio::test]
async fn project_discovery_failure_falls_back_to_a_plain_shell() {
    use std::os::unix::fs::PermissionsExt;

    let loom_dir = tempfile::tempdir().expect("tempdir");
    let loom = loom_dir.path().join("loom");
    std::fs::write(&loom, "#!/bin/sh\nexit 7\n").expect("write loom fixture");
    std::fs::set_permissions(&loom, std::fs::Permissions::from_mode(0o755))
        .expect("chmod loom fixture");
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            cwd.path(),
            common::stub_tmux_empty(),
            loom.to_str().expect("loom path"),
        )
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=unavailable", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("connect to terminal");
    let mode = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("mode frame timeout")
        .expect("mode frame")
        .expect("valid mode frame");

    assert_eq!(
        mode,
        Message::Text(r#"{"type":"Mode","attach":false}"#.into())
    );
}
