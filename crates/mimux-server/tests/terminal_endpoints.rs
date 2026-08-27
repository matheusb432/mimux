#![cfg(test)]

//! Drives terminal WebSocket behavior through a real server with stubbed external tools.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use mimux_models::SessionName;
use mimux_wire::{
    terminal::{
        TerminalClientFrame, TerminalData, TerminalDimensions, TerminalRejection,
        TerminalServerFrame, TerminalTarget, decode_terminal_server_frame,
        encode_terminal_client_frame,
    },
    v1::{
        CheckTerminalSessionRequest, ErrorDetail, ErrorReason, GetUploadFileConstraintsRequest,
        file_service_client::FileServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
};
use prost::Message as _;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, protocol::frame::coding::CloseCode},
};
use tonic::transport::Endpoint;

mod support;

mod common {
    use super::*;

    pub fn spawn_server(port: u16, cwd: &Path, tmux_source: &str) -> Child {
        use std::os::unix::fs::symlink;

        super::support::migrate_data_home(&cwd.join("xdg-data"));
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
            ])
            .env("LOOM_DATA_DIR", cwd.join("loom-data"))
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

    /// Reports `itest` as present, then prints attach arguments and runs `cat`.
    /// The marker distinguishes createless named attaches from the picker bridge.
    pub fn stub_tmux_echo_args() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  list-sessions) printf 'itest:0\\n' ;;\n  has-session) exit 0 ;;\n  attach-session) printf 'TMUX_ARGS:%s\\n' \"$*\"; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        )
        .expect("write stub tmux");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod stub tmux");
        dir.keep().join("tmux")
    }

    /// Reports `itest` as present, then exits cleanly after emitting one marker.
    pub fn stub_tmux_exits() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in\n  list-sessions) printf 'itest:0\\n' ;;\n  has-session) exit 0 ;;\n  attach-session) printf 'TMUX_EXITED\\n' ;;\n  *) exit 64 ;;\nesac\n",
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

    pub fn spawn_server_with_mux(port: u16, cwd: &Path, mux: &str, executable_dir: &Path) -> Child {
        super::support::migrate_data_home(&cwd.join("xdg-data"));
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
        ]);
        command
            .env(
                "PATH",
                std::env::join_paths(path).expect("join fixture PATH"),
            )
            .env("LOOM_DATA_DIR", cwd.join("loom-data"))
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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  'has-session -t =missing') exit 1 ;;\n  'attach-session -t =itest') printf 'TMUX_EXISTING_READY\\n'; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        )
        .expect("write strict tmux fixture");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod strict tmux fixture");
        dir
    }
}

type TestWebSocket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

fn terminal_dimensions() -> TerminalDimensions {
    TerminalDimensions::try_new(120, 40).expect("valid terminal dimensions")
}

fn session_name(value: &str) -> SessionName {
    SessionName::try_new(value).expect("valid terminal session name")
}

async fn connect_terminal(port: u16) -> TestWebSocket {
    tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws"))
        .await
        .expect("connect to terminal WebSocket")
        .0
}

async fn send_client_frame(ws: &mut TestWebSocket, frame: &TerminalClientFrame) {
    ws.send(Message::binary(encode_terminal_client_frame(frame)))
        .await
        .expect("send terminal client frame");
}

async fn send_named_hello(ws: &mut TestWebSocket, name: &str) {
    send_client_frame(
        ws,
        &TerminalClientFrame::Hello {
            target: TerminalTarget::Named(session_name(name)),
            dimensions: terminal_dimensions(),
        },
    )
    .await;
}

async fn next_server_frame(ws: &mut TestWebSocket) -> TerminalServerFrame {
    loop {
        match ws
            .next()
            .await
            .expect("terminal frame")
            .expect("valid frame")
        {
            Message::Binary(encoded) => {
                return decode_terminal_server_frame(encoded).expect("valid server frame");
            }
            Message::Ping(_) | Message::Pong(_) => {}
            message => panic!("expected a binary terminal frame, got {message:?}"),
        }
    }
}

async fn next_close_code(ws: &mut TestWebSocket) -> CloseCode {
    loop {
        match ws.next().await.expect("close frame").expect("valid frame") {
            Message::Close(Some(close)) => return close.code,
            Message::Ping(_) | Message::Pong(_) => {}
            message => panic!("expected a WebSocket close frame, got {message:?}"),
        }
    }
}

async fn connect_named_terminal(port: u16, name: &str) -> TestWebSocket {
    let mut ws = connect_terminal(port).await;
    send_named_hello(&mut ws, name).await;
    assert_eq!(next_server_frame(&mut ws).await, TerminalServerFrame::Hello);
    ws
}

#[tokio::test]
async fn picker_target_completes_the_in_band_handshake() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    send_client_frame(
        &mut ws,
        &TerminalClientFrame::Hello {
            target: TerminalTarget::Picker,
            dimensions: terminal_dimensions(),
        },
    )
    .await;

    assert_eq!(next_server_frame(&mut ws).await, TerminalServerFrame::Hello);
    let _ = ws.close(None).await;
}

