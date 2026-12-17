//! A phone pairs over the site's HTTPS proxy and opens its terminal directly over UDP.

use std::{
    convert::Infallible,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    pin::Pin,
};

use anyhow::{Context as _, Result, ensure};
use futures_util::{SinkExt as _, StreamExt as _};
use http_body_util::BodyExt as _;
use hyper::{Request, Uri, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::{
    client::legacy::{
        Client,
        connect::{HttpConnector, dns::Name},
    },
    rt::{TokioExecutor, TokioIo},
};
use mimux_models::connections::{PairingCredential, parse_pairing_url};
use mimux_wire::{
    pb::{self, connection_service_client::ConnectionServiceClient},
    streaming::{FRAME_BYTES_MAX, codec::FrameCodec},
    terminal::{
        TerminalClientFrame, TerminalData, TerminalDimensions, TerminalHello, TerminalServerFrame,
        TerminalServerFrameDecoder, TerminalTarget, TerminalVisibility,
        encode_terminal_client_frame, encode_terminal_hello,
    },
};
use prost::Message as _;
use tokio::net::TcpListener;
use tokio_rustls::{TlsAcceptor, rustls};
use tonic_web::GrpcWebClientService;
use wtransport::{
    config::{DnsLookupFuture, DnsResolver},
    endpoint::ConnectOptions,
    tls::Sha256Digest,
};

use crate::support::{Server, desktop::session_tmux, isolated_command, local, within};

const HOST: &str = "desk.example.test";
// A second loopback address makes the UDP connection depend on the configured binding.
const PROXY_IP: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 2);

#[tokio::test]
async fn phone_pairs_over_https_and_exchanges_terminal_bytes_over_udp() -> Result<()> {
    let listener = TcpListener::bind((PROXY_IP, 0)).await?;
    let address = listener.local_addr()?;
    let origin = format!("https://{HOST}:{}", address.port());
    let executables = tempfile::tempdir()?;
    session_tmux(executables.path());
    let server = Server::start(
        executables.path(),
        &format!("[server]\nproxy_origin = \"{origin}\"\nproxy_stream_ip = \"{PROXY_IP}\"\n"),
    );
    let credential = pairing_credential(&server, executables.path(), &origin).await?;
    let (acceptor, trust) = proxy_tls()?;
    let bootstrap = within("pairing and stream discovery over HTTPS", async {
        tokio::select! {
            result = proxy(listener, acceptor, server.port()) => {
                result?;
                anyhow::bail!("the HTTPS proxy stopped before stream discovery")
            }
            result = pair_and_open(address, trust, &origin, credential) => result,
        }
    })
    .await?;
    within(
        "terminal echo over WebTransport",
        terminal_echo(bootstrap, &origin),
    )
    .await
}

