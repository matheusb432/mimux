//! Integration: terminal endpoints (and future ones) against stub binaries.
//! Tasks 9 and 10 extend this file and call into `common::*`.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message as WsMessage;

mod support;

/// Reusable helpers — consumed by every test in this file and extended in Tasks 9/10.
mod common {
    use super::*;

    /// Spawn sapp-serve on `port` with custom `--zellij` / `--loom` stubs.
    /// `cwd` must outlive the returned child.
    pub fn spawn_server(port: u16, cwd: &Path, zellij: &str, loom: &str) -> Child {
        Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--zellij",
                zellij,
                "--loom",
                loom,
            ])
            .current_dir(cwd)
            .spawn()
            .expect("spawn sapp-serve")
    }

    /// A stub zellij that prints nothing and exits 0 → `list_sessions` returns `[]`.
    pub fn stub_zellij_empty() -> &'static str {
        "/bin/true"
    }

    /// A stub loom that prints nothing and exits 0.
    pub fn stub_loom_empty() -> &'static str {
        "/bin/true"
    }

    /// A stub "zellij" that reports `itest` as a LIVE session on `list-sessions`
    /// (so the resolver's attach-vs-shell decision picks attach), and otherwise
    /// prints its arguments as a marker line then runs `cat`. The marker
    /// (`ZJ_ARGS:<args>`) lets tests discriminate which branch invoked it and
    /// with what arguments — e.g. `attach itest` (no `--create`) proves the
    /// resolved, createless ?term= attach path.
    pub fn stub_zellij_echo_args() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("zellij");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  list-sessions)\n    printf 'itest [Created 1s ago]\\n'\n    ;;\n  *)\n    printf 'ZJ_ARGS:%s\\n' \"$*\"\n    exec cat\n    ;;\nesac\n",
        )
        .expect("write stub zellij");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub zellij");
        dir.keep().join("zellij")
    }

    /// A stub "zellij" that proves itself invoked by touching a marker file
    /// inside the returned tempdir, then exits non-zero. Used to assert a
    /// code path never touches zellij at all (e.g. the echo terminal).
    pub fn stub_zellij_marks_calls() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let marker = dir.path().join("called");
        let script = dir.path().join("zellij");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .expect("write stub zellij");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub zellij");
        let path = script.clone();
        (dir, path)
    }
}

#[tokio::test]
async fn term_attach_bridges_bytes_through_stub_zellij() {
    // Stub "zellij" reports `itest` LIVE on list-sessions (so the resolver
    // attaches), then prints its args and execs `cat`; PTY echoes input back.
    let stub = common::stub_zellij_echo_args();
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

    // The mode frame must arrive first, and must say attach:true — itest
    // resolved as a live session, not a plain shell.
    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(WsMessage::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"mode","attach":true}"#);

    // Send a newline-terminated token; cat is line-buffered so \n flushes.
    // PTY echo may return it once or twice — we just assert "hello" arrives.
    ws.send(WsMessage::binary(b"hello\n".to_vec()))
        .await
        .expect("send hello");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(WsMessage::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }

    let output = String::from_utf8_lossy(&collected);

    // Load-bearing assertion: the resolved ?term=itest attach must build a
    // createless `attach itest` (no `--create` — the resolver already proved
    // liveness) and pass it to the stub. If the branch were deleted or fell
    // back to the picker, this marker would not appear.
    assert!(
        output.contains("attach itest") && !output.contains("attach itest --create"),
        "expected createless args marker 'attach itest' in output (proves resolved ?term= attach), got: {output:?}"
    );
    // Secondary check: PTY bridge echoes input back through the cat process.
    assert!(
        output.contains("hello"),
        "expected 'hello' echo in PTY bridge output, got: {output:?}"
    );

    let _ = ws.close(None).await;
}

#[tokio::test]
async fn echo_term_bridges_without_resolving_or_touching_zellij() {
    // The reserved echo terminal is special-cased before resolution. A
    // "zellij" that marks itself called proves this path never invokes it —
    // not for `live_sessions`, not for spawning.
    let (marker_dir, zellij) = common::stub_zellij_marks_calls();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            zellij.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        sapp_serve::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    // Mode frame first, and always attach:false for the echo terminal.
    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(WsMessage::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"mode","attach":false}"#);

    ws.send(WsMessage::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(WsMessage::Close(_))) | None) | Err(_) => break,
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
        "echo terminal must never invoke zellij (resolution or spawn)"
    );

    let _ = ws.close(None).await;
}

