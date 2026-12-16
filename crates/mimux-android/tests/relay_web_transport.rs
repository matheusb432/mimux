//! The wake relay's WebTransport listener on Linux: a relay on the loopback address in front of a
//! watch whose networks, looks, and packets are stand-ins, reached by a native WebTransport client
//! that pins the hashes the relay lists over HTTP, as a page does.

use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, bail, ensure};
use bytes::BytesMut;
use mimux_android::{PageOriginRule, SESSIONS_MAX, WAKE_REQUESTS_MAX};
use mimux_application::wake_on_lan::send_wake_packet::WAKE_PACKET_COPIES;
use mimux_models::{
    connections::{
        ConnectionOrigin,
        wake_relay::{WakeRelayCertificate, WakeRelayCertificates},
    },
    phone_computer_list::{PhoneComputerKind, PhoneComputerName},
    phone_relay::{
        PHONE_RELAY_CERTIFICATES_PATH, PHONE_RELAY_PROTOCOL, PHONE_RELAY_SESSION_PATH,
        PhoneComputerState, PhoneNetwork, PhoneRelayCertificates, PhoneRelayClientFrame,
        PhoneRelayServerFrame, PhoneRelayState, PhoneWakeOutcome,
    },
};
use mimux_wire::{
    phone_relay::{
        PHONE_RELAY_FRAME_BYTES_MAX, phone_relay_certificates_from_json,
        phone_relay_client_frame_to_json, phone_relay_server_frame_from_json,
    },
    streaming::{decode_frame, encode_frame},
};
use wtransport::{
    ClientConfig, Connection, Endpoint, RecvStream, SendStream,
    endpoint::{ConnectOptions, endpoint_side::Client},
    error::ConnectingError,
    tls::Sha256Digest,
};

use crate::support::{
    http_request::{get, request},
    relay_fixture::{CAFE_GATEWAY, RelayFixture},
};

/// A Tailscale page named in the fixture's computer list.
const TAILNET_PAGE: &str = "https://desk.tail1234.ts.net";
const STEP_TIMEOUT: Duration = Duration::from_secs(10);
const READ_INTERVAL: Duration = Duration::from_millis(100);
const DAY: Duration = Duration::from_hours(24);
const WEEK: Duration = Duration::from_hours(7 * 24);

/// A page's session with the relay.
struct PageSession {
    connection: Connection,
    _endpoint: Endpoint<Client>,
}

/// One stream of a page's session.
struct PageStream {
    send: SendStream,
    receive: RecvStream,
    received: BytesMut,
}

/// The certificates the relay lists over HTTP.
fn listed_certificates(address: SocketAddrV4) -> anyhow::Result<PhoneRelayCertificates> {
    let answer = get(address, PHONE_RELAY_CERTIFICATES_PATH, &[])?;
    ensure!(answer.status == 200, "{}: {}", answer.status, answer.body);
    ensure!(
        answer.header("Content-Type") == Some("application/json"),
        "{}",
        answer.headers
    );
    Ok(phone_relay_certificates_from_json(answer.body.as_bytes())?)
}

impl PageSession {
    /// Opens a session at `path` from `origin`, pinning the certificates of `listed` valid now,
    /// as a page does.
    async fn open(
        address: SocketAddrV4,
        listed: &PhoneRelayCertificates,
        origin: Option<&str>,
        path: &str,
    ) -> anyhow::Result<Result<Self, ConnectingError>> {
        let now = jiff::Timestamp::now();
        let hashes = listed
            .certificates
            .valid_at(now)
            .map(|certificate| Sha256Digest::new(*certificate.sha256().as_bytes()))
            .collect::<Vec<_>>();
        ensure!(!hashes.is_empty(), "no certificate is valid now");
        let endpoint = Endpoint::client(
            ClientConfig::builder()
                .with_bind_default()
                .with_server_certificate_hashes(hashes)
                .build(),
        )?;
        let mut options = ConnectOptions::builder(format!("https://{address}{path}"));
        if let Some(origin) = origin {
            options = options.add_header("origin", origin);
        }
        let connected = tokio::time::timeout(STEP_TIMEOUT, endpoint.connect(options.build()))
            .await
            .context("the session did not open in time")?;
        Ok(connected.map(|connection| Self {
            connection,
            _endpoint: endpoint,
        }))
    }

