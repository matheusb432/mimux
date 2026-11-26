//! Covers the terminal stream's handshake, probes, visibility, protocol errors, and compression.

use std::time::Duration;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use mimux_wire::{
    pb::{GetUploadFileConstraintsRequest, file_service_client::FileServiceClient},
    terminal::{
        TerminalClientFrame, TerminalData, TerminalReconnectPolicy, TerminalServerFrame,
        TerminalTarget, TerminalVisibility, encode_terminal_client_frame,
    },
};

use super::{
    collect_until_output_contains, common, connect_named_terminal, next_server_frame,
    open_terminal, send_client_frame, send_terminal_input, session_name, support,
    terminal_open_request,
};

async fn assert_protocol_reset<S>(ws: &mut S)
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin,
{
    let error = ws.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset, "{error}");
}

#[tokio::test]
async fn picker_target_completes_the_in_band_handshake() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = open_terminal(server.port(), TerminalTarget::Picker).await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            multiplexer: None,
        }
    );
    let _ = ws.close().await;
}

#[tokio::test]
async fn one_listener_serves_terminal_websocket_and_native_grpc() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });

    let channel = support::connect(server.port()).await;
    let response = FileServiceClient::new(channel)
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(response.size_bytes_max > 0);

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    send_terminal_input(&mut ws, b"hello ws still upgrades\n".to_vec()).await;
    let output = collect_until_output_contains(&mut ws, &["ws still upgrades"]).await;
    assert!(String::from_utf8_lossy(&output).contains("ws still upgrades"));
}

#[tokio::test]
async fn foreground_probe_preserves_the_open_terminal_and_echoes_the_nonce() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    for nonce in [1, u64::MAX] {
        send_client_frame(&mut ws, &TerminalClientFrame::ResumeProbe(nonce)).await;
        assert_eq!(
            next_server_frame(&mut ws).await,
            TerminalServerFrame::ResumeProbeAck(nonce)
        );
    }
    send_terminal_input(&mut ws, b"same terminal after probe\n".to_vec()).await;
    let output = collect_until_output_contains(&mut ws, &["same terminal after probe"]).await;
    assert!(String::from_utf8_lossy(&output).contains("same terminal after probe"));
}

#[tokio::test]
async fn visibility_changes_keep_the_open_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    for visibility in [TerminalVisibility::Hidden, TerminalVisibility::Shown] {
        send_client_frame(&mut ws, &TerminalClientFrame::Visibility(visibility.into())).await;
    }
    send_terminal_input(&mut ws, b"same terminal after hiding\n".to_vec()).await;
    let output = collect_until_output_contains(&mut ws, &["same terminal after hiding"]).await;
    assert!(String::from_utf8_lossy(&output).contains("same terminal after hiding"));
}

#[tokio::test]
async fn invalid_session_name_closes_with_a_protocol_error() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });
    let invalid = mimux_wire::pb::TerminalClientHello {
        target: Some(mimux_wire::pb::terminal_client_hello::Target::SessionName(
            "bad name".to_owned(),
        )),
        dimensions: Some(mimux_wire::pb::TerminalDimensions {
            columns: 120,
            rows: 40,
        }),
        ..Default::default()
    };
    let mut ws = support::open_stream(
        server.port(),
        mimux_wire::pb::stream_open::Request::Terminal(invalid),
    )
    .await;

    assert_protocol_reset(&mut ws).await;
}

#[tokio::test]
async fn malformed_stream_open_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = support::stream_connection(server.port())
        .await
        .open_raw()
        .await
        .unwrap();

    ws.send(Bytes::from(vec![0x80])).await.unwrap();

    assert_protocol_reset(&mut ws).await;
}

#[tokio::test]
async fn malformed_client_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    ws.send(Bytes::from(vec![0x80])).await.unwrap();

    assert_protocol_reset(&mut ws).await;
}

#[tokio::test]
async fn terminal_frames_share_one_compression_history() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut stream = support::open_stream(
        server.port(),
        terminal_open_request(TerminalTarget::Named(mimux_models::HostSession::local(
            session_name(mimux_server::ECHO_TERM),
        ))),
    )
    .await;
    let mut decoder = mimux_wire::terminal::TerminalServerFrameDecoder::default();
    let hello = decoder
        .decode(stream.next().await.unwrap().unwrap())
        .unwrap();
    assert!(matches!(hello, TerminalServerFrame::Hello { .. }));
    // Distinct lines compress poorly on their own, so a cheap repeat must reuse the history.
    let lines = (0..64_u64)
        .map(|line| format!("{:016x}", line.wrapping_mul(0x9e37_79b9_7f4a_7c15)))
        .collect::<Vec<_>>()
        .join("\n");
    let mut round_bytes = Vec::new();
    for round in 0..2 {
        let marker = format!("round {round} done");
        let input = TerminalData::try_new(format!("{lines}\n{marker}\n").into_bytes()).unwrap();
        stream
            .send(Bytes::from(encode_terminal_client_frame(
                &TerminalClientFrame::Input(input),
            )))
            .await
            .unwrap();
        let bytes = tokio::time::timeout(
            Duration::from_secs(5),
            receive_echoed_lines(&mut stream, &mut decoder, &marker),
        )
        .await
        .unwrap();
        round_bytes.push(bytes);
    }
    assert!(
        round_bytes[1] * 4 < round_bytes[0],
        "repeated output took {round_bytes:?} bytes"
    );
}

/// Receives output until `cat` printed the marker, returning the bytes on the wire.
async fn receive_echoed_lines(
    stream: &mut support::streaming::ClientStream,
    decoder: &mut mimux_wire::terminal::TerminalServerFrameDecoder,
    marker: &str,
) -> usize {
    let mut output = String::new();
    let mut bytes = 0;
    while !output.contains(marker) {
        let encoded = stream.next().await.unwrap().unwrap();
        bytes += encoded.len();
        if let TerminalServerFrame::Output(data) = decoder.decode(encoded).unwrap() {
            output.push_str(&String::from_utf8_lossy(data.as_bytes()));
        }
    }
    bytes
}