/// Regression coverage for kill+reap on teardown: closing the websocket must
/// signal the spawned `cat` child and reap it (no lingering zombie). This
/// does NOT cover the historical `join()` deadlock (a lingering input `Sender`
/// clone wedging `PtyProcess`'s write-thread `join()` in `session.shutdown()`)
/// — that join runs *after* the kill+reap this test observes, so it passes
/// on both buggy and fixed builds. See
/// `echo_term_teardown_survives_worker_saturation` below for a test that
/// actually gates that deadlock.
#[tokio::test]
async fn echo_term_teardown_kills_and_reaps_child() {
    let (marker_dir, zellij) = common::stub_zellij_marks_calls();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            zellij.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        sapp_serve::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(WsMessage::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"mode","attach":false}"#);

    // Confirm the bridge is actually up before tearing it down.
    ws.send(WsMessage::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => collected.extend_from_slice(&b),
            // Liveness Pings/Pongs are control traffic, not end-of-output; keep
            // collecting rather than mistaking one for the bridge going quiet.
            Ok(Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) => {}
            _ => break,
        }
    }
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat")
        .unwrap_or_else(|| panic!("expected a live 'cat' child of server pid {server_pid}"));

    // Close the client side; the bridge must terminate and reap the PTY child.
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
             bridge teardown likely deadlocked (Finding 1 regression)"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    drop(marker_dir);
}

/// Regression coverage for the ping-arm deadlock (Finding 1 of the Task 7
/// review): a non-draining client that floods input fills the WS send
/// buffer, then the bounded output channel, tripping the reader thread's
/// `OutputBackpressure` cancel. Pre-fix, the main select loop could wedge
/// forever on a blocking `out_tx.send(Ping)` if a 20s ping tick landed while
/// the channel was full, leaving `session.shutdown()` — and therefore the
/// `cat` child — never invoked. Hitting that exact tick is timing-dependent,
/// so instead of waiting for a ping we assert the deterministic invariant
/// that must hold regardless: teardown completes and the child is reaped
/// within bound.
#[tokio::test]
async fn echo_term_teardown_survives_nondraining_client() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_zellij_empty(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();

    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        sapp_serve::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect to echo term");

    let mode = match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
        Ok(Some(Ok(WsMessage::Text(t)))) => t,
        other => panic!("expected a mode text frame first, got {other:?}"),
    };
    assert_eq!(mode, r#"{"type":"mode","attach":false}"#);

    // Prove the bridge is live before we stop draining it.
    ws.send(WsMessage::binary(b"hi\n".to_vec()))
        .await
        .expect("send hi");
    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'i') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => collected.extend_from_slice(&b),
            _ => break,
        }
    }
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting backpressure teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat")
        .unwrap_or_else(|| panic!("expected a live 'cat' child of server pid {server_pid}"));

    // Stop reading entirely and flood input: cat echoes it all back, filling
    // the WS send buffer, then the 256-slot output channel — the reader
    // thread hits `Full` and cancels via `OutputBackpressure`. 512 x 64KB =
    // 32MB comfortably exceeds the (256 * 8KB channel) + socket-buffer floor
    // of a few MB. The flood itself is wrapped in a bound: if backpressure
    // ever wedges the write side (pre-fix, once the server stops reading),
    // give up writing rather than hang the test — the only assertion that
    // matters is the child vanishing below.
    let chunk = vec![b'x'; 64 * 1024];
    let flood = async {
        for _ in 0..512 {
            if ws.send(WsMessage::binary(chunk.clone())).await.is_err() {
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
             bridge teardown likely deadlocked on the ping-arm blocking send (Finding 1 regression)"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Regression coverage for the bridge teardown deadlock itself: a lingering
/// input `Sender` clone kept alive past `session.shutdown()` meant
/// `PtyProcess`'s write-thread `join()` blocked forever. That `join()` runs
/// synchronously inside the bridge's async task (not via `spawn_blocking`),
/// so a wedged join permanently occupies one tokio worker thread — the
/// hermetic server's runtime defaults to one worker per core. Closing enough
/// terminals to exceed the worker count reproduces the historical hang: on a
/// buggy build every prior close has wedged a worker, so once workers run
/// out the final terminal can never bridge and this test times out.
#[tokio::test]
async fn echo_term_teardown_survives_worker_saturation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            common::stub_zellij_empty(),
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

    // If every prior teardown wedged a worker, the runtime is now out of
    // workers and this final bridge can never complete — hence the generous
    // bound instead of the ~2s used for each saturation round above.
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
            common::stub_zellij_empty(),
            common::stub_loom_empty(),
        )
    });
    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        sapp_serve::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(_)))));

    let payload = vec![b'x'; 64 * 1024];
    ws.send(WsMessage::binary(payload.clone())).await.unwrap();
    let mut collected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while collected.len() < payload.len() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(bytes)))) => collected.extend_from_slice(&bytes),
            Ok(Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) | Err(_) => {}
            other => panic!("socket stopped before the payload was echoed: {other:?}"),
        }
    }
    assert!(collected.len() >= payload.len());

    ws.send(WsMessage::binary(b"done\n".to_vec()))
        .await
        .unwrap();
    let mut observed_done = false;
    let done_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < done_deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(bytes)))) if bytes.windows(5).any(|w| w == b"done\n") => {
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
            common::stub_zellij_empty(),
            common::stub_loom_empty(),
        )
    });
    let server_pid = server.pid();
    let url = format!(
        "ws://127.0.0.1:{}/ws?term={}",
        server.port(),
        sapp_serve::ECHO_TERM
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(_)))));
    let cat_pid = wait_for_child_pid(server_pid, "cat", Duration::from_secs(2))
        .await
        .expect("echo child");

    ws.send(WsMessage::binary(vec![b'x'; 1024 * 1024 + 1]))
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(WsMessage::Close(_)) | Err(_)) | None => break true,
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
            common::stub_zellij_empty(),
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

