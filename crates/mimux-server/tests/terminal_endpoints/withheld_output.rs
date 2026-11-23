//! A terminal whose viewer withholds its output, as the PWA does for a page in the background,
//! sends nothing while its program keeps drawing, and repaints its current screen on the same
//! stream once shown, under tmux and herdr-core.
#![allow(clippy::panic, reason = "unexpected frames fail the test")]

use std::time::Duration;

use mimux_wire::{
    pb::{
        StartScratchTerminalSessionRequest,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{TerminalClientFrame, TerminalServerFrame, TerminalView},
};
use tokio::time::Instant;

use super::{
    super::support::streaming::ReceivedFrames, SocketEvent, TestWebTransport,
    connect_named_terminal, herdr_core::HerdrCoreFixture, next_socket_event, panes::pane_fixture,
    send_client_frame, send_terminal_input, support,
};

/// Counts up about ten times a second, printing `count-<n>.` over the same line.
const COUNTER: &str = "i=0; while :; do i=$((i+1)); printf '\\rcount-%d.' $i; sleep 0.1; done";
/// Enough for frames the server wrote before a view applied to arrive.
const VIEW_SETTLE: Duration = Duration::from_secs(1);
const WITHHELD_WINDOW: Duration = Duration::from_secs(3);

/// What a stream received over a period.
#[derive(Debug, Default)]
struct Received {
    output: Vec<u8>,
    output_frames: u32,
    hellos: u32,
}

impl Received {
    /// The highest count the output shows.
    fn count_max(&self) -> Option<u32> {
        String::from_utf8_lossy(&self.output)
            .split("count-")
            .skip(1)
            .filter_map(|rest| rest.split_once('.')?.0.parse().ok())
            .max()
    }
}

/// Collects frames until `window` passes or `done` holds.
async fn receive_until(
    ws: &mut TestWebTransport,
    window: Duration,
    done: impl Fn(&Received) -> bool,
) -> Received {
    let deadline = Instant::now() + window;
    let mut received = Received::default();
    while !done(&received)
        && let Some(wait) = deadline.checked_duration_since(Instant::now())
    {
        match next_socket_event(ws, wait).await {
            SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
                received.output_frames += 1;
                received.output.extend_from_slice(data.as_bytes());
            }
            SocketEvent::Frame(TerminalServerFrame::Hello { .. }) => received.hellos += 1,
            SocketEvent::Frame(_) => {}
            SocketEvent::InvalidFrame(error) => panic!("invalid frame: {error}"),
            SocketEvent::Closed => panic!("the terminal's stream closed"),
            SocketEvent::TimedOut => break,
        }
    }
    received
}

/// Starts a session named `counter` that runs `program`, and a stream showing it.
async fn open_counter(port: u16, program: &str) -> TestWebTransport {
    TerminalSessionServiceClient::new(support::connect(port).await)
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "counter".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let mut ws = connect_named_terminal(port, "counter").await;
    send_terminal_input(&mut ws, format!("{program}\r").into_bytes()).await;
    ws
}

/// Withholds the stream's output while its counter runs, then shows it again.
async fn withheld_output_resumes_with_the_current_screen(ws: &mut TestWebTransport) {
    let counting = receive_until(ws, Duration::from_secs(10), |received| {
        received.count_max().is_some_and(|count| count >= 3)
    })
    .await;
    let Some(count_before) = counting.count_max() else {
        panic!("the counter never drew");
    };

    send_client_frame(ws, &TerminalClientFrame::Visibility(TerminalView::Withheld)).await;
    receive_until(ws, VIEW_SETTLE, |_| false).await;
    let withheld = receive_until(ws, WITHHELD_WINDOW, |_| false).await;
    send_client_frame(ws, &TerminalClientFrame::Visibility(TerminalView::Shown)).await;
    let count_due = count_before + 30;
    let shown = receive_until(ws, Duration::from_secs(5), |received| {
        received.count_max().is_some_and(|count| count >= count_due)
    })
    .await;

    assert_eq!(
        withheld.output_frames,
        0,
        "a withheld terminal sent output: {:?}",
        String::from_utf8_lossy(&withheld.output)
    );
    assert_eq!(shown.hellos, 0, "showing the terminal opened it again");
    assert_eq!(
        shown.output.first(),
        Some(&0x18),
        "the repaint does not start by cancelling an unfinished escape sequence"
    );
    assert!(
        shown.count_max().is_some_and(|count| count >= count_due),
        "the repaint does not show the count past {count_due}: {:?}",
        String::from_utf8_lossy(&shown.output)
    );
}

