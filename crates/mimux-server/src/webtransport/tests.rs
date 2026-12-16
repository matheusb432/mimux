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

use super::{configuration, identity, reaches_by_name};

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

/// The listeners as the access routes change, at addresses that stand in for other interfaces':
/// Linux routes all of 127.0.0.0/8 to loopback.
#[cfg(target_os = "linux")]
mod access_routes {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use anyhow::Context as _;
    use mimux_models::connections::{
        HttpsConnectionOrigin, TailscaleAccess, TailscaleNodeAddresses, TailscaleServeReport,
        TailscaleUnavailable, TailscaleUnavailableReason,
    };
    use wtransport::{ClientConfig, Endpoint};

    use super::STEP_TIMEOUT;
    use crate::webtransport::{
        ListenerAddressChoice, TransportRuntime,
        test_support::{udp_port_held, udp_port_released},
    };

    const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
    const ROUTED: ListenerAddressChoice = ListenerAddressChoice::Routed {
        proxy_stream_ip: None,
        loopback: LOOPBACK,
    };
    const TAILSCALE_STAND_IN: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    const TAILSCALE_STAND_IN_NEXT: IpAddr = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 5));
    /// A report that Tailscale Serve maps this server, on a node with `addresses`.
    fn tailscale_serve_enabled<const N: usize>(
        addresses: [IpAddr; N],
    ) -> anyhow::Result<TailscaleServeReport> {
        Ok(TailscaleServeReport {
            access: TailscaleAccess::Enabled(HttpsConnectionOrigin::try_new(
                "https://box.example.ts.net",
            )?),
            node_addresses: TailscaleNodeAddresses::from_reported(addresses),
        })
    }

    #[tokio::test]
    async fn listeners_follow_the_access_routes_as_they_change() -> anyhow::Result<()> {
        let runtime = TransportRuntime::bind(ROUTED, 0).await?;
        let port = runtime.port();
        assert!(udp_port_held(LOOPBACK, port));
        assert!(!udp_port_held(TAILSCALE_STAND_IN, port));

        runtime
            .note_tailscale_serve(&tailscale_serve_enabled([TAILSCALE_STAND_IN])?)
            .await;
        assert!(udp_port_held(TAILSCALE_STAND_IN, port));

        for silent in [
            TailscaleAccess::Conflict("another service owns the root handler".to_owned()),
            TailscaleAccess::Unavailable(TailscaleUnavailable {
                reason: TailscaleUnavailableReason::NotConnected,
                message: "offline".to_owned(),
            }),
        ] {
            runtime.note_tailscale_serve(&silent.clone().into()).await;
            assert!(
                udp_port_held(TAILSCALE_STAND_IN, port),
                "{silent:?} says nothing of the mapping"
            );
        }
        runtime
            .note_tailscale_serve(&tailscale_serve_enabled([TAILSCALE_STAND_IN_NEXT])?)
            .await;
        assert!(udp_port_held(TAILSCALE_STAND_IN_NEXT, port));
        assert!(
            udp_port_released(TAILSCALE_STAND_IN, port).await,
            "an address Tailscale no longer reports is left"
        );
        runtime
            .note_tailscale_serve(&TailscaleAccess::Available.into())
            .await;
        assert!(udp_port_released(TAILSCALE_STAND_IN_NEXT, port).await);
        assert!(udp_port_held(LOOPBACK, port));
        Ok(())
    }

    #[tokio::test]
    async fn a_fixed_listener_ignores_the_access_routes() -> anyhow::Result<()> {
        let runtime =
            TransportRuntime::bind(ListenerAddressChoice::Fixed(TAILSCALE_STAND_IN), 0).await?;
        let port = runtime.port();
        runtime
            .note_tailscale_serve(&tailscale_serve_enabled([TAILSCALE_STAND_IN_NEXT])?)
            .await;
        assert!(udp_port_held(TAILSCALE_STAND_IN, port));
        assert!(!udp_port_held(TAILSCALE_STAND_IN_NEXT, port));
        Ok(())
    }

    #[tokio::test]
    async fn disabling_tailscale_serve_closes_connections_on_its_listener() -> anyhow::Result<()> {
        let runtime = TransportRuntime::bind(ROUTED, 0).await?;
        runtime
            .note_tailscale_serve(&tailscale_serve_enabled([TAILSCALE_STAND_IN])?)
            .await;
        let mut sessions = runtime
            .incoming_sessions
            .lock()
            .unwrap()
            .take()
            .context("the runtime keeps its sessions until it runs")?;
        let certificate_hash = runtime
            .listening
            .lock()
            .await
            .certificates
            .current
            .certificate_chain()
            .as_slice()[0]
            .hash();
        let client = Endpoint::client(
            ClientConfig::builder()
                .with_bind_address(SocketAddr::from(([127, 0, 0, 1], 0)))
                .with_server_certificate_hashes([certificate_hash])
                .build(),
        )?;
        let url = format!("https://{TAILSCALE_STAND_IN}:{}/streams", runtime.port());
        let (client_connection, _server_connection) = tokio::time::timeout(STEP_TIMEOUT, async {
            tokio::try_join!(
                async { anyhow::Ok(client.connect(url.as_str()).await?) },
                async {
                    let incoming = sessions
                        .recv()
                        .await
                        .context("the Tailscale listener forwards the session")?;
                    anyhow::Ok(incoming.await?.accept().await?)
                },
            )
        })
        .await
        .context("the session opens through the Tailscale listener")??;

        runtime
            .note_tailscale_serve(&TailscaleAccess::Available.into())
            .await;
        tokio::time::timeout(STEP_TIMEOUT, client_connection.closed())
            .await
            .context("disabling Tailscale Serve closes the connection it carried")?;
        Ok(())
    }
}

#[test]
fn only_a_client_that_reaches_this_server_by_name_asks_for_tailscale() -> anyhow::Result<()> {
    use mimux_models::connections::ConnectionOrigin;
    for (origin, by_name) in [
        ("https://box.example.ts.net", true),
        ("http://localhost:7681", false),
        ("http://127.0.0.1:7681", false),
        ("http://[::1]:7681", false),
        ("https://192.0.2.20", false),
    ] {
        assert_eq!(
            reaches_by_name(&ConnectionOrigin::parse(origin)?),
            by_name,
            "{origin}"
        );
    }
    Ok(())
}
