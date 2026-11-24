//! The WebTransport endpoint as `TransportRuntime` configures it, against a raw HTTP/3 client that
//! writes frames a browser sends on its own schedule.

use std::{net::SocketAddr, time::Duration};

use anyhow::Context as _;
use tokio::io::AsyncReadExt as _;
use wtransport::{
    ClientConfig, Endpoint, SessionId, StreamId, VarInt,
    proto::{
        bytes::BytesWriter as _, frame::Frame, session::SessionRequest, settings::Settings,
        stream_header::StreamHeader,
    },
    quinn,
};

use super::{configuration, identity};

const STEP_TIMEOUT: Duration = Duration::from_secs(5);

/// `PRIORITY_UPDATE` (0xf0700) for request stream 0 at urgency 4, incremental: a frame wtransport
/// does not parse, whose bytes Chromium sends on the control stream of its HTTP/3 connections.
fn chromium_priority_update() -> anyhow::Result<Vec<u8>> {
    let priority_field_value = b"u=4, i";
    let mut payload = Vec::new();
    payload.put_varint(VarInt::from_u32(0))?;
    payload.extend_from_slice(priority_field_value);
    let mut frame = Vec::new();
    frame.put_varint(VarInt::from_u32(0xf_0700))?;
    frame.put_varint(VarInt::try_from_u64(u64::try_from(payload.len())?)?)?;
    frame.extend_from_slice(&payload);
    Ok(frame)
}

#[tokio::test]
async fn session_survives_unknown_frame_on_control_stream() -> anyhow::Result<()> {
    let identity = identity()?;
    let certificate_hash = identity.certificate_chain().as_slice()[0].hash();
    let server = Endpoint::server(configuration(
        SocketAddr::from(([127, 0, 0, 1], 0)),
        identity,
    )?)?;
    let server_address = server.local_addr()?;
    let session = tokio::spawn(async move {
        let request = server.accept().await.await?;
        let connection = request.accept().await?;
        let (_send, receive) = connection.accept_bi().await?;
        let mut message = Vec::new();
        receive.take(64).read_to_end(&mut message).await?;
        anyhow::Ok((server, connection, message))
    });

    let client_config = ClientConfig::builder()
        .with_bind_address(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_server_certificate_hashes([certificate_hash])
        .build();
    let mut client = quinn::Endpoint::client(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    client.set_default_client_config(client_config.quic_config().clone());
    let connection =
        tokio::time::timeout(STEP_TIMEOUT, client.connect(server_address, "localhost")?)
            .await
            .context("the QUIC handshake finishes")??;

    let mut control = connection.open_uni().await?;
    let mut control_bytes = Vec::new();
    StreamHeader::new_control().write(&mut control_bytes)?;
    Settings::builder()
        .enable_webtransport()
        .enable_h3_datagrams()
        .build()
        .generate_frame()
        .write(&mut control_bytes)?;
    control_bytes.extend(chromium_priority_update()?);
    control.write_all(&control_bytes).await?;

    let (mut connect_send, mut connect_receive) = connection.open_bi().await?;
    let mut connect_bytes = Vec::new();
    SessionRequest::new(format!(
        "https://localhost:{}/streams",
        server_address.port()
    ))?
    .headers()
    .generate_frame()
    .write(&mut connect_bytes)?;
    connect_send.write_all(&connect_bytes).await?;
    let mut response = [0; 64];
    tokio::time::timeout(STEP_TIMEOUT, connect_receive.read(&mut response))
        .await
        .context("the server answers the CONNECT request")??
        .context("the CONNECT stream stays open")?;

    let connect_stream_id = quinn::VarInt::from(connect_send.id()).into_inner();
    let session_id = SessionId::try_from_session_stream(StreamId::new(VarInt::try_from_u64(
        connect_stream_id,
    )?))?;
    let (mut stream_send, _stream_receive) = connection.open_bi().await?;
    let mut stream_bytes = Vec::new();
    Frame::new_webtransport(session_id).write(&mut stream_bytes)?;
    stream_bytes.extend_from_slice(b"ping");
    stream_send.write_all(&stream_bytes).await?;
    stream_send.finish()?;

    let (_server, _connection, message) = tokio::time::timeout(STEP_TIMEOUT, session)
        .await
        .context("the session's first stream arrives")??
        .context("the server keeps the session")?;
    assert_eq!(message, b"ping");
    Ok(())
}