    /// A session from [`TAILNET_PAGE`] at the relay's path.
    async fn from_tailnet_page(address: SocketAddrV4) -> anyhow::Result<Self> {
        let listed = listed_certificates(address)?;
        Ok(Self::open(
            address,
            &listed,
            Some(TAILNET_PAGE),
            PHONE_RELAY_SESSION_PATH,
        )
        .await??)
    }

    async fn stream(&self) -> anyhow::Result<PageStream> {
        let (send, receive) = self.connection.open_bi().await?.await?;
        Ok(PageStream {
            send,
            receive,
            received: BytesMut::new(),
        })
    }

    /// A watch stream past its hello and the certificates and state that answer it.
    async fn watch(&self) -> anyhow::Result<(PageStream, PhoneRelayCertificates, PhoneRelayState)> {
        let mut stream = self.stream().await?;
        stream
            .send(&PhoneRelayClientFrame::Hello {
                protocol: PHONE_RELAY_PROTOCOL,
            })
            .await?;
        let Some(PhoneRelayServerFrame::Certificates(certificates)) = stream.next().await? else {
            bail!("the relay did not answer the hello with its certificates");
        };
        let Some(PhoneRelayServerFrame::State(state)) = stream.next().await? else {
            bail!("the relay did not follow its certificates with its state");
        };
        Ok((stream, certificates, state))
    }

    /// Asks the relay to wake `computer` on a stream of its own.
    async fn wake(&self, computer: &str) -> anyhow::Result<PhoneWakeOutcome> {
        let mut stream = self.stream().await?;
        stream
            .send(&PhoneRelayClientFrame::Wake {
                computer: PhoneComputerName::new(computer).context("a blank name")?,
            })
            .await?;
        let Some(PhoneRelayServerFrame::WakeOutcome(outcome)) = stream.next().await? else {
            bail!("the relay did not answer the wake with its outcome");
        };
        ensure!(stream.next().await?.is_none(), "the wake stream went on");
        Ok(outcome)
    }
}

impl PageStream {
    async fn send(&mut self, frame: &PhoneRelayClientFrame) -> anyhow::Result<()> {
        let mut framed = BytesMut::new();
        encode_frame(
            &phone_relay_client_frame_to_json(frame)?,
            &mut framed,
            PHONE_RELAY_FRAME_BYTES_MAX,
        )?;
        self.send.write_all(&framed).await?;
        Ok(())
    }

    /// The relay's next frame, or `None` once it finished the stream.
    async fn next(&mut self) -> anyhow::Result<Option<PhoneRelayServerFrame>> {
        tokio::time::timeout(STEP_TIMEOUT, self.next_frame())
            .await
            .context("the relay sent nothing in time")?
    }

    async fn next_frame(&mut self) -> anyhow::Result<Option<PhoneRelayServerFrame>> {
        let mut chunk = [0_u8; 4096];
        loop {
            if let Some(frame) = decode_frame(&mut self.received, PHONE_RELAY_FRAME_BYTES_MAX)? {
                return Ok(Some(phone_relay_server_frame_from_json(&frame)?));
            }
            let Some(read) = self.receive.read(&mut chunk).await? else {
                ensure!(self.received.is_empty(), "the stream ended inside a frame");
                return Ok(None);
            };
            self.received.extend_from_slice(&chunk[..read]);
        }
    }

    /// The next state frame, past any certificates frame.
    async fn next_state(&mut self) -> anyhow::Result<PhoneRelayState> {
        loop {
            match self.next().await? {
                Some(PhoneRelayServerFrame::Certificates(_)) => {}
                Some(PhoneRelayServerFrame::State(state)) => return Ok(state),
                other => bail!("the relay answered a read with {other:?}"),
            }
        }
    }

