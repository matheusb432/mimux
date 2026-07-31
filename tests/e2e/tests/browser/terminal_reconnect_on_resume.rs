//! Resume must force a reconnect even when the dead socket still reports OPEN.
//!
//! iOS can silently drop the PTY socket while this PWA is backgrounded, most
//! aggressively under Low Power Mode, without the page ever seeing a `close`
//! event: the event loop itself is suspended, so `readyState` stays frozen at
//! OPEN even though the connection is dead. Headless browsers have no real
//! "background the tab" primitive, so this synthesizes the DOM signals the
//! application listens to.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, ws,
};
use playwright_rs::protocol::Page;

use crate::support::{Spec, expect_attached, get_button, open_terminal_command_palette};

/// `WebSocket.OPEN`.
const WS_OPEN: u8 = 1;
/// `WebSocket.CLOSED`.
const WS_CLOSED: u8 = 3;

/// Records every socket the page opens and exposes the two things a test
/// cannot otherwise reach: dispatching a `close` on a specific socket, and
/// driving `document.hidden` plus `visibilitychange`.
const RECONNECT_HARNESS: &str = r"
    window.__wsInstances = [];
    const NativeWebSocket = window.WebSocket;
    window.WebSocket = new Proxy(NativeWebSocket, {
        construct(target, args) {
            const socket = new target(...args);
            window.__wsInstances.push(socket);
            return socket;
        },
    });
    window.__dispatchSocketClose = (index) => {
        const socket = window.__wsInstances[index];
        if (socket === undefined) throw new Error(`missing WebSocket at ${index}`);
        socket.dispatchEvent(
            new CloseEvent('close', { code: 1000, reason: 'stale test close' }));
    };
    window.__dispatchPageShow = (persisted) => {
        window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted }));
    };
    let hidden = false;
    Object.defineProperty(document, 'hidden', {
        get: () => hidden, configurable: true,
    });
    Object.defineProperty(document, 'visibilityState', {
        get: () => (hidden ? 'hidden' : 'visible'), configurable: true,
    });
    window.__setHidden = (next) => {
        hidden = next;
        document.dispatchEvent(new Event('visibilitychange'));
    };
";

async fn socket_count(page: &Page) -> Result<usize> {
    page.evaluate("() => window.__wsInstances.length", None::<&()>)
        .await
        .map_err(Into::into)
}

async fn socket_state(page: &Page, index: usize) -> Result<u8> {
    page.evaluate(
        &format!("() => window.__wsInstances[{index}]?.readyState"),
        None::<&()>,
    )
    .await
    .map_err(Into::into)
}

async fn set_hidden(page: &Page, hidden: bool) -> Result<()> {
    page.evaluate::<(), serde_json::Value>(&format!("window.__setHidden({hidden})"), None)
        .await?;
    Ok(())
}

