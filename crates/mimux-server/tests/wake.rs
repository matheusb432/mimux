#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Waking a configured host over Wake-on-LAN through a real server: a box on the host's home
//! network sends the magic packet there and lists the host as one it can wake, a box on another
//! network refuses and sends nothing, a box with two cards there sends on the one it names, and a
//! host without a wake target is refused as unconfigured.
//! The configured wake relay reaches only the callers the server authenticates, locked passcode
//! devices included, with the certificates the server reads from it that have not expired.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    os::{
        fd::{AsRawFd as _, OwnedFd},
        unix::fs::PermissionsExt as _,
    },
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use mimux_wire::pb::{
    self, ErrorDetail, ErrorReason, terminal_session_service_client::TerminalSessionServiceClient,
};
use nix::sys::{
    socket::{AddressFamily, LinkAddr, SockFlag, SockProtocol, SockType},
    time::{TimeVal, TimeValLike as _},
};
use prost::Message as _;
use tokio::{net::UdpSocket, time::timeout};
use tonic::Code;

use crate::support::{
    self,
    network_lab::{LabBox, NetworkLab},
};

/// Fails every connection as a host whose `sshd` refuses it, so no test reaches a real host.
const REFUSING_SSH: &str = "#!/bin/sh
echo 'ssh: connect to host port 22: Connection refused' >&2
exit 255
";

/// The card address the configured host's wake packet carries.
const HOST_MAC: [u8; 6] = [0x02, 0, 0, 0, 0, 0xaa];
const WAKE_PACKET_COPIES: usize = 3;
/// How long a refused wake is given to send nothing, far longer than a sent one takes to arrive.
const SILENCE_WAIT: Duration = Duration::from_millis(500);

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Starts a hermetic server, inside `lab_box` when given and from the box's Tailscale installation
/// there, whose configuration names it `name` with `[remote]` lines `remote` beside, and whose
/// `ssh` refuses every host.
fn start_server(
    lab_box: Option<&LabBox>,
    root: &Path,
    name: &str,
    remote: &str,
) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    write_executable(&executables.join("ssh"), REFUSING_SSH);
    let configuration = root.join("config.toml");
    std::fs::write(
        &configuration,
        format!("[remote]\nname = \"{name}\"\n{remote}"),
    )
    .unwrap();
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    let installation = lab_box.map(LabBox::tailscale_installation);
    let spawn = || {
        support::spawn_on_free_port(|port| {
            let mut command = match &installation {
                Some(installation) => installation.server_command(root, &[&executables]),
                None => support::server_command(root, &[&executables]),
            };
            command
                .args(["--hermetic", "--port", &port.to_string()])
                .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
                .env("MIMUX_CONFIG", &configuration)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
    };
    let server = match lab_box {
        Some(lab_box) => lab_box.run(spawn),
        None => spawn(),
    };
    match installation {
        Some(installation) => server.running_from(installation),
        None => server,
    }
}

fn wake_line(home_gateway_mac: &str) -> String {
    let mac = HOST_MAC.map(|octet| format!("{octet:02x}")).join(":");
    format!(
        "hosts = [\"tower\"]\nwake = {{ tower = {{ mac = \"{mac}\", home_gateway_mac = \"{home_gateway_mac}\" }} }}\n"
    )
}

async fn wake(channel: &support::Channel, host: &str) -> Result<String, tonic::Status> {
    TerminalSessionServiceClient::new(channel.clone())
        .wake_remote_host(pb::WakeRemoteHostRequest {
            host: host.to_owned(),
        })
        .await
        .map(|response| response.into_inner().interface)
}

fn reason(status: &tonic::Status) -> ErrorReason {
    ErrorDetail::decode(status.details()).unwrap().reason()
}

/// What the server lists about waking the configured `host`.
async fn listed_wake(channel: &support::Channel, host: &str) -> pb::RemoteHostWake {
    TerminalSessionServiceClient::new(channel.clone())
        .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .remote_hosts
        .into_iter()
        .find(|listed| listed.host == host)
        .unwrap()
        .wake()
}

fn magic_packet() -> Vec<u8> {
    let mut packet = vec![0xff; 6];
    for _ in 0..16 {
        packet.extend_from_slice(&HOST_MAC);
    }
    packet
}

/// What the server answers the caller of `channel` about itself and its credential.
async fn authentication(channel: &support::Channel) -> pb::GetConnectionAuthenticationResponse {
    pb::connection_service_client::ConnectionServiceClient::new(channel.clone())
        .get_connection_authentication(pb::GetConnectionAuthenticationRequest {})
        .await
        .unwrap()
        .into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_configured_wake_relay_reaches_only_callers_the_server_authenticates() {
    let root = tempfile::tempdir().unwrap();
    let server = start_server(
        None,
        root.path(),
        support::HOST_NAME,
        "hosts = [\"tower\"]\nwake_relay = \"http://home-phone:7979\"\n",
    );
    let told = authentication(&support::connect(server.port()).await).await;
    assert!(told.authenticated);
    assert_eq!(
        told.wake_relay.as_deref(),
        Some("http://home-phone:7979/")
    );
    let anonymous =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{}", server.port()))
            .unwrap()
            .connect()
            .await
            .unwrap();
    let anonymous = pb::connection_service_client::ConnectionServiceClient::new(anonymous)
        .get_connection_authentication(pb::GetConnectionAuthenticationRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(!anonymous.authenticated);
    assert_eq!(anonymous.wake_relay, None);
}

/// Answers every request with `body` as the relay's certificate list, as the home phone's relay
/// does, returning the port it listens on.
async fn certificate_list_page(body: Vec<u8>) -> u16 {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut connection, _)) = listener.accept().await {
            let mut request = [0; 4096];
            let _ = connection.read(&mut request).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n",
                body.len()
            );
            let _ = connection.write_all(head.as_bytes()).await;
            let _ = connection.write_all(&body).await;
        }
    });
    port
}