#[tokio::test]
async fn tmux_stops_drawing_a_withheld_terminal_and_redraws_it_once_shown() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut ws = open_counter(fixture.port(), COUNTER).await;

    withheld_output_resumes_with_the_current_screen(&mut ws).await;
}

#[tokio::test]
async fn herdr_core_stops_sending_a_withheld_terminal_and_paints_it_once_shown() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut ws = open_counter(server.port(), COUNTER).await;

    withheld_output_resumes_with_the_current_screen(&mut ws).await;
}

/// herdr-core gives a terminal no viewer sizes its own unattended size; a page that steps away for
/// a moment must not resize the program twice, which makes agents such as Claude Code draw their
/// conversation again on each return.
#[tokio::test]
async fn herdr_core_keeps_a_withheld_terminal_at_its_viewers_size() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut ws = open_counter(server.port(), COUNTER).await;
    receive_until(&mut ws, Duration::from_secs(10), |received| {
        received.count_max().is_some_and(|count| count >= 3)
    })
    .await;
    let shown_size = terminal_size(&fixture, "counter");

    send_client_frame(
        &mut ws,
        &TerminalClientFrame::Visibility(TerminalView::Withheld),
    )
    .await;
    receive_until(&mut ws, VIEW_SETTLE, |_| false).await;

    assert_eq!(
        terminal_size(&fixture, "counter"),
        shown_size,
        "withholding the view resized the terminal"
    );
}

/// The columns and rows herdr-core gives `terminal`.
fn terminal_size(fixture: &HerdrCoreFixture, terminal: &str) -> (u64, u64) {
    let record = fixture
        .hc()
        .args(["get", terminal, "--json"])
        .output()
        .unwrap();
    let record: serde_json::Value = serde_json::from_slice(&record.stdout).unwrap();
    (
        record["cols"].as_u64().unwrap(),
        record["rows"].as_u64().unwrap(),
    )
}

/// Counts up about seven times a second, as the spinner of a coding agent at work redraws.
const SPINNER: &str = "i=0; while :; do i=$((i+1)); printf '\\rcount-%d.' $i; sleep 0.14; done";
const MEASURE_WINDOW: Duration = Duration::from_secs(30);

/// What reaches a phone in the 30 s after it hides the app, one stream reporting a hidden
/// terminal as clients that predate withheld output do and one withholding it, side by side on
/// the same session.
async fn measure_output_after_hiding(port: u16, multiplexer: &str) {
    let mut hidden = open_counter(port, SPINNER).await;
    let mut withheld = connect_named_terminal(port, "counter").await;
    for ws in [&mut hidden, &mut withheld] {
        receive_until(ws, Duration::from_secs(10), |received| {
            received.count_max().is_some_and(|count| count >= 3)
        })
        .await;
    }
    send_client_frame(
        &mut hidden,
        &TerminalClientFrame::Visibility(TerminalView::Hidden),
    )
    .await;
    send_client_frame(
        &mut withheld,
        &TerminalClientFrame::Visibility(TerminalView::Withheld),
    )
    .await;
    let start = [hidden.received(), withheld.received()];
    tokio::join!(
        receive_until(&mut hidden, MEASURE_WINDOW, |_| false),
        receive_until(&mut withheld, MEASURE_WINDOW, |_| false)
    );
    for (view, ws, start) in [
        ("hidden", &hidden, start[0]),
        ("withheld", &withheld, start[1]),
    ] {
        let ReceivedFrames { frames, bytes } = ws.received();
        println!(
            "{multiplexer} {view}: {} frames, {} bytes in {} s",
            frames - start.frames,
            bytes - start.bytes,
            MEASURE_WINDOW.as_secs()
        );
    }
}

#[tokio::test]
#[ignore = "measures 30 s of traffic; run with --run-ignored only --no-capture"]
async fn measure_tmux_output_after_hiding() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    measure_output_after_hiding(fixture.port(), "tmux").await;
}

#[tokio::test]
#[ignore = "measures 30 s of traffic; run with --run-ignored only --no-capture"]
async fn measure_herdr_core_output_after_hiding() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    measure_output_after_hiding(server.port(), "herdr-core").await;
}