#[tokio::test]
async fn terminal_reconnects_on_resume_though_the_socket_still_reports_open() -> Result<()> {
    let Some(spec) = Spec::start("terminal_reconnect_on_resume").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;
        spec.session
            .context
            .add_init_script(RECONNECT_HARNESS)
            .await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        poll::until_sync(
            "the PTY socket to send its initial resize frame",
            Duration::from_secs(8),
            || traffic.sent.text_contains("\"type\":\"resize\""),
        )
        .await?;
        expect_attached(&page.locator(handles::XTERM_HELPER_TEXTAREA)).await?;
        assert_eq!(socket_count(page).await?, 1);

        page.evaluate::<(), serde_json::Value>("window.__dispatchPageShow(false)", None)
            .await?;
        assert_eq!(socket_count(page).await?, 1);

        // Background the tab without closing the socket. This is the iOS
        // suspend case: no close event, and readyState stays OPEN.
        set_hidden(page, true).await?;
        assert_eq!(socket_state(page, 0).await?, WS_OPEN);
        // Nothing recovers while backgrounded.
        assert_eq!(socket_count(page).await?, 1);

        let resizes_before_resume = resize_frame_count(&traffic);
        set_hidden(page, false).await?;

        // Resume must open a new connection unconditionally. Gating on
        // readyState is the bug, because the stale socket still reads OPEN.
        poll::until(
            "resume to open a second socket",
            Duration::from_secs(5),
            || async { Ok(socket_count(page).await? == 2) },
        )
        .await?;
        poll::until_sync(
            "the reconnected socket to send its own resize frame",
            Duration::from_secs(5),
            || resize_frame_count(&traffic) > resizes_before_resume,
        )
        .await?;

        // Input must actually reach the echo PTY again over the new socket:
        // that freeze is what the bug report describes.
        let before_typing = traffic.sent.binary_count();
        let focused: bool = page
            .evaluate(
                r"() => {
                    const textarea = document.querySelector('.xterm-helper-textarea');
                    if (!(textarea instanceof HTMLElement)) return false;
                    textarea.focus();
                    return document.activeElement === textarea;
                }",
                None::<&()>,
            )
            .await?;
        assert!(focused, "could not focus xterm after reconnect");

        page.keyboard().type_text("q", None).await?;
        poll::until_sync(
            "the typed byte to reach the PTY over the new socket",
            Duration::from_secs(4),
            || traffic.sent.count_sequence_from(before_typing, b"q") > 0,
        )
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn an_obsolete_socket_close_after_resume_attaches_no_new_socket() -> Result<()> {
    let Some(spec) = Spec::start("terminal_reconnect_obsolete_close").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;
        spec.session
            .context
            .add_init_script(RECONNECT_HARNESS)
            .await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        poll::until_sync(
            "the PTY socket to send its initial resize frame",
            Duration::from_secs(8),
            || traffic.sent.text_contains("\"type\":\"resize\""),
        )
        .await?;
        expect_attached(&page.locator(handles::XTERM_HELPER_TEXTAREA)).await?;
        assert_eq!(socket_count(page).await?, 1);

        set_hidden(page, true).await?;
        page.evaluate::<(), serde_json::Value>("window.__wsInstances[0]?.close()", None)
            .await?;
        poll::until(
            "the backgrounded socket to report CLOSED",
            poll::TIMEOUT,
            || async { Ok(socket_state(page, 0).await? == WS_CLOSED) },
        )
        .await?;

        let resizes_before_resume = resize_frame_count(&traffic);
        set_hidden(page, false).await?;
        poll::until(
            "resume to open a second socket",
            Duration::from_secs(5),
            || async { Ok(socket_count(page).await? == 2) },
        )
        .await?;
        poll::until_sync(
            "the reconnected socket to send its own resize frame",
            Duration::from_secs(5),
            || resize_frame_count(&traffic) > resizes_before_resume,
        )
        .await?;

        // A late close event from the socket that resume already replaced must
        // not trigger another reconnect.
        page.evaluate::<(), serde_json::Value>("window.__dispatchSocketClose(0)", None)
            .await?;
        assert_eq!(socket_count(page).await?, 2);
        assert_eq!(socket_state(page, 1).await?, WS_OPEN);
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn manual_reconnect_remounts_the_terminal_without_navigating() -> Result<()> {
    let Some(spec) = Spec::start("terminal_manual_reconnect").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        spec.session
            .context
            .add_init_script(RECONNECT_HARNESS)
            .await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        expect_attached(&page.locator(handles::XTERM_HELPER_TEXTAREA)).await?;
        assert_eq!(page.url(), server.url("/terminal?term=__mimux_echo__"));
        assert_eq!(socket_count(page).await?, 1);

        open_terminal_command_palette(page).await?;
        get_button(page, "Reconnect").click(None).await?;
        poll::until(
            "manual reconnect to open a replacement socket",
            Duration::from_secs(5),
            || async { Ok(socket_count(page).await? == 2) },
        )
        .await?;

        assert_eq!(page.url(), server.url("/terminal?term=__mimux_echo__"));
        expect_attached(&page.locator(handles::XTERM_HELPER_TEXTAREA)).await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

/// How many resize control frames the page has sent, which counts terminal
/// mounts: each new socket sends exactly one on open.
fn resize_frame_count(traffic: &ws::Traffic) -> usize {
    traffic
        .sent
        .text_frames()
        .iter()
        .filter(|frame| frame.contains("\"type\":\"resize\""))
        .count()
}