async fn pairing_credential(
    server: &Server,
    executables: &Path,
    origin: &str,
) -> Result<PairingCredential> {
    // The CLI delegates pairing to the matching mimux-server beside its own executable.
    let binary = Path::new(env!("CARGO_BIN_EXE_mimux-gui-test-cli"));
    let installation = tempfile::tempdir_in(binary.parent().context("CLI directory")?)?;
    let cli = installation.path().join("mimux");
    fs::hard_link(binary, &cli)?;
    fs::hard_link(
        env!("CARGO_BIN_EXE_mimux-gui-test-server"),
        installation.path().join("mimux-server"),
    )?;
    let mut command =
        tokio::process::Command::from(isolated_command(&cli, server.root(), executables));
    let output = within(
        "CLI pairing link",
        command
            .args([
                "--port",
                &server.port().to_string(),
                "pair",
                "--origin",
                origin,
                "--json",
            ])
            .kill_on_drop(true)
            .output(),
    )
    .await?;
    ensure!(
        output.status.success(),
        "mimux pair: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let grant: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let link = grant["url"].as_str().context("missing pairing URL")?;
    let (page, credential) = parse_pairing_url(link)?;
    assert_eq!(page.as_str(), origin);
    Ok(credential)
}

fn proxy_tls() -> Result<(TlsAcceptor, rustls::ClientConfig)> {
    let identity = wtransport::Identity::self_signed([HOST])?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(
        identity.certificate_chain().as_slice()[0]
            .der()
            .to_vec()
            .into(),
    )?;
    let mut server = wtransport::tls::server::build_default_tls_config(identity);
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    let client = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok((TlsAcceptor::from(std::sync::Arc::new(server)), client))
}

async fn proxy(listener: TcpListener, acceptor: TlsAcceptor, port: u16) -> Result<()> {
    let upstream = Client::builder(TokioExecutor::new()).build_http::<Incoming>();
    loop {
        let (stream, peer) = listener.accept().await?;
        let tls = acceptor.accept(stream).await?;
        let address: hyper::header::HeaderValue = peer.ip().to_string().parse()?;
        let forward = service_fn(|mut request: Request<Incoming>| {
            request
                .headers_mut()
                .insert("x-forwarded-for", address.clone());
            let path = request.uri().path_and_query().cloned();
            let upstream = &upstream;
            async move {
                *request.uri_mut() = Uri::builder()
                    .scheme("http")
                    .authority(format!("127.0.0.1:{port}"))
                    .path_and_query(path.context("missing request path")?)
                    .build()?;
                Ok::<_, anyhow::Error>(upstream.request(request).await?)
            }
        });
        http1::Builder::new()
            .keep_alive(false)
            .serve_connection(TokioIo::new(tls), forward)
            .await?;
    }
}

async fn pair_and_open(
    address: SocketAddr,
    trust: rustls::ClientConfig,
    origin: &str,
    credential: PairingCredential,
) -> Result<pb::OpenStreamConnectionResponse> {
    let mut http =
        HttpConnector::new_with_resolver(tower::service_fn(move |name: Name| async move {
            assert_eq!(name.as_str(), HOST);
            Ok::<_, Infallible>(std::iter::once(address))
        }));
    http.enforce_http(false);
    let https = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(trust)
        .https_only()
        .enable_http1()
        .wrap_connector(http);
    let client = Client::builder(TokioExecutor::new())
        .build::<_, tonic_web::GrpcWebCall<tonic::body::Body>>(https);
    let page = client.get(origin.parse()?).await?;
    assert_eq!(page.status(), hyper::StatusCode::OK);
    let mut body = page.into_body();
    ensure!(
        body.frame().await.context("missing app page")??.is_data(),
        "empty app page"
    );
    while let Some(frame) = body.frame().await {
        frame?;
    }

    let mut connections =
        ConnectionServiceClient::with_origin(GrpcWebClientService::new(client), origin.parse()?);
    let mut pair = tonic::Request::new(pb::PairDeviceRequest {
        credential: credential.expose().to_owned(),
        label: "Test phone".to_owned(),
        credential_in_response: true,
    });
    pair.metadata_mut().insert("origin", origin.parse()?);
    let paired = connections
        .pair_device(pair)
        .await
        .context("pairing over HTTPS")?;
    let cookie = paired
        .metadata()
        .get("set-cookie")
        .context("missing session cookie")?
        .to_str()?;
    assert!(cookie.split(';').any(|part| part.trim() == "Secure"));

    let mut open = tonic::Request::new(pb::OpenStreamConnectionRequest {});
    open.metadata_mut().insert("origin", origin.parse()?);
    open.metadata_mut().insert(
        "authorization",
        format!("Bearer {}", paired.into_inner().device_credential).parse()?,
    );
    Ok(connections
        .open_stream_connection(open)
        .await
        .context("discovering the UDP listener")?
        .into_inner())
}

#[derive(Debug)]
struct LoopbackDns;

impl DnsResolver for LoopbackDns {
    fn resolve(&self, host: &str) -> Pin<Box<dyn DnsLookupFuture>> {
        let address = host
            .split_once(':')
            .filter(|(name, _)| *name == HOST)
            .and_then(|(_, port)| port.parse::<u16>().ok())
            .map(|port| SocketAddr::from((PROXY_IP, port)));
        Box::pin(async move { Ok(address) })
    }
}

async fn terminal_echo(bootstrap: pb::OpenStreamConnectionResponse, origin: &str) -> Result<()> {
    let url: Uri = bootstrap.url.parse()?;
    assert_eq!(url.host(), Some(HOST));
    let hashes = bootstrap
        .certificate_hashes
        .iter()
        .map(|hash| hash.as_slice().try_into().map(Sha256Digest::new))
        .collect::<Result<Vec<_>, _>>()?;
    let config = wtransport::ClientConfig::builder()
        .with_bind_default()
        .with_server_certificate_hashes(hashes)
        .dns_resolver(LoopbackDns)
        .build();
    let endpoint = wtransport::Endpoint::client(config)?;
    let options = ConnectOptions::builder(&bootstrap.url)
        .add_header("origin", origin)
        .build();
    let connection = endpoint.connect(options).await?;
    let (send, receive) = connection.open_bi().await?.await?;
    let mut stream = tokio_util::codec::Framed::new(
        tokio::io::join(receive, send),
        FrameCodec::new(FRAME_BYTES_MAX),
    );
    let hello = encode_terminal_hello(&TerminalHello {
        phone: false,
        resize_notifications: true,
        target: TerminalTarget::Named(local(mimux_server::ECHO_TERM)),
        dimensions: TerminalDimensions::default(),
        visibility: TerminalVisibility::Shown,
        held_recent_files: None,
        output_cadence: None,
    });
    let open = pb::StreamOpen {
        request: Some(pb::stream_open::Request::Terminal(hello)),
        feed_compression: false,
    };
    stream.send(open.encode_to_vec().into()).await?;
    let mut decoder = TerminalServerFrameDecoder::default();
    let reply = decoder.decode(stream.next().await.context("missing terminal hello")??)?;
    ensure!(
        matches!(reply, TerminalServerFrame::Hello { .. }),
        "terminal refused: {reply:?}"
    );
    let input = b"phone";
    let frame = TerminalClientFrame::Input(TerminalData::try_new(input.as_slice())?);
    stream
        .send(encode_terminal_client_frame(&frame).into())
        .await?;
    let mut output = Vec::new();
    while output.len() < input.len() {
        let frame = stream
            .next()
            .await
            .context("terminal closed before echo")??;
        if let TerminalServerFrame::Output(data) = decoder.decode(frame)? {
            output.extend_from_slice(data.as_bytes());
        }
    }
    assert_eq!(output, input);
    Ok(())
}