#[tokio::test]
async fn one_listener_serves_terminal_websocket_and_native_grpc() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });

    let endpoint = Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
        .expect("valid native gRPC endpoint");
    let channel = endpoint
        .connect()
        .await
        .expect("connect native gRPC client");
    let response = FileServiceClient::new(channel)
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await
        .expect("call FileService on the production listener")
        .into_inner();
    assert!(!response.extensions_allowed.is_empty());

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    send_terminal_input(&mut ws, b"hello ws still upgrades\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "ws still upgrades").await;
    assert!(String::from_utf8_lossy(&output).contains("ws still upgrades"));
}

async fn send_terminal_input(ws: &mut TestWebSocket, bytes: Vec<u8>) {
    let data = TerminalData::try_new(bytes).expect("bounded terminal input");
    send_client_frame(ws, &TerminalClientFrame::Input(data)).await;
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
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(bytes) {
                    collected.extend_from_slice(data.as_bytes());
                }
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
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });

    let mut ws = connect_named_terminal(server.port(), "itest").await;

    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;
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
        common::spawn_server(port, cwd.path(), stub.to_str().expect("stub path"))
    });

    let mut ws = connect_named_terminal(server.port(), "itest").await;

    let mut ended = false;
    let mut closed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                ended = matches!(
                    decode_terminal_server_frame(encoded),
                    Ok(TerminalServerFrame::Ended)
                );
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
async fn invalid_session_name_closes_with_a_protocol_error() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });
    let mut ws = connect_terminal(server.port()).await;
    let invalid = mimux_wire::v1::TerminalClientFrame {
        payload: Some(mimux_wire::v1::terminal_client_frame::Payload::Hello(
            mimux_wire::v1::TerminalClientHello {
                target: Some(mimux_wire::v1::terminal_client_hello::Target::SessionName(
                    "bad name".to_owned(),
                )),
                dimensions: Some(mimux_wire::v1::TerminalDimensions {
                    columns: 120,
                    rows: 40,
                }),
            },
        )),
    }
    .encode_to_vec();
    ws.send(Message::binary(invalid))
        .await
        .expect("send invalid hello");

    let close = ws.next().await.expect("close frame").expect("valid close");
    let Message::Close(Some(close)) = close else {
        panic!("invalid terminal hello should close the WebSocket");
    };
    assert_eq!(close.code, CloseCode::Protocol);
}

#[tokio::test]
async fn malformed_first_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    ws.send(Message::binary(vec![0x80]))
        .await
        .expect("send malformed protobuf");

    assert_eq!(next_close_code(&mut ws).await, CloseCode::Protocol);
}

#[tokio::test]
async fn text_first_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    ws.send(Message::text("hello"))
        .await
        .expect("send text frame");

    assert_eq!(next_close_code(&mut ws).await, CloseCode::Protocol);
}

#[tokio::test]
async fn input_before_hello_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    send_terminal_input(&mut ws, b"too early".to_vec()).await;

    assert_eq!(next_close_code(&mut ws).await, CloseCode::Protocol);
}

#[tokio::test]
async fn duplicate_hello_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    send_named_hello(&mut ws, mimux_server::ECHO_TERM).await;

    assert_eq!(next_close_code(&mut ws).await, CloseCode::Protocol);
}

#[tokio::test]
async fn missing_hello_times_out_with_a_protocol_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    let close_code = tokio::time::timeout(Duration::from_secs(7), next_close_code(&mut ws))
        .await
        .expect("terminal hello timeout should close the socket");

    assert_eq!(close_code, CloseCode::Protocol);
}