    /// Reads until the state satisfies `wanted`.
    async fn read_until(
        &mut self,
        wanted: impl Fn(&PhoneRelayState) -> bool,
    ) -> anyhow::Result<PhoneRelayState> {
        let deadline = tokio::time::Instant::now() + STEP_TIMEOUT;
        loop {
            self.send(&PhoneRelayClientFrame::Read).await?;
            let state = self.next_state().await?;
            if wanted(&state) {
                return Ok(state);
            }
            ensure!(
                tokio::time::Instant::now() < deadline,
                "the state never came; last: {state:?}"
            );
            tokio::time::sleep(READ_INTERVAL).await;
        }
    }
}

fn state_of(state: &PhoneRelayState, computer: &str) -> Option<PhoneComputerState> {
    state
        .computers()
        .iter()
        .find(|listed| listed.name.as_str() == computer)
        .map(|listed| listed.state)
}

/// The certificate the relay serves through the week holding `time`: weeks count from the Unix
/// epoch, and each week's certificate is valid from a day before the week starts.
fn certificate_of_week(
    listed: &PhoneRelayCertificates,
    time: SystemTime,
) -> anyhow::Result<WakeRelayCertificate> {
    let since_epoch = time.duration_since(UNIX_EPOCH)?.as_secs();
    let week_start = UNIX_EPOCH + Duration::from_secs(since_epoch - since_epoch % WEEK.as_secs());
    let not_before = jiff::Timestamp::try_from(week_start - DAY)?;
    listed
        .certificates
        .including_expired()
        .iter()
        .find(|certificate| certificate.not_before() == not_before)
        .copied()
        .with_context(|| format!("the relay lists no certificate from {not_before}"))
}

/// A wake through the relay's page, from the page's own origin.
fn page_wake(address: SocketAddrV4) -> anyhow::Result<u16> {
    let origin = format!("http://{address}");
    Ok(request(
        address,
        "POST",
        "/computers/tower/wake",
        &[("Origin", &origin)],
    )?
    .status)
}

#[tokio::test]
async fn a_page_learns_the_certificates_and_the_state_and_each_read_follows_the_phone() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    let listed = listed_certificates(address).unwrap();
    assert_eq!(listed.listen, address);
    assert!(
        (53..=54).contains(&listed.certificates.including_expired().len()),
        "a year of weeks ahead"
    );

    let session = PageSession::from_tailnet_page(address).await.unwrap();
    let (mut watch, certificates, state) = session.watch().await.unwrap();

    assert_eq!(certificates, listed);
    assert_eq!(state_of(&state, "gus"), Some(PhoneComputerState::Checking));
    let computers = state
        .computers()
        .iter()
        .map(|computer| (computer.name.as_str(), computer.kind))
        .collect::<Vec<_>>();
    assert_eq!(
        computers,
        [
            ("tower", PhoneComputerKind::Desktop),
            ("gus", PhoneComputerKind::Laptop)
        ]
    );
    let looked = watch
        .read_until(|state| {
            state_of(state, "tower") == Some(PhoneComputerState::Asleep)
                && state_of(state, "gus") == Some(PhoneComputerState::Awake)
        })
        .await
        .unwrap();
    assert_eq!(looked.network(), PhoneNetwork::Home);
}

#[tokio::test]
async fn a_wake_stream_sends_one_burst_and_answers_with_what_came_of_it() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    let session = PageSession::from_tailnet_page(address).await.unwrap();
    let (mut watch, ..) = session.watch().await.unwrap();
    watch
        .read_until(|state| state_of(state, "tower") == Some(PhoneComputerState::Asleep))
        .await
        .unwrap();

    assert_eq!(
        session.wake("tower").await.unwrap(),
        PhoneWakeOutcome::Sending
    );
    watch
        .read_until(|state| {
            matches!(
                state_of(state, "tower"),
                Some(PhoneComputerState::Waking { .. })
            )
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + STEP_TIMEOUT;
    while fixture.sent().len() < WAKE_PACKET_COPIES && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(READ_INTERVAL).await;
    }
    assert_eq!(fixture.sent().len(), WAKE_PACKET_COPIES);
    assert_eq!(
        session.wake("tower").await.unwrap(),
        PhoneWakeOutcome::NotAsleep
    );
    assert_eq!(
        session.wake("rig").await.unwrap(),
        PhoneWakeOutcome::NoSuchComputer
    );
    assert_eq!(fixture.sent().len(), WAKE_PACKET_COPIES, "a second burst");
}

