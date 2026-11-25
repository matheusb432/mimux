use std::{
    fs,
    io::{BufRead as _, Read as _, Write as _},
    net::{Shutdown, TcpListener, TcpStream},
    path::Path,
    thread::JoinHandle,
};

use mimux_models::phone_card::{PhoneCardCounts, PhoneCardKeyProblem};
use serde_json::{Value, json};

use super::*;

const KEY: &str = "hlk_stand-in";

struct Request {
    line: String,
    head: String,
    body: String,
}

impl Request {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

/// Answers one request per reply, in order.
struct StandIn {
    publisher: PushWard,
    worker: JoinHandle<Vec<Request>>,
    _directory: tempfile::TempDir,
}

impl StandIn {
    fn new(replies: Vec<String>) -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            replies
                .into_iter()
                .map(|reply| {
                    let (mut stream, _) = server.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(2)))
                        .unwrap();
                    let request = read_request(&mut stream);
                    // A client that stops reading early resets the connection under the reply.
                    let _ = stream.write_all(reply.as_bytes());
                    let _ = stream.shutdown(Shutdown::Write);
                    request
                })
                .collect()
        });
        let directory = tempfile::tempdir().unwrap();
        let key_path = directory.path().join("key");
        write_key(&key_path, &format!(" {KEY}\n"), 0o600);
        Self {
            publisher: publisher(&format!("http://{address}"), &key_path),
            worker,
            _directory: directory,
        }
    }

    fn requests(self) -> Vec<Request> {
        self.worker.join().unwrap()
    }
}

fn publisher(base_url: &str, key_path: &Path) -> PushWard {
    PushWard::at(
        base_url.to_owned(),
        key_path.to_owned(),
        Duration::from_millis(1),
        reqwest::Client::builder().no_proxy(),
    )
    .unwrap()
}

fn write_key(path: &Path, contents: &str, mode: u32) {
    fs::write(path, contents).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = mode;
}

