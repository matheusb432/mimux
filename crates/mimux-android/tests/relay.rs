//! The wake relay at its HTTP boundary on Linux: a relay on the loopback address in front of a
//! watch whose networks, looks, and packets are stand-ins, asked over plain TCP as a browser
//! would.

use std::{
    fmt::Write as _,
    io::{Read as _, Write as _},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    thread,
    time::Duration,
};

use anyhow::Context as _;
use mimux_android::{RelayStatus, WAKE_REQUESTS_MAX};
use mimux_application::wake_on_lan::send_wake_packet::WAKE_PACKET_COPIES;
use mimux_models::{
    NetworkInterfaceName,
    wake_on_lan::{MagicPacket, WakePacketRoute},
};

use crate::support::relay_fixture::{
    ADDRESS_CHECK_INTERVAL, CAFE_GATEWAY, HOME_GATEWAY, RelayFixture, settle,
};

const IO_TIMEOUT: Duration = Duration::from_secs(10);

struct Answer {
    status: u16,
    headers: String,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// Sends one request with `Host` set to `address` unless `headers` names another, and reads the
/// answer to its end.
fn request(
    address: SocketAddrV4,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> anyhow::Result<Answer> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: 0\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        write!(head, "Host: {address}\r\n")?;
    }
    for (name, value) in headers {
        write!(head, "{name}: {value}\r\n")?;
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .context("the answer has no end to its head")?;
    let (status_line, headers) = head.split_once("\r\n").unwrap_or((head, ""));
    Ok(Answer {
        status: status_line
            .split(' ')
            .nth(1)
            .context("the answer has no status")?
            .parse()?,
        headers: headers.to_owned(),
        body: body.to_owned(),
    })
}

fn get(address: SocketAddrV4, path: &str, headers: &[(&str, &str)]) -> anyhow::Result<Answer> {
    request(address, "GET", path, headers)
}

/// A wake as the page sends it: a POST from the page's own origin.
fn wake(address: SocketAddrV4, name: &str) -> anyhow::Result<Answer> {
    let origin = format!("http://{address}");
    request(
        address,
        "POST",
        &format!("/computers/{name}/wake"),
        &[("Origin", &origin), ("Accept-Language", "en")],
    )
}

/// The page's cards once they contain `text`, in the language `accept_language` asks for.
fn cards_once_they_show(
    fixture: &RelayFixture,
    text: &str,
    accept_language: &str,
) -> anyhow::Result<String> {
    let address = fixture.listening()?;
    let mut last = String::new();
    settle(|| {
        last = match get(
            address,
            "/computers",
            &[("Accept-Language", accept_language)],
        ) {
            Ok(answer) => answer.body,
            Err(error) => error.to_string(),
        };
        last.contains(text).then(|| last.clone())
    })
    .with_context(|| format!("the cards never showed {text:?}; last:\n{last}"))
}

#[test]
fn the_page_shows_each_computers_state_in_the_browsers_language_and_loads_nothing_from_elsewhere() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();

    let english = cards_once_they_show(&fixture, "Asleep or off", "en-US,en;q=0.9").unwrap();
    assert!(english.contains("Wake tower"), "{english}");
    assert!(english.contains("Awake"), "{english}");
    let portuguese =
        cards_once_they_show(&fixture, "Em suspensão ou desligado", "pt-BR,pt;q=0.9").unwrap();
    assert!(portuguese.contains("Acordar tower"), "{portuguese}");

    let page = get(address, "/", &[("Accept-Language", "pt-BR")]).unwrap();
    assert_eq!(page.status, 200);
    assert!(page.body.contains(r#"<html lang="pt-BR">"#));
    assert!(page.body.contains("Acordar tower"));
    for reference in ["src=\"http", "href=\"http", "url(http", "@import"] {
        assert!(
            !page.body.contains(reference),
            "the page loads {reference}…"
        );
    }
    assert!(
        page.header("Content-Security-Policy")
            .is_some_and(|policy| policy.starts_with("default-src 'none'")),
        "{}",
        page.headers
    );
    let font = get(address, "/fonts/inter-600.otf", &[]).unwrap();
    assert_eq!(
        (font.status, font.header("Content-Type")),
        (200, Some("font/otf"))
    );
}

#[test]
fn a_wake_from_the_pages_origin_sends_one_burst_and_shows_the_computer_waking() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    cards_once_they_show(&fixture, "Asleep or off", "en").unwrap();

    let answer = wake(address, "tower").unwrap();
    assert_eq!(answer.status, 202, "{}", answer.body);
    let sent = settle(|| {
        let sent = fixture.sent();
        (sent.len() == WAKE_PACKET_COPIES).then_some(sent)
    })
    .with_context(|| format!("sent {:?}", fixture.sent()))
    .unwrap();
    for (packet, route) in sent {
        assert_eq!(
            packet,
            MagicPacket::from_mac("02:00:00:00:00:0a".parse().unwrap())
        );
        assert_eq!(
            route,
            WakePacketRoute::to_broadcast(
                NetworkInterfaceName::try_new("wlan0".to_owned()).unwrap(),
                Ipv4Addr::new(192, 168, 1, 20),
                Ipv4Addr::new(192, 168, 1, 255)
            )
        );
    }
    cards_once_they_show(&fixture, "Waking tower… usually about 30 s", "en").unwrap();

    let again = wake(address, "tower").unwrap();
    assert_eq!(
        (again.status, again.body.as_str()),
        (409, "tower is not asleep, so the phone sent nothing.")
    );
    assert_eq!(wake(address, "rig").unwrap().status, 404);
    assert_eq!(
        fixture.sent().len(),
        WAKE_PACKET_COPIES,
        "a second wake went out"
    );
}

#[test]
fn a_wake_from_another_origin_or_addressed_to_another_host_is_refused_and_sends_nothing() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    cards_once_they_show(&fixture, "Asleep or off", "en").unwrap();
    let path = "/computers/tower/wake";