/// Pairs a device with a passcode, made up for the test, and returns what the server answers it
/// while it is locked.
async fn locked_device_authentication(
    channel: &support::Channel,
    port: u16,
) -> pb::GetConnectionAuthenticationResponse {
    let origin = format!("http://127.0.0.1:{port}");
    let mut host = pb::connection_service_client::ConnectionServiceClient::new(channel.clone());
    let grant = host
        .issue_pairing_credential(pb::IssuePairingCredentialRequest {
            origin: origin.clone(),
            passcode: Some("1234".to_owned()),
        })
        .await
        .unwrap()
        .into_inner();
    let mut exchange = tonic::Request::new(pb::PairDeviceRequest {
        credential: grant.credential,
        label: "Home phone".to_owned(),
        credential_in_response: true,
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
    let credential = host
        .pair_device(exchange)
        .await
        .unwrap()
        .into_inner()
        .device_credential;
    let mut request = tonic::Request::new(pb::GetConnectionAuthenticationRequest {});
    request.metadata_mut().insert(
        "authorization",
        format!("Bearer {credential}").parse().unwrap(),
    );
    let anonymous = tonic::transport::Endpoint::from_shared(origin)
        .unwrap()
        .connect()
        .await
        .unwrap();
    pb::connection_service_client::ConnectionServiceClient::new(anonymous)
        .get_connection_authentication(request)
        .await
        .unwrap()
        .into_inner()
}

#[tokio::test(flavor = "multi_thread")]
async fn authenticated_and_locked_callers_learn_the_relays_unexpired_certificates_and_where_it_listens()
 {
    use mimux_models::{
        connections::wake_relay::{CertificateSha256, WakeRelayCertificate, WakeRelayCertificates},
        phone_relay::PhoneRelayCertificates,
    };

    let now = jiff::Timestamp::now();
    let certificate = |sha256: u8, not_before: jiff::Timestamp| {
        WakeRelayCertificate::try_new(
            CertificateSha256::new([sha256; 32]),
            not_before,
            not_before + jiff::SignedDuration::from_hours(13 * 24),
        )
        .unwrap()
    };
    let expired = certificate(1, now - jiff::SignedDuration::from_hours(14 * 24));
    let current = certificate(2, now - jiff::SignedDuration::from_hours(24));
    let list = PhoneRelayCertificates {
        listen: SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 7980),
        certificates: WakeRelayCertificates::try_new(vec![expired, current]).unwrap(),
    };
    let relay_port = certificate_list_page(
        mimux_wire::phone_relay::phone_relay_certificates_to_json(&list).unwrap(),
    )
    .await;
    let root = tempfile::tempdir().unwrap();
    let server = start_server(
        None,
        root.path(),
        support::HOST_NAME,
        &format!("hosts = [\"tower\"]\nwake_relay = \"http://127.0.0.1:{relay_port}\"\n"),
    );
    let channel = support::connect(server.port()).await;

    let deadline = Instant::now() + Duration::from_secs(10);
    let told = loop {
        let told = authentication(&channel).await;
        if !told.wake_relay_certificates.is_empty() || Instant::now() > deadline {
            break told;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    assert_eq!(
        told.wake_relay_certificates,
        [pb::WakeRelayCertificate {
            sha256: vec![2; 32],
            not_before_unix_seconds: current.not_before().as_second(),
            not_after_unix_seconds: current.not_after().as_second(),
        }]
    );
    assert_eq!(told.wake_relay_listen.as_deref(), Some("192.0.2.7:7980"));
    let locked = locked_device_authentication(&channel, server.port()).await;
    assert_eq!(locked.device_lock(), pb::DeviceLock::Locked);
    assert_eq!(locked.wake_relay, told.wake_relay);
    assert_eq!(locked.wake_relay_certificates, told.wake_relay_certificates);
    assert_eq!(locked.wake_relay_listen, told.wake_relay_listen);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_wake_relay_is_ignored_while_the_hosts_stay() {
    let root = tempfile::tempdir().unwrap();
    let server = start_server(
        None,
        root.path(),
        support::HOST_NAME,
        "hosts = [\"tower\"]\nwake_relay = \"home-phone:7979\"\n",
    );
    let channel = support::connect(server.port()).await;
    let told = authentication(&channel).await;
    assert!(told.authenticated);
    assert_eq!(told.wake_relay, None);
    assert_eq!(
        listed_wake(&channel, "tower").await,
        pb::RemoteHostWake::Unconfigured
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_without_a_wake_target_is_refused_as_unconfigured() {
    let root = tempfile::tempdir().unwrap();
    let server = start_server(
        None,
        root.path(),
        support::HOST_NAME,
        "hosts = [\"tower\"]\n",
    );
    let channel = support::connect(server.port()).await;

    let refused = wake(&channel, "tower").await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!(reason(&refused), ErrorReason::WakeUnconfigured);
    assert_eq!(
        listed_wake(&channel, "tower").await,
        pb::RemoteHostWake::Unconfigured
    );

    let unknown = wake(&channel, "server").await.unwrap_err();
    assert_eq!(unknown.code(), Code::InvalidArgument, "{unknown:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn waking_this_machine_is_refused_while_its_own_wake_target_leaves_the_hosts_wakes_alone() {
    let root = tempfile::tempdir().unwrap();
    let own_mac = "02:00:00:00:00:bb";
    let server = start_server(
        None,
        root.path(),
        support::HOST_NAME,
        &format!(
            "hosts = [\"tower\"]\nwake = {{ {} = {{ mac = \"{own_mac}\", home_gateway_mac = \"02:00:00:00:00:01\" }}, tower = {{ mac = \"02:00:00:00:00:aa\", home_gateway_mac = \"02:00:00:00:00:01\" }} }}\n",
            support::HOST_NAME
        ),
    );
    let channel = support::connect(server.port()).await;

    let refused = wake(&channel, support::HOST_NAME).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("is this machine"), "{refused:?}");
    assert_ne!(
        listed_wake(&channel, "tower").await,
        pb::RemoteHostWake::Unconfigured,
        "the hosts' wake targets stay"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_on_the_hosts_home_network_sends_its_wake_packet_there_and_one_elsewhere_refuses() {
    let Some(mut lab) = NetworkLab::enter(
        "wake::a_box_on_the_hosts_home_network_sends_its_wake_packet_there_and_one_elsewhere_refuses",
    ) else {
        return;
    };
    let home_box = lab.add_box("laptop");
    let away_box = lab.add_box("desktop");
    let hub = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 9)).await.unwrap();
    let home_gateway = home_box.hub_hardware_address().to_owned();

    let home_root = tempfile::tempdir().unwrap();
    let home_server = start_server(
        Some(&home_box),
        home_root.path(),
        "laptop",
        &wake_line(&home_gateway),
    );
    let _home_forward = home_box.forward_to_loopback(home_server.port());
    let home = support::connect_at(home_box.socket_address(home_server.port())).await;
    assert_eq!(listed_wake(&home, "tower").await, pb::RemoteHostWake::Ready);

    let interface = wake(&home, "tower").await.unwrap();

    assert_eq!(interface, home_box.device_name());
    let mut received = [0; 256];
    for copy in 0..WAKE_PACKET_COPIES {
        let arrived = timeout(Duration::from_secs(5), hub.recv_from(&mut received)).await;
        assert!(
            arrived.is_ok(),
            "copy {copy} of the wake packet did not arrive"
        );
        let (length, source) = arrived.unwrap().unwrap();
        assert_eq!(received[..length], magic_packet()[..], "copy {copy}");
        assert_eq!(source.ip(), std::net::IpAddr::V4(home_box.address()));
    }

    let away_root = tempfile::tempdir().unwrap();
    let away_server = start_server(
        Some(&away_box),
        away_root.path(),
        "desktop",
        &wake_line(&home_gateway),
    );
    let _away_forward = away_box.forward_to_loopback(away_server.port());
    let away = support::connect_at(away_box.socket_address(away_server.port())).await;
    assert_eq!(
        listed_wake(&away, "tower").await,
        pb::RemoteHostWake::OtherNetwork
    );

    let refused = wake(&away, "tower").await.unwrap_err();

    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!(reason(&refused), ErrorReason::WakeOtherNetwork);
    assert!(
        timeout(SILENCE_WAIT, hub.recv_from(&mut received))
            .await
            .is_err(),
        "a box on another network sent the wake packet"
    );
}

/// Frames to the wake packet's port as they reach the hub, with the hub's device each arrived on.
struct HubCapture(OwnedFd);

/// A UDP datagram in an Ethernet frame without IPv4 options: where its headers end.
const ETHERNET_HEADER_BYTES: usize = 14;
const UDP_PAYLOAD_OFFSET: usize = ETHERNET_HEADER_BYTES + 20 + 8;

impl HubCapture {
    fn start() -> Self {
        let socket = nix::sys::socket::socket(
            AddressFamily::Packet,
            SockType::Raw,
            SockFlag::SOCK_CLOEXEC,
            SockProtocol::EthAll,
        )
        .unwrap();
        nix::sys::socket::setsockopt(
            &socket,
            nix::sys::socket::sockopt::ReceiveTimeout,
            &TimeVal::milliseconds(100),
        )
        .unwrap();
        Self(socket)
    }

    /// The hub's device and the Ethernet source of the next frame that carries `payload` into the
    /// hub, within a bounded time.
    fn next_carrying(&self, payload: &[u8]) -> Option<(String, String)> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut frame = [0; 2048];
        while Instant::now() < deadline {
            let Ok((length, Some(link))) =
                nix::sys::socket::recvfrom::<LinkAddr>(self.0.as_raw_fd(), &mut frame)
            else {
                continue;
            };
            if frame[..length].get(UDP_PAYLOAD_OFFSET..) != Some(payload) {
                continue;
            }
            let device = nix::net::if_::if_indextoname(link.ifindex().try_into().unwrap())
                .unwrap()
                .into_string()
                .unwrap();
            let source = frame[6..12]
                .iter()
                .map(|octet| format!("{octet:02x}"))
                .collect::<Vec<_>>()
                .join(":");
            return Some((device, source));
        }
        None
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_packet_leaves_on_the_named_card_when_broadcasts_prefer_the_other() {
    let Some(mut lab) = NetworkLab::enter(
        "wake::a_wake_packet_leaves_on_the_named_card_when_broadcasts_prefer_the_other",
    ) else {
        return;
    };
    let lab_box = lab.add_box("laptop");
    let second_card = lab_box.add_second_card();
    let capture = HubCapture::start();

    let unpinned = b"a broadcast from the first card's address";
    let broadcast = SocketAddrV4::new(lab_box.broadcast_address(), 9);
    lab_box.run(|| {
        let socket = std::net::UdpSocket::bind((lab_box.address(), 0)).unwrap();
        socket.set_broadcast(true).unwrap();
        socket.send_to(unpinned, broadcast).unwrap();
    });
    let (device, _) = capture.next_carrying(unpinned).unwrap();
    assert_eq!(
        device,
        second_card.hub_device_name(),
        "the kernel sends broadcasts from the first card's address on the second card"
    );

    let root = tempfile::tempdir().unwrap();
    let server = start_server(
        Some(&lab_box),
        root.path(),
        "laptop",
        &wake_line(lab_box.hub_hardware_address()),
    );
    let _forward = lab_box.forward_to_loopback(server.port());
    let channel = support::connect_at(lab_box.socket_address(server.port())).await;

    let interface = wake(&channel, "tower").await.unwrap();

    assert_eq!(interface, lab_box.device_name());
    for copy in 0..WAKE_PACKET_COPIES {
        let (device, source) = capture.next_carrying(&magic_packet()).unwrap();
        assert_eq!(device, lab_box.hub_device_name(), "copy {copy}");
        assert_eq!(source, lab_box.hardware_address(), "copy {copy}");
    }
}