fn read_request(stream: &mut TcpStream) -> Request {
    let mut reader = std::io::BufReader::new(stream);
    let mut head = String::new();
    while reader.read_line(&mut head).unwrap() > 0 && !head.ends_with("\r\n\r\n") {}
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length: "))
        .map_or(0, |length| length.parse::<usize>().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    Request {
        line: head.lines().next().unwrap().to_owned(),
        body: String::from_utf8(body).unwrap(),
        head,
    }
}

fn reply(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn attempts(count: u32) -> PhoneCardAttempts {
    PhoneCardAttempts::from_affordable(count).unwrap()
}

fn card(to_review: u32, waiting: u32, failed: u32) -> PhoneCard {
    PhoneCard::new(PhoneCardCounts {
        to_review,
        waiting,
        failed,
    })
}

/// The failure of an update answered with `replies`, and the calls it made.
async fn update_failure(replies: Vec<String>) -> (PhoneCardFailure, u32) {
    let server = StandIn::new(replies);
    let error = server
        .publisher
        .update(&card(1, 0, 0), attempts(3))
        .await
        .unwrap_err();
    server.requests();
    (error.failure, error.calls.get())
}

#[tokio::test]
async fn a_start_creates_the_activity_and_patches_it_on_as_updates_and_the_end_do() {
    let server = StandIn::new(vec![
        reply("201 Created", "", "{}"),
        reply("200 OK", "", "{}"),
        reply("200 OK", "", "{}"),
        reply("200 OK", "", "{}"),
    ]);
    let publisher = &server.publisher;
    let started = publisher.start(&card(4, 0, 0), attempts(3)).await;
    assert_eq!(started.unwrap().get(), 2);
    let updated = publisher.update(&card(4, 1, 2), attempts(3)).await;
    assert_eq!(updated.unwrap().get(), 1);
    let ended = publisher.end(attempts(3)).await;
    assert_eq!(ended.unwrap().get(), 1);

    let requests = server.requests();
    for request in &requests {
        assert!(
            request
                .head
                .contains(&format!("authorization: Bearer {KEY}\r\n"))
        );
        assert!(request.head.contains("content-type: application/json\r\n"));
    }
    let sent: Vec<_> = requests
        .iter()
        .map(|request| (request.line.as_str(), request.json()))
        .collect();
    let patch = "PATCH /activities/mimux-agents HTTP/1.1";
    assert_eq!(
        sent,
        [
            (
                "POST /activities HTTP/1.1",
                json!({
                    "slug": "mimux-agents",
                    "name": "Agents",
                    "stale_ttl": 7800,
                    "dismissal_ttl": 0,
                })
            ),
            (
                patch,
                json!({
                    "state": "ongoing",
                    "content": {
                        "template": "board",
                        "accent_color": "teal",
                        "tiles": [
                            {"label": "To review", "value": "4"},
                            {"label": "Waiting", "value": "0"},
                            {"label": "Failed", "value": "0"},
                        ],
                    },
                })
            ),
            (
                patch,
                json!({
                    "state": "ongoing",
                    "content": {
                        "template": "board",
                        "accent_color": "orange",
                        "tiles": [
                            {"label": "Waiting", "value": "1"},
                            {"label": "Failed", "value": "2"},
                            {"label": "To review", "value": "4"},
                        ],
                    },
                })
            ),
            (patch, json!({"state": "ended"})),
        ]
    );
}

#[tokio::test]
async fn usage_reads_the_accounts_updates_and_an_uncapped_plan() {
    let server = StandIn::new(vec![reply(
        "200 OK",
        "",
        r#"{"live_activity_updates_used":12,"live_activity_updates_limit":250,"quota_resets_at":"2026-12-01T00:00:00Z"}"#,
    )]);
    assert_eq!(
        server.publisher.usage().await.unwrap(),
        PhoneCardBudget::Limited {
            left: 238,
            resets_at: parse_time("2026-12-01T00:00:00Z"),
        }
    );
    let [request] = server.requests().try_into().ok().unwrap();
    assert_eq!(request.line, "GET /auth/me HTTP/1.1");
    assert!(
        request
            .head
            .contains(&format!("authorization: Bearer {KEY}\r\n"))
    );

    let server = StandIn::new(vec![reply(
        "200 OK",
        "",
        r#"{"live_activity_updates_used":900}"#,
    )]);
    assert_eq!(
        server.publisher.usage().await.unwrap(),
        PhoneCardBudget::Unlimited
    );
    server.requests();
}

#[tokio::test]
async fn refusals_stay_distinct_and_are_not_sent_again() {
    for (status, failure) in [
        ("401 Unauthorized", PhoneCardFailure::KeyRefused),
        ("403 Forbidden", PhoneCardFailure::KeyRefused),
        ("404 Not Found", PhoneCardFailure::CardGone),
        ("409 Conflict", PhoneCardFailure::CardLimit),
        ("422 Unprocessable Entity", PhoneCardFailure::Rejected),
    ] {
        assert_eq!(
            update_failure(vec![reply(status, "", "")]).await,
            (failure, 1),
            "{status}"
        );
    }
}

#[tokio::test]
async fn ending_a_card_that_is_gone_succeeds() {
    let server = StandIn::new(vec![reply("404 Not Found", "", "")]);
    assert_eq!(server.publisher.end(attempts(3)).await.unwrap().get(), 1);
    server.requests();
}

#[tokio::test]
async fn a_rate_limit_and_a_spent_quota_are_told_apart_and_not_sent_again() {
    assert_eq!(
        update_failure(vec![reply(
            "429 Too Many Requests",
            "Retry-After: 60\r\n",
            r#"{"code":"rate_limit.exceeded"}"#,
        )])
        .await,
        (
            PhoneCardFailure::RateLimited {
                retry_after: Some(Duration::from_mins(1))
            },
            1
        )
    );
    assert_eq!(
        update_failure(vec![reply(
            "429 Too Many Requests",
            "Retry-After: 500000\r\n",
            r#"{"code":"quota.exceeded","kind":"live_activity_updates","reset_at":"2026-12-01T00:00:00Z"}"#,
        )])
        .await,
        (
            PhoneCardFailure::QuotaSpent {
                resets_at: parse_time("2026-12-01T00:00:00Z")
            },
            1
        )
    );
    let oversized = "x".repeat(RESPONSE_BYTES_MAX + 1);
    assert_eq!(
        update_failure(vec![reply(
            "429 Too Many Requests",
            "Retry-After: 60\r\n",
            &oversized
        )])
        .await,
        (
            PhoneCardFailure::RateLimited {
                retry_after: Some(Duration::from_mins(1))
            },
            1
        )
    );
}

#[tokio::test]
async fn a_server_error_is_sent_again_until_it_passes_or_the_attempts_run_out() {
    let error = || reply("503 Service Unavailable", "", "");
    let server = StandIn::new(vec![error(), error(), reply("200 OK", "", "{}")]);
    let calls = server.publisher.update(&card(1, 0, 0), attempts(3)).await;
    assert_eq!(calls.unwrap().get(), 3);
    assert_eq!(server.requests().len(), 3);

    assert_eq!(
        update_failure(vec![error(), error(), error()]).await,
        (PhoneCardFailure::Unavailable, 3)
    );

    let server = StandIn::new(vec![error()]);
    let failure = server
        .publisher
        .update(&card(1, 0, 0), attempts(1))
        .await
        .unwrap_err();
    assert_eq!(
        (failure.failure, failure.calls.get()),
        (PhoneCardFailure::Unavailable, 1)
    );
    server.requests();
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let redirect = || {
        reply(
            "307 Temporary Redirect",
            "Location: http://127.0.0.1:1/elsewhere\r\n",
            "",
        )
    };
    assert_eq!(
        update_failure(vec![redirect(), redirect(), redirect()]).await,
        (PhoneCardFailure::Unavailable, 3)
    );
}

#[tokio::test]
async fn an_oversized_account_is_refused() {
    let oversized = format!(r#"{{"pad":"{}"}}"#, "x".repeat(RESPONSE_BYTES_MAX));
    let server = StandIn::new(vec![reply("200 OK", "", &oversized)]);
    let error = server.publisher.usage().await.unwrap_err();
    assert_eq!(error.failure, PhoneCardFailure::Unavailable);
    server.requests();
}

#[tokio::test]
async fn an_account_without_readable_numbers_is_not_taken_as_uncapped() {
    for body in [
        "not JSON",
        "{}",
        r#"{"live_activity_updates_limit":250}"#,
        r#"{"live_activity_updates_used":null}"#,
        r#"{"live_activity_updates_used":"12","live_activity_updates_limit":250}"#,
        r#"{"live_activity_updates_used":12,"live_activity_updates_limit":null}"#,
        r#"{"live_activity_updates_used":12,"live_activity_updates_limit":"250"}"#,
        r#"{"live_activity_updates_used":12,"live_activity_updates_limit":-1}"#,
    ] {
        let server = StandIn::new(vec![reply("200 OK", "", body)]);
        let error = server.publisher.usage().await.unwrap_err();
        assert_eq!(error.failure, PhoneCardFailure::AccountUnreadable, "{body}");
        server.requests();
    }
}

#[tokio::test]
async fn a_failed_start_tells_whether_the_phone_may_show_it() {
    let created = || reply("201 Created", "", "{}");
    let error = || reply("503 Service Unavailable", "", "");
    let limited = || reply("429 Too Many Requests", "Retry-After: 60\r\n", "{}");
    let conflict = || reply("409 Conflict", "", r#"{"code":"activity.limit_exceeded"}"#);
    let rate_limit = PhoneCardFailure::RateLimited {
        retry_after: Some(Duration::from_mins(1)),
    };
    for (replies, failure, may_have_applied) in [
        (vec![conflict()], PhoneCardFailure::CardLimit, false),
        (
            vec![error(), error(), error()],
            PhoneCardFailure::Unavailable,
            false,
        ),
        (vec![error(), created(), limited()], rate_limit, false),
        (vec![created(), error(), limited()], rate_limit, true),
        (
            vec![created(), error(), error(), error()],
            PhoneCardFailure::Unavailable,
            true,
        ),
    ] {
        let calls = u32::try_from(replies.len()).unwrap();
        let server = StandIn::new(replies);
        let error = server
            .publisher
            .start(&card(1, 0, 0), attempts(3))
            .await
            .unwrap_err();
        server.requests();
        assert_eq!(
            (error.failure, error.calls.get(), error.may_have_applied),
            (failure, calls, may_have_applied)
        );
    }
}

#[tokio::test]
async fn an_unreachable_service_counts_no_call() {
    let directory = tempfile::tempdir().unwrap();
    let key_path = directory.path().join("key");
    write_key(&key_path, KEY, 0o600);
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let error = publisher(&format!("http://{address}"), &key_path)
        .update(&card(1, 0, 0), attempts(3))
        .await
        .unwrap_err();
    assert_eq!(
        (error.failure, error.calls.get()),
        (PhoneCardFailure::Offline, 0)
    );
}

#[tokio::test]
async fn an_unusable_key_file_is_refused_before_any_request() {
    let directory = tempfile::tempdir().unwrap();
    let key_path = directory.path().join("key");
    let publisher = publisher("http://127.0.0.1:1", &key_path);
    let problem = async || {
        let error = publisher.usage().await.unwrap_err();
        assert!(!format!("{error}").contains(KEY));
        error.failure
    };

    assert!(!publisher.is_configured().await);
    assert_eq!(
        problem().await,
        PhoneCardFailure::Key(PhoneCardKeyProblem::Missing)
    );

    for (contents, expected) in [
        (" \n", PhoneCardKeyProblem::Empty),
        ("hlk_one two", PhoneCardKeyProblem::Malformed),
        ("hlk_\u{e9}", PhoneCardKeyProblem::Malformed),
        ("x".repeat(2000).as_str(), PhoneCardKeyProblem::TooLarge),
    ] {
        write_key(&key_path, contents, 0o600);
        assert_eq!(problem().await, PhoneCardFailure::Key(expected));
    }
    assert!(publisher.is_configured().await);

    fs::remove_file(&key_path).unwrap();
    fs::create_dir(&key_path).unwrap();
    assert_eq!(
        problem().await,
        PhoneCardFailure::Key(PhoneCardKeyProblem::Unreadable)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_key_file_others_can_read_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let key_path = directory.path().join("key");
    let publisher = publisher("http://127.0.0.1:1", &key_path);
    for mode in [0o644, 0o640, 0o604] {
        write_key(&key_path, KEY, mode);
        assert_eq!(
            publisher.usage().await.unwrap_err().failure,
            PhoneCardFailure::Key(PhoneCardKeyProblem::ReadableByOthers)
        );
    }
}

#[tokio::test]
async fn a_replaced_key_is_read_on_the_next_request() {
    let server = StandIn::new(vec![
        reply("401 Unauthorized", "", ""),
        reply("200 OK", "", "{}"),
    ]);
    let key_path = server.publisher.key_path.clone();
    server
        .publisher
        .update(&card(1, 0, 0), attempts(3))
        .await
        .unwrap_err();
    write_key(&key_path, "hlk_rotated", 0o600);
    server
        .publisher
        .update(&card(1, 0, 0), attempts(3))
        .await
        .unwrap();
    assert!(
        server.requests()[1]
            .head
            .contains("authorization: Bearer hlk_rotated\r\n")
    );
}
