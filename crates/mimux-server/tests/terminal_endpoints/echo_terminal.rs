//! Bridges the hermetic echo terminal and verifies its child is reaped on teardown, backpressure,
//! and oversized input.

use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
#[cfg(target_os = "linux")]
use mimux_wire::terminal::TerminalTarget;
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalData, TerminalReconnectPolicy, TerminalServerFrame,
    decode_terminal_server_frame, encode_terminal_client_frame,
};

use super::{
    SocketEvent, TestWebTransport, TimeoutAction, collect_terminal_output, common,
    connect_named_terminal, next_socket_event, open_named_terminal, send_terminal_input, support,
};
#[cfg(target_os = "linux")]
use super::{next_server_frame, session_name, terminal_open_request};

#[cfg(target_os = "linux")]
async fn flood_input(ws: &mut TestWebTransport, encoded: &[u8]) {
    for _ in 0..512 {
        if ws.send(Bytes::from(encoded.to_vec())).await.is_err() {
            return;
        }
    }
}

#[cfg(target_os = "linux")]
async fn wait_for_socket_close(ws: &mut TestWebTransport) -> bool {
    loop {
        match ws.next().await {
            Some(Err(_)) | None => return true,
            Some(Ok(_)) => {}
        }
    }
}

async fn receive_handshake(ws: &mut TestWebTransport) -> Result<TerminalServerFrame, String> {
    match ws.next().await {
        Some(Ok(encoded)) => decode_terminal_server_frame(encoded)
            .map_err(|error| format!("handshake decode failed: {error}")),
        Some(Err(error)) => Err(format!("handshake receive failed: {error}")),
        None => Err("socket closed before handshake".to_string()),
    }
}

async fn append_next_echo_output(
    ws: &mut TestWebTransport,
    output: &mut Vec<u8>,
) -> Result<bool, String> {
    match next_socket_event(ws, Duration::from_millis(300)).await {
        SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
            output.extend_from_slice(data.as_bytes());
            Ok(true)
        }
        SocketEvent::InvalidFrame(error) => Err(format!("output decode failed: {error}")),
        SocketEvent::Frame(_) => Ok(true),
        SocketEvent::Closed | SocketEvent::TimedOut => Ok(false),
    }
}

async fn collect_echo_output(
    ws: &mut TestWebTransport,
    bound: Duration,
) -> Result<Vec<u8>, String> {
    let deadline = tokio::time::Instant::now() + bound;
    let mut output = Vec::new();
    while tokio::time::Instant::now() < deadline
        && !output.contains(&b'x')
        && append_next_echo_output(ws, &mut output).await?
    {}
    Ok(output)
}

#[tokio::test]
async fn echo_term_bridges_without_resolving_or_touching_tmux() {
    // The marker catches both session-resolution and process-spawn calls.
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |_| false,
    )
    .await;
    let output = String::from_utf8_lossy(&collected);
    assert!(
        output.contains("hi"),
        "expected 'hi' echo through the hermetic cat PTY, got: {output:?}"
    );

    assert!(
        !marker_dir.path().join("called").exists(),
        "echo terminal must never invoke tmux (resolution or spawn)"
    );

    let _ = ws.close().await;
}

/// Verifies that client close kills and reaps the PTY child.
/// Worker saturation is covered separately because child exit precedes the blocking reader join.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn echo_term_teardown_kills_and_reaps_child() {
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let server_pid = server.pid();

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    // Confirm the child is serving before measuring teardown.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |output| String::from_utf8_lossy(output).contains("hi"),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat").unwrap();

    let _ = ws.close().await;
    drop(ws);

    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;

    drop(marker_dir);
}