#[tokio::test]
async fn wakes_through_the_page_and_through_sessions_share_one_limit() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    fixture.set_gateway(CAFE_GATEWAY).unwrap();
    let session = PageSession::from_tailnet_page(address).await.unwrap();

    for wake in 0..WAKE_REQUESTS_MAX {
        if wake % 2 == 0 {
            assert_eq!(page_wake(address).unwrap(), 409, "page wake {wake}");
        } else {
            assert_eq!(
                session.wake("tower").await.unwrap(),
                PhoneWakeOutcome::Refused,
                "session wake {wake}"
            );
        }
    }

    let limited = session.wake("tower").await.unwrap();
    assert!(
        matches!(
            limited,
            PhoneWakeOutcome::TooMany { retry_after }
                if (Duration::from_secs(1)..=Duration::from_mins(1)).contains(&retry_after)
        ),
        "{limited:?}"
    );
    assert_eq!(page_wake(address).unwrap(), 429);
    assert_eq!(fixture.sent(), []);
}

#[tokio::test]
async fn sessions_from_pages_the_relay_does_not_admit_or_at_another_path_are_refused() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    let listed = listed_certificates(address).unwrap();

    for (origin, path) in [
        (Some("https://evil.example"), PHONE_RELAY_SESSION_PATH),
        (
            Some("http://desk.tail1234.ts.net"),
            PHONE_RELAY_SESSION_PATH,
        ),
        (None, PHONE_RELAY_SESSION_PATH),
        (Some(TAILNET_PAGE), "/streams"),
    ] {
        let opened = PageSession::open(address, &listed, origin, path)
            .await
            .unwrap();
        assert!(
            matches!(opened, Err(ConnectingError::SessionRejected)),
            "{origin:?} at {path}: {:?}",
            opened.as_ref().err()
        );
    }

    let computers = r#"[[computers]]
name = "tower"
mac = "02:00:00:00:00:0a"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["tower.test"]
"#;
    fixture.write_computer_list(computers).unwrap();
    let unlisted = PageSession::open(
        address,
        &listed,
        Some(TAILNET_PAGE),
        PHONE_RELAY_SESSION_PATH,
    )
    .await
    .unwrap();
    assert!(
        matches!(unlisted, Err(ConnectingError::SessionRejected)),
        "an absent page list admits no pages"
    );
    let proxy = "https://desk.example.test:8443";
    fixture
        .write_computer_list(&format!("page_origins = ['{proxy}']\n{computers}"))
        .unwrap();
    let listed_page = PageSession::open(address, &listed, Some(proxy), PHONE_RELAY_SESSION_PATH)
        .await
        .unwrap();
    assert!(listed_page.is_ok(), "{:?}", listed_page.err());
}

#[tokio::test]
async fn a_relay_told_to_admit_a_loopback_page_admits_it_alone() {
    let loopback = "http://127.0.0.1:4173";
    let fixture = RelayFixture::start_with(
        Some(Ipv4Addr::LOCALHOST),
        PageOriginRule::Only(vec![ConnectionOrigin::parse(loopback).unwrap()]),
    )
    .unwrap();
    let address = fixture.listening().unwrap();
    let listed = listed_certificates(address).unwrap();

    let admitted = PageSession::open(address, &listed, Some(loopback), PHONE_RELAY_SESSION_PATH)
        .await
        .unwrap();
    assert!(admitted.is_ok(), "{:?}", admitted.err());
    let refused = PageSession::open(
        address,
        &listed,
        Some(TAILNET_PAGE),
        PHONE_RELAY_SESSION_PATH,
    )
    .await
    .unwrap();
    assert!(matches!(refused, Err(ConnectingError::SessionRejected)));
}