    for origin in [Some("http://evil.example"), Some("null"), None] {
        let headers = origin
            .map(|origin| ("Origin", origin))
            .into_iter()
            .collect::<Vec<_>>();
        let answer = request(address, "POST", path, &headers).unwrap();
        assert_eq!(answer.status, 403, "{origin:?}: {}", answer.body);
    }
    let rebound = format!("evil.example:{}", address.port());
    let rebound_origin = format!("http://{rebound}");
    for (method, target) in [("GET", "/"), ("POST", path)] {
        let answer = request(
            address,
            method,
            target,
            &[("Host", &rebound), ("Origin", &rebound_origin)],
        )
        .unwrap();
        assert_eq!(
            (answer.status, answer.body.as_str()),
            (403, "Open this page at the phone's tailnet address."),
            "{method}"
        );
    }
    thread::sleep(ADDRESS_CHECK_INTERVAL);
    assert_eq!(fixture.sent(), []);
}

#[test]
fn off_the_home_network_a_wake_is_refused_and_repeated_wakes_stop_at_the_limit() {
    let fixture = RelayFixture::start().unwrap();
    let address = fixture.listening().unwrap();
    fixture.set_gateway(CAFE_GATEWAY).unwrap();
    let cards = cards_once_they_show(&fixture, "The phone is not on the home Wi-Fi", "en").unwrap();
    assert!(cards.contains(r#"data-wake="tower" disabled"#), "{cards}");

    for _ in 0..WAKE_REQUESTS_MAX {
        let answer = wake(address, "tower").unwrap();
        assert_eq!(
            (answer.status, answer.body.as_str()),
            (
                409,
                "The phone is not on the home Wi-Fi, so it sent nothing."
            )
        );
    }
    let limited = wake(address, "tower").unwrap();
    assert_eq!(limited.status, 429, "{}", limited.body);
    let retry_after = limited
        .header("Retry-After")
        .and_then(|seconds| seconds.parse::<u64>().ok());
    assert!(
        retry_after.is_some_and(|seconds| (1..=60).contains(&seconds)),
        "{retry_after:?}"
    );

    fixture.set_gateway(HOME_GATEWAY).unwrap();
    assert_eq!(
        wake(address, "tower").unwrap().status,
        429,
        "the limit holds on the home network too"
    );
    assert_eq!(fixture.sent(), []);
}

#[test]
fn without_an_address_the_relay_listens_on_nothing_and_listens_once_one_appears() {
    let fixture = RelayFixture::start_with_address(None).unwrap();
    fixture.settle_on(RelayStatus::NoTailnetAddress).unwrap();

    fixture.set_listen_address(Some(Ipv4Addr::LOCALHOST));
    let address = fixture.listening().unwrap();
    assert_eq!(get(address, "/", &[]).unwrap().status, 200);

    fixture.set_listen_address(None);
    fixture.settle_on(RelayStatus::NoTailnetAddress).unwrap();
    assert!(
        TcpStream::connect_timeout(&address.into(), IO_TIMEOUT).is_err(),
        "the relay still listens at {address} after the address went"
    );
}

#[test]
fn a_list_written_while_the_page_is_open_shows_there_within_seconds() {
    let fixture = RelayFixture::start().unwrap();
    cards_once_they_show(&fixture, "Wake tower", "en").unwrap();

    fixture
        .write_computer_list(
            r#"
[[computers]]
name = "desk"
mac = "02:00:00:00:00:0c"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["desk.test"]
"#,
        )
        .unwrap();

    let cards = cards_once_they_show(&fixture, "desk", "en").unwrap();
    assert!(!cards.contains("tower"), "{cards}");
}