/// Open an echo-terminal WS, confirm the mode frame and a one-byte echo
/// roundtrip, then close cleanly. Returns `Err` instead of panicking so
/// `echo_term_teardown_survives_worker_saturation` can attribute a failure
/// to a specific round.
async fn echo_roundtrip(port: u16, bound: Duration) -> Result<(), String> {
    let url = format!("ws://127.0.0.1:{port}/ws?term={}", sapp_serve::ECHO_TERM);
    let (mut ws, _) = tokio::time::timeout(bound, tokio_tungstenite::connect_async(&url))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect failed: {e}"))?;

    match tokio::time::timeout(bound, ws.next()).await {
        Ok(Some(Ok(WsMessage::Text(t)))) if t == r#"{"type":"mode","attach":false}"# => {}
        other => return Err(format!("expected echo mode frame, got {other:?}")),
    }

    ws.send(WsMessage::binary(b"x\n".to_vec()))
        .await
        .map_err(|e| format!("send failed: {e}"))?;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + bound;
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'x') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(WsMessage::Binary(b)))) => collected.extend_from_slice(&b),
            Ok(Some(Ok(WsMessage::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }
    if !collected.contains(&b'x') {
        return Err(format!("no echo observed, got {collected:?}"));
    }

    let _ = ws.close(None).await;
    Ok(())
}

/// Scan `/proc/*/stat` for a process with `comm` whose ppid is `parent_pid`.
/// Entries that aren't numeric pids, or whose `/proc/<pid>/stat` can't be
/// parsed (e.g. the process exited mid-scan), are skipped rather than
/// aborting the whole scan.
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
    // ?cwd present but not an existing dir → server must send the reason text
    // and close; it must NOT silently fall back to the server cwd.
    let stub = common::stub_zellij_echo_args();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(
            port,
            tmp.path(),
            stub.to_str().unwrap(),
            common::stub_loom_empty(),
        )
    });

    let url = format!(
        "ws://127.0.0.1:{}/ws?term=ok&cwd=/no/such/dir/xyz",
        server.port()
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    let mut got_reason = false;
    let mut got_close = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(std::time::Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(t)))) => {
                if t.contains("repo path not found") && t.contains("/no/such/dir/xyz") {
                    got_reason = true;
                }
            }
            Ok(Some(Ok(WsMessage::Close(_))) | None) | Err(_) => {
                got_close = true;
                break;
            }
            _ => {}
        }
    }

    assert!(
        got_reason,
        "expected 'repo path not found: /no/such/dir/xyz' text frame before close"
    );
    assert!(
        got_close,
        "expected socket to close promptly after reason frame"
    );
}