#[tokio::test]
async fn term_attach_bridges_bytes_through_stub_tmux() {
    let stub = common::stub_tmux_echo_args();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), stub.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), "itest").await;

    // Newline flushes `cat`; PTY echo can duplicate the token.
    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    collected.extend_from_slice(data.as_bytes());
                }
            }
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => break,
            _ => {}
        }
    }

    let output = String::from_utf8_lossy(&collected);

    // A named live session must use a plain attach command instead of the picker bridge's
    // attach-or-create command.
    assert!(
        output.contains("attach-session -t =itest") && !output.contains("new-session -A -s itest"),
        "expected createless tmux args marker in output (proves resolved session_name attach), got: {output:?}"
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
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    collected.extend_from_slice(data.as_bytes());
                }
            }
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
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let server_pid = server.pid();

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    // Confirm the child is serving before measuring teardown.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    collected.extend_from_slice(data.as_bytes());
                }
            }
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
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    // Establish a working bridge before applying backpressure.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;
    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'i') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    collected.extend_from_slice(data.as_bytes());
                }
            }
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
    let chunk = TerminalData::try_new(vec![b'x'; 64 * 1024]).expect("maximum-sized input");
    let encoded = encode_terminal_client_frame(&TerminalClientFrame::Input(chunk));
    let flood = async {
        for _ in 0..512 {
            if ws.send(Message::binary(encoded.clone())).await.is_err() {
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
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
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
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let payload = vec![b'x'; 64 * 1024];
    send_terminal_input(&mut ws, payload.clone()).await;
    let mut collected = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while collected.len() < payload.len() && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    collected.extend_from_slice(data.as_bytes());
                }
            }
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) | Err(_) => {}
            other => panic!("socket stopped before the payload was echoed: {other:?}"),
        }
    }
    assert!(collected.len() >= payload.len());

    send_terminal_input(&mut ws, b"done\n".to_vec()).await;
    let mut observed_done = false;
    let mut done_output = Vec::new();
    let done_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < done_deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => {
                if let Ok(TerminalServerFrame::Output(data)) = decode_terminal_server_frame(encoded)
                {
                    done_output.extend_from_slice(data.as_bytes());
                    if done_output.windows(5).any(|window| window == b"done\n") {
                        observed_done = true;
                        break;
                    }
                }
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
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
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
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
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
    let url = format!("ws://127.0.0.1:{port}/ws");
    let (mut ws, _) = tokio::time::timeout(bound, tokio_tungstenite::connect_async(&url))
        .await
        .map_err(|_| "connect timed out".to_string())?
        .map_err(|e| format!("connect failed: {e}"))?;

    let hello = TerminalClientFrame::Hello {
        target: TerminalTarget::Named(
            SessionName::try_new(mimux_server::ECHO_TERM)
                .map_err(|error| format!("invalid echo session name: {error}"))?,
        ),
        dimensions: TerminalDimensions::try_new(120, 40)
            .map_err(|error| format!("invalid terminal dimensions: {error}"))?,
    };
    ws.send(Message::binary(encode_terminal_client_frame(&hello)))
        .await
        .map_err(|e| format!("hello send failed: {e}"))?;

    let handshake = tokio::time::timeout(bound, async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Binary(encoded))) => {
                    return decode_terminal_server_frame(encoded)
                        .map_err(|error| format!("handshake decode failed: {error}"));
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(message)) => {
                    return Err(format!("unexpected handshake frame: {message:?}"));
                }
                Some(Err(error)) => return Err(format!("handshake receive failed: {error}")),
                None => return Err("socket closed before handshake".to_string()),
            }
        }
    })
    .await
    .map_err(|_| "handshake timed out".to_string())??;
    if handshake != TerminalServerFrame::Hello {
        return Err(format!("unexpected handshake response: {handshake:?}"));
    }

    let input = TerminalClientFrame::Input(
        TerminalData::try_new(b"x\n".to_vec())
            .map_err(|error| format!("invalid echo input: {error}"))?,
    );
    ws.send(Message::binary(encode_terminal_client_frame(&input)))
        .await
        .map_err(|e| format!("input send failed: {e}"))?;

    let mut collected = Vec::<u8>::new();
    let deadline = tokio::time::Instant::now() + bound;
    while tokio::time::Instant::now() < deadline && !collected.contains(&b'x') {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Binary(encoded)))) => match decode_terminal_server_frame(encoded) {
                Ok(TerminalServerFrame::Output(data)) => {
                    collected.extend_from_slice(data.as_bytes());
                }
                Ok(_) => {}
                Err(error) => return Err(format!("output decode failed: {error}")),
            },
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
async fn missing_tmux_session_is_rejected_without_opening_a_terminal() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "missing").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionNotFound {
                session_name: session_name("missing"),
            },
        }
    );
    assert!(matches!(
        ws.next().await,
        Some(Ok(Message::Close(_))) | None
    ));
}

#[tokio::test]
async fn unexpected_tmux_inspection_failure_is_operational_error() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "unexpected").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionInspectionFailed,
        }
    );
}

#[tokio::test]
async fn terminal_session_health_distinguishes_live_missing_and_unavailable() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });
    let channel = Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
        .expect("valid native gRPC endpoint")
        .connect()
        .await
        .expect("connect native gRPC client");
    let mut client = TerminalSessionServiceClient::new(channel);

    let live = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "itest".to_owned(),
        })
        .await
        .expect("request live terminal session health")
        .into_inner();
    assert!(live.live);

    let missing = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "missing".to_owned(),
        })
        .await
        .expect("request missing terminal session health")
        .into_inner();
    assert!(!missing.live);

    let unavailable = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "unexpected".to_owned(),
        })
        .await
        .expect_err("unexpected terminal inspection must fail");
    assert_eq!(unavailable.code(), tonic::Code::Unavailable);
    assert_eq!(
        ErrorDetail::decode(unavailable.details())
            .expect("decode terminal error detail")
            .reason(),
        ErrorReason::TerminalUnavailable,
    );
}