/// Verifies that a client which stops reading stalls the terminal without ending it, and that
/// closing the stalled stream still reaps the child.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn echo_term_teardown_survives_nondraining_client() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();
    // The connection outlives the stream, as a browser tab's shared session does.
    let connection = support::stream_connection(server.port()).await;
    let mut ws = TestWebTransport::new(
        connection
            .open(terminal_open_request(TerminalTarget::Named(
                mimux_models::HostSession::local(session_name(mimux_server::ECHO_TERM)),
            )))
            .await
            .unwrap(),
    );
    assert!(matches!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello { .. }
    ));

    // Establish a working bridge before applying backpressure.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;
    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |output| output.contains(&b'i'),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting backpressure teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat").unwrap();

    // 32 MiB exceeds the 2 MiB PTY channel plus typical socket buffering.
    // Bound the flood because sender blockage is setup.
    let chunk = TerminalData::try_new(vec![b'x'; 64 * 1024]).unwrap();
    let encoded = encode_terminal_client_frame(&TerminalClientFrame::Input(chunk));
    let _ = tokio::time::timeout(Duration::from_secs(10), flood_input(&mut ws, &encoded)).await;
    assert!(proc_exists(cat_pid), "backpressure ended the terminal");

    drop(ws);
    wait_for_process_exit(cat_pid, Duration::from_secs(15)).await;
}

/// Detects reader-join deadlocks by closing more terminals than Tokio has workers.
/// A blocked join consumes one worker per round; the final round fails after worker exhaustion.
#[tokio::test]
async fn echo_term_teardown_survives_worker_saturation() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let port = server.port();

    let rounds = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) + 4;

    for _ in 0..rounds {
        echo_roundtrip(port, Duration::from_secs(2)).await.unwrap();
    }

    // A wider final bound distinguishes worker exhaustion from normal round latency.
    echo_roundtrip(port, Duration::from_secs(10)).await.unwrap();
}

#[tokio::test]
async fn echo_accepts_input_larger_than_read_buffer() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let payload = vec![b'x'; 64 * 1024];
    send_terminal_input(&mut ws, payload.clone()).await;
    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(10),
        Duration::from_millis(500),
        TimeoutAction::Continue,
        |output| output.len() >= payload.len(),
    )
    .await;
    assert!(collected.len() >= payload.len());

    send_terminal_input(&mut ws, b"done\n".to_vec()).await;
    let done_output = collect_terminal_output(
        &mut ws,
        Duration::from_secs(10),
        Duration::from_millis(500),
        TimeoutAction::Continue,
        |output| output.windows(5).any(|window| window == b"done\n"),
    )
    .await;
    assert!(
        done_output.windows(5).any(|window| window == b"done\n"),
        "socket did not remain usable after the large input"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn oversized_message_closes_socket_and_reaps_echo_child() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let cat_pid = wait_for_child_pid(server_pid, "cat", Duration::from_secs(2))
        .await
        .unwrap();

    ws.send(Bytes::from(vec![b'x'; 128 * 1024])).await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), wait_for_socket_close(&mut ws))
        .await
        .unwrap_or(false);
    assert!(closed, "oversized message did not close the socket");
    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .unwrap();
}

/// Runs a bounded echo-terminal round trip and returns diagnostics to the saturation test.
async fn echo_roundtrip(port: u16, bound: Duration) -> Result<(), String> {
    let mut ws = tokio::time::timeout(bound, open_named_terminal(port, mimux_server::ECHO_TERM))
        .await
        .map_err(|_| "connect timed out".to_owned())?;

    let handshake = tokio::time::timeout(bound, receive_handshake(&mut ws))
        .await
        .map_err(|_| "handshake timed out".to_string())??;
    if handshake
        != (TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            multiplexer: None,
        })
    {
        return Err(format!("unexpected handshake response: {handshake:?}"));
    }

    let input = TerminalClientFrame::Input(
        TerminalData::try_new(b"x\n".to_vec())
            .map_err(|error| format!("invalid echo input: {error}"))?,
    );
    ws.send(Bytes::from(encode_terminal_client_frame(&input)))
        .await
        .map_err(|e| format!("input send failed: {e}"))?;

    let collected = collect_echo_output(&mut ws, bound).await?;
    if !collected.contains(&b'x') {
        return Err(format!("no echo observed, got {collected:?}"));
    }

    let _ = ws.close().await;
    Ok(())
}

/// Finds the first direct child with `comm`, tolerating processes that exit during the `/proc`
/// scan.
#[cfg(target_os = "linux")]
fn find_child_pid(parent_pid: u32, comm: &str) -> Option<u32> {
    find_child_pids(parent_pid, comm).into_iter().next()
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
fn proc_exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}