#[tokio::test]
async fn a_page_speaking_another_protocol_hears_the_relays_and_the_stream_ends() {
    let fixture = RelayFixture::start().unwrap();
    let session = PageSession::from_tailnet_page(fixture.listening().unwrap())
        .await
        .unwrap();
    let mut stream = session.stream().await.unwrap();

    stream
        .send(&PhoneRelayClientFrame::Hello {
            protocol: PHONE_RELAY_PROTOCOL + 1,
        })
        .await
        .unwrap();

    assert_eq!(
        stream.next().await.unwrap(),
        Some(PhoneRelayServerFrame::Unsupported {
            protocol: PHONE_RELAY_PROTOCOL
        })
    );
    assert_eq!(stream.next().await.unwrap(), None);
}

#[tokio::test]
async fn certificates_outlive_a_restart_so_hashes_a_page_learned_still_reach_the_relay() {
    let mut fixture = RelayFixture::start().unwrap();
    let listed = listed_certificates(fixture.listening().unwrap()).unwrap();

    fixture.restart().unwrap();
    let address = fixture.listening().unwrap();

    let again = listed_certificates(address).unwrap();
    assert_eq!(again.certificates, listed.certificates);
    let session = PageSession::open(
        address,
        &listed,
        Some(TAILNET_PAGE),
        PHONE_RELAY_SESSION_PATH,
    )
    .await
    .unwrap()
    .unwrap();
    session.watch().await.unwrap();
}

#[tokio::test]
async fn once_the_relays_clock_enters_a_new_week_it_serves_the_certificate_listed_for_it() {
    let fixture = RelayFixture::start_behind(WEEK).unwrap();
    let address = fixture.listening().unwrap();
    let listed = listed_certificates(address).unwrap();
    let this_week = PhoneRelayCertificates {
        listen: listed.listen,
        certificates: WakeRelayCertificates::try_new(vec![
            certificate_of_week(&listed, SystemTime::now()).unwrap(),
        ])
        .unwrap(),
    };

    let a_week_early = PageSession::open(
        address,
        &this_week,
        Some(TAILNET_PAGE),
        PHONE_RELAY_SESSION_PATH,
    )
    .await
    .unwrap();
    assert!(
        a_week_early.is_err(),
        "the relay served this week's certificate while its clock showed last week"
    );

    fixture.set_clock_behind(Duration::ZERO);
    let session = PageSession::open(
        address,
        &this_week,
        Some(TAILNET_PAGE),
        PHONE_RELAY_SESSION_PATH,
    )
    .await
    .unwrap()
    .unwrap();

    let (_, certificates, _) = session.watch().await.unwrap();
    assert_eq!(certificates, listed_certificates(address).unwrap());
    assert_ne!(certificates, listed, "a week on, the listing moved with it");
}

#[tokio::test]
async fn at_the_cap_a_new_session_closes_the_one_quiet_longest() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    let mut sessions = Vec::new();
    for _ in 0..SESSIONS_MAX {
        let session = PageSession::from_tailnet_page(address).await.unwrap();
        let (watch, ..) = session.watch().await.unwrap();
        sessions.push((session, watch));
    }
    for (_, watch) in sessions.iter_mut().skip(1) {
        watch.send(&PhoneRelayClientFrame::Read).await.unwrap();
        watch.next().await.unwrap();
    }

    let newest = PageSession::from_tailnet_page(address).await.unwrap();
    newest.watch().await.unwrap();

    assert!(
        tokio::time::timeout(STEP_TIMEOUT, sessions[0].0.connection.closed())
            .await
            .is_ok(),
        "the quietest session stays open"
    );
    sessions[1]
        .1
        .send(&PhoneRelayClientFrame::Read)
        .await
        .unwrap();
    assert!(
        matches!(
            sessions[1].1.next().await.unwrap(),
            Some(PhoneRelayServerFrame::State(_))
        ),
        "a session that read stays open"
    );
}
